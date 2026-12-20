#!/usr/bin/env python3
"""Head Start benchmark: ripgrep multi-worktree builds (Cargo vs Subrosa vs Struo).

Measures single-checkout cold builds, sequential second worktrees (unchanged and
leaf-edited), and 5 concurrent worktrees (cold and warm with distinct leaf edits)
on BurntSushi/ripgrep 14.1.1. Records wall time, combined CPU time (user + sys),
and sampled peak process-tree RSS, and validates every produced `rg` binary.
"""

from __future__ import annotations

import argparse
import glob
import hashlib
import json
import os
import platform
import re
import resource
import shutil
import signal
import statistics
import subprocess
import sys
import threading
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

LEAF_REL = "crates/core/main.rs"


def run_cmd(cmd: list[str], cwd: Path | None = None, env: dict[str, str] | None = None, check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, cwd=cwd, env=env, text=True, capture_output=True, check=check)


def stop_subrosa_daemons(store_dir: Path) -> None:
    store_bytes = str(store_dir).encode()
    my_pid = os.getpid()
    killed: list[int] = []
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        pid = int(entry)
        if pid == my_pid:
            continue
        try:
            cmdline = Path(f"/proc/{pid}/cmdline").read_bytes()
        except OSError:
            continue
        argv = [part for part in cmdline.split(b"\x00") if part]
        if not argv:
            continue
        exe = os.path.basename(argv[0])
        if exe == b"sr" and b"--sr-admission-serve" in argv and store_bytes in cmdline:
            try:
                os.kill(pid, signal.SIGTERM)
                killed.append(pid)
            except OSError:
                pass
    if not killed:
        return
    deadline = time.monotonic() + 5.0
    while time.monotonic() < deadline:
        alive = [p for p in killed if os.path.exists(f"/proc/{p}")]
        if not alive:
            return
        time.sleep(0.05)
    for pid in killed:
        try:
            os.kill(pid, signal.SIGKILL)
        except OSError:
            pass


def wipe(path: Path) -> None:
    if not path.exists() and not path.is_symlink():
        return
    for attempt in range(5):
        try:
            if path.is_symlink() or path.is_file():
                path.unlink(missing_ok=True)
            else:
                shutil.rmtree(path)
            return
        except FileNotFoundError:
            return
        except OSError:
            if attempt == 4:
                raise
            time.sleep(0.1)


def clone_checkout(src: Path, dst: Path) -> None:
    wipe(dst)
    dst.parent.mkdir(parents=True, exist_ok=True)
    run_cmd(["cp", "-a", str(src), str(dst)])


def apply_leaf_edit(checkout: Path, token: str) -> None:
    leaf = checkout / LEAF_REL
    content = leaf.read_text()
    marker = f"\n#[allow(dead_code)]\nconst HEAD_START_BENCH_TOKEN: &str = \"{token}\";\n"
    leaf.write_text(content + marker)


def find_binary(tool: str, checkout: Path) -> Path:
    if tool in ("cargo", "cargo-ci"):
        p = checkout / "target/debug/rg"
        if p.exists():
            return p
    elif tool in ("subrosa", "subrosa-ci"):
        candidates = sorted(glob.glob(str(checkout / "target/.subrosa/*/debug/rg")))
        if candidates:
            return Path(candidates[-1])
        p = checkout / "target/debug/rg"
        if p.exists():
            return p
    elif tool == "mbx":
        # mbx keeps target/ as a link into its managed target root.
        p = checkout / "target/debug/rg"
        if p.exists():
            return p
    elif tool == "struo":
        p = checkout / ".struo/out/cargo_ripgrep_bin_rg/rg"
        if p.exists():
            return p
    raise RuntimeError(f"built rg binary not found for {tool} in {checkout}")


def validate_rg(binary: Path, sample_dir: Path) -> tuple[str, str]:
    ver = run_cmd([str(binary), "--version"], check=True)
    version_line = ver.stdout.splitlines()[0].strip() if ver.stdout else ""
    if not version_line.startswith("ripgrep 14.1.1"):
        raise RuntimeError(f"unexpected rg --version from {binary}: {version_line!r}")
    out = run_cmd(
        [str(binary), "--no-config", "--no-ignore", "--sort", "path", "fn main", str(sample_dir)],
        check=True,
    )
    digest = hashlib.sha256(out.stdout.encode("utf-8")).hexdigest()
    return version_line, digest


def sample_tree_rss_kb(root_pids: set[int]) -> int:
    """Sum VmRSS (kB) across root_pids and all their descendants."""
    children_map: dict[int, list[int]] = {}
    rss_map: dict[int, int] = {}
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        pid = int(entry)
        try:
            status = Path(f"/proc/{pid}/status").read_text()
        except OSError:
            continue
        ppid = None
        rss = 0
        for line in status.splitlines():
            if line.startswith("PPid:"):
                ppid = int(line.split()[1])
            elif line.startswith("VmRSS:"):
                rss = int(line.split()[1])
        if ppid is not None:
            children_map.setdefault(ppid, []).append(pid)
            rss_map[pid] = rss
    total = 0
    stack = list(root_pids)
    seen: set[int] = set()
    while stack:
        p = stack.pop()
        if p in seen:
            continue
        seen.add(p)
        total += rss_map.get(p, 0)
        stack.extend(children_map.get(p, ()))
    return total


def run_batch(
    invocations: list[tuple[list[str], Path, dict[str, str]]],
) -> dict[str, Any]:
    """Run 1 or N build commands concurrently; return wall, CPU, peak RSS, and logs."""
    r0 = resource.getrusage(resource.RUSAGE_CHILDREN)
    t0 = time.monotonic()
    procs: list[subprocess.Popen[str]] = []
    for cmd, cwd, env in invocations:
        Path(env["HOME"]).mkdir(parents=True, exist_ok=True)
        p = subprocess.Popen(
            cmd,
            cwd=cwd,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
        )
        procs.append(p)

    root_pids = {p.pid for p in procs}
    peak_rss_kb = 0
    stop_evt = threading.Event()

    def monitor() -> None:
        nonlocal peak_rss_kb
        while not stop_evt.is_set():
            rss = sample_tree_rss_kb(root_pids)
            if rss > peak_rss_kb:
                peak_rss_kb = rss
            stop_evt.wait(0.025)

    mon = threading.Thread(target=monitor, daemon=True)
    mon.start()

    outputs: list[str] = []
    rcs: list[int] = []
    try:
        for p in procs:
            out, _ = p.communicate()
            outputs.append(out)
            rcs.append(p.returncode)
    finally:
        stop_evt.set()
        mon.join(timeout=1.0)

    wall_s = time.monotonic() - t0
    r1 = resource.getrusage(resource.RUSAGE_CHILDREN)
    cpu_user_s = max(0.0, r1.ru_utime - r0.ru_utime)
    cpu_sys_s = max(0.0, r1.ru_stime - r0.ru_stime)
    return {
        "duration_s": round(wall_s, 4),
        "cpu_user_s": round(cpu_user_s, 4),
        "cpu_sys_s": round(cpu_sys_s, 4),
        "cpu_total_s": round(cpu_user_s + cpu_sys_s, 4),
        "peak_rss_mb": round(peak_rss_kb / 1024.0, 2),
        "returncodes": rcs,
        "outputs": outputs,
    }


def make_env(
    tool: str,
    home_dir: Path,
    cargo_home: Path,
    rust_bin: Path,
    bench_bin: Path,
    rustup_home: Path,
    struo_cache: Path,
    subrosa_store: Path,
    mbx_cache: Path,
) -> dict[str, str]:
    env = {
        "PATH": f"{rust_bin}:{bench_bin}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "HOME": str(home_dir),
        "RUSTUP_HOME": str(rustup_home),
        "CARGO_HOME": str(cargo_home),
    }
    if tool == "cargo":
        pass
    elif tool == "cargo-ci":
        env["CARGO_INCREMENTAL"] = "0"
    elif tool == "subrosa":
        env["SUBROSA_STORE"] = str(subrosa_store)
    elif tool == "subrosa-ci":
        env["SUBROSA_STORE"] = str(subrosa_store)
        env["CARGO_INCREMENTAL"] = "0"
    elif tool == "mbx":
        env["MBX_CACHE_DIR"] = str(mbx_cache)
        env["MBX_DISPLAY"] = "plain"
        env["MBX_SAVINGS"] = "off"
    elif tool == "struo":
        env["XDG_CACHE_HOME"] = str(struo_cache)
        env["STRUO_CACHE_PROVIDER"] = "local"
    else:
        raise ValueError(f"unknown tool: {tool}")
    return env


def build_cmd(tool: str, struo_bin: Path, sr_bin: Path, mbx_bin: Path) -> list[str]:
    if tool in ("cargo", "cargo-ci"):
        return ["cargo", "build", "--locked", "--offline", "--bin", "rg"]
    if tool == "mbx":
        return [str(mbx_bin), "build", "--locked", "--offline", "--bin", "rg"]
    if tool in ("subrosa", "subrosa-ci"):
        return [str(sr_bin), "build", "--locked", "-p", "ripgrep"]
    if tool == "struo":
        return [str(struo_bin), "build", "cargo_ripgrep_bin_rg"]
    raise ValueError(f"unknown tool: {tool}")


def parse_counts(tool: str, outputs: list[str]) -> dict[str, int]:
    built = 0
    cached = 0
    if tool == "struo":
        for out in outputs:
            m = re.search(r"Done\s+(?:(\d+)\s+built(?:,\s+)?)?(?:(\d+)\s+cached)?", out)
            if m and (m.group(1) or m.group(2)):
                if m.group(1):
                    built += int(m.group(1))
                if m.group(2):
                    cached += int(m.group(2))
    elif tool == "mbx":
        # mbx[cache]: 0 hits, 0 misses, 45 not looked up, 1 bypassed; ...
        for out in outputs:
            for line in out.splitlines():
                if not line.startswith("mbx[cache]:"):
                    continue
                for count, kind in re.findall(r"(\d+) (hits?|misses|miss|not looked up|incremental|bypassed)", line):
                    if kind.startswith("hit"):
                        cached += int(count)
                    else:
                        built += int(count)
    elif tool in ("subrosa", "subrosa-ci"):
        for out in outputs:
            m1 = re.search(r"(\d+)\s+units?\s+compiled", out)
            m2 = re.search(r"(\d+)\s+units?\s+reused", out)
            if m1:
                built += int(m1.group(1))
            if m2:
                cached += int(m2.group(1))
    return {"units_built": built, "units_cached": cached}


def reset_local_store(
    tool: str, struo_cache: Path, subrosa_store: Path, subrosa_fetched: Path, mbx_cache: Path
) -> None:
    if tool == "struo":
        wipe(struo_cache)
        struo_cache.mkdir(parents=True, exist_ok=True)
    elif tool == "mbx":
        wipe(mbx_cache)
        mbx_cache.mkdir(parents=True, exist_ok=True)
    elif tool in ("subrosa", "subrosa-ci"):
        stop_subrosa_daemons(subrosa_store)
        wipe(subrosa_store)
        subrosa_store.mkdir(parents=True, exist_ok=True)
        run_cmd(["cp", "-a", f"{subrosa_fetched}/.", f"{subrosa_store}/"])


def main() -> int:
    ap = argparse.ArgumentParser(description="ripgrep multi-worktree benchmark (Cargo, Subrosa, mr boxington, Struo)")
    ap.add_argument("out_dir", type=Path, help="Output run directory")
    ap.add_argument("--struo", type=Path, required=True, help="Path to struo binary")
    ap.add_argument("--sr", type=Path, default=Path("/home/user/bench/bin/sr"), help="Path to subrosa sr binary")
    ap.add_argument("--mbx", type=Path, default=Path("/home/user/bench/bin/mbx"), help="Path to mr boxington mbx binary")
    ap.add_argument(
        "--tools",
        default="cargo,cargo-ci,subrosa,subrosa-ci,struo",
        help="Comma-separated tools to run: cargo, cargo-ci, subrosa, subrosa-ci, mbx, struo",
    )
    ap.add_argument("--ripgrep-base", type=Path, default=Path("/home/user/bench/ripgrep-base"))
    ap.add_argument("--cargo-home", type=Path, default=Path("/home/user/bench/cargo-home"))
    ap.add_argument("--rust-bin", type=Path, default=Path("/home/user/bench/rust/bin"))
    ap.add_argument("--bench-bin", type=Path, default=Path("/home/user/bench/bin"))
    ap.add_argument("--subrosa-fetched", type=Path, default=Path("/home/user/bench/subrosa-ripgrep-fetched"))
    ap.add_argument("--work-dir", type=Path, default=Path("/home/user/bench/work/rg-worktrees"))
    ap.add_argument("--rounds", type=int, default=5)
    ap.add_argument("--concurrency", type=int, default=5)
    ap.add_argument("--struo-source-revision", default=os.environ.get("STRUO_SOURCE_REVISION", ""))
    ap.add_argument("--struo-build-origin", default=os.environ.get("STRUO_BUILD_ORIGIN", ""))
    args = ap.parse_args()

    out_dir: Path = args.out_dir
    out_dir.mkdir(parents=True, exist_ok=True)
    samples_path = out_dir / "samples.jsonl"
    samples_path.write_text("")

    rustup_home = Path(os.environ.get("RUSTUP_HOME", "/home/user/.rustup"))
    work_dir: Path = args.work_dir
    wipe(work_dir)
    work_dir.mkdir(parents=True, exist_ok=True)
    struo_cache = work_dir / "struo-xdg-cache"
    subrosa_store = work_dir / "subrosa-store"
    mbx_cache = work_dir / "mbx-cache"
    selected = args.tools.split(",")

    # Collect environment metadata
    rustc_ver = run_cmd([str(args.rust_bin / "rustc"), "--version"]).stdout.strip()
    cargo_ver = run_cmd([str(args.rust_bin / "cargo"), "--version"]).stdout.strip()
    struo_ver = run_cmd([str(args.struo), "--version"]).stdout.strip()
    uses_subrosa = any(t.startswith("subrosa") for t in selected)
    sr_ver = run_cmd([str(args.sr), "--version"]).stdout.strip() if uses_subrosa else ""
    mbx_ver = run_cmd([str(args.mbx), "--version"]).stdout.strip() if "mbx" in selected else ""
    rg_rev = run_cmd(["git", "-C", str(args.ripgrep_base), "rev-parse", "HEAD"]).stdout.strip()

    meta = {
        "schema_version": 1,
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "project": "ripgrep",
        "project_repo": "https://github.com/BurntSushi/ripgrep",
        "project_tag": "14.1.1",
        "project_commit": rg_rev,
        "target": "rg binary (dev profile)",
        "rounds": args.rounds,
        "concurrency": args.concurrency,
        "host": {
            "platform": platform.platform(),
            "machine": platform.machine(),
            "cpus": os.cpu_count(),
            "kernel": platform.release(),
        },
        "tools": {
            "rustc": rustc_ver,
            "cargo": cargo_ver,
            "subrosa": sr_ver,
            "mbx": mbx_ver,
            "struo": struo_ver,
            "struo_source_revision": args.struo_source_revision,
            "struo_build_origin": args.struo_build_origin,
        },
    }
    (out_dir / "meta.json").write_text(json.dumps(meta, indent=2) + "\n")

    expected_search_sha: str | None = None
    all_samples: list[dict[str, Any]] = []

    def record(sample: dict[str, Any]) -> None:
        all_samples.append(sample)
        with samples_path.open("a") as f:
            f.write(json.dumps(sample) + "\n")
        print(
            f"[{sample['scenario']}] {sample['tool']} r{sample['round']}: "
            f"wall={sample['duration_s']:.2f}s cpu={sample['cpu_total_s']:.2f}s "
            f"rss={sample['peak_rss_mb']:.0f}MB built={sample['units_built']} cached={sample['units_cached']}",
            flush=True,
        )

    def validate_all(tool: str, checkouts: list[Path], check_canonical_sha: bool) -> str:
        nonlocal expected_search_sha
        shas = []
        for co in checkouts:
            b = find_binary(tool, co)
            _, sha = validate_rg(b, args.ripgrep_base / "crates/core")
            shas.append(sha)
        if len(set(shas)) != 1:
            raise RuntimeError(f"mismatched rg outputs across checkouts for {tool}: {shas}")
        if check_canonical_sha:
            if expected_search_sha is None:
                expected_search_sha = shas[0]
            elif shas[0] != expected_search_sha:
                raise RuntimeError(
                    f"rg search output mismatch for {tool}: {shas[0]} != {expected_search_sha}"
                )
        return shas[0]

    # Scenario 1: single checkout cold build (empty local cache)
    cold_tools = [t for t in ["cargo", "cargo-ci", "subrosa", "subrosa-ci", "mbx", "struo"] if t in selected]
    for rnd in range(1, args.rounds + 1):
        for tool in cold_tools:
            reset_local_store(tool, struo_cache, subrosa_store, args.subrosa_fetched, mbx_cache)
            co = work_dir / f"cold-{tool}-r{rnd}"
            home = work_dir / f"home-cold-{tool}-r{rnd}"
            clone_checkout(args.ripgrep_base, co)
            env = make_env(tool, home, args.cargo_home, args.rust_bin, args.bench_bin, rustup_home, struo_cache, subrosa_store, mbx_cache)
            res = run_batch([(build_cmd(tool, args.struo, args.sr, args.mbx), co, env)])
            if any(rc != 0 for rc in res["returncodes"]):
                raise RuntimeError(f"cold {tool} r{rnd} failed: {res['outputs'][0][-1000:]}")
            sha = validate_all(tool, [co], True)
            counts = parse_counts(tool, res["outputs"])
            record({
                "scenario": "cold",
                "tool": tool,
                "round": rnd,
                "worktrees": 1,
                "duration_s": res["duration_s"],
                "cpu_user_s": res["cpu_user_s"],
                "cpu_sys_s": res["cpu_sys_s"],
                "cpu_total_s": res["cpu_total_s"],
                "peak_rss_mb": res["peak_rss_mb"],
                "search_sha256": sha,
                **counts,
            })
            wipe(co)
            wipe(home)

    # Scenario 2 & 3: sequential 2nd worktree (unchanged) and 2nd worktree + leaf edit
    wt_tools = [t for t in ["cargo", "subrosa", "mbx", "struo"] if t in selected]
    for rnd in range(1, args.rounds + 1):
        for tool in wt_tools:
            reset_local_store(tool, struo_cache, subrosa_store, args.subrosa_fetched, mbx_cache)
            # Seed worktree 1 (unmeasured)
            co1 = work_dir / f"seq-seed-{tool}-r{rnd}"
            home1 = work_dir / f"home-seq-seed-{tool}-r{rnd}"
            clone_checkout(args.ripgrep_base, co1)
            env1 = make_env(tool, home1, args.cargo_home, args.rust_bin, args.bench_bin, rustup_home, struo_cache, subrosa_store, mbx_cache)
            seed_res = run_batch([(build_cmd(tool, args.struo, args.sr, args.mbx), co1, env1)])
            if any(rc != 0 for rc in seed_res["returncodes"]):
                raise RuntimeError(f"seed {tool} r{rnd} failed: {seed_res['outputs'][0][-1000:]}")
            validate_all(tool, [co1], True)

            # 2nd fresh worktree (different path, unchanged)
            co2 = work_dir / f"seq-wt2-{tool}-r{rnd}"
            home2 = work_dir / f"home-seq-wt2-{tool}-r{rnd}"
            clone_checkout(args.ripgrep_base, co2)
            env2 = make_env(tool, home2, args.cargo_home, args.rust_bin, args.bench_bin, rustup_home, struo_cache, subrosa_store, mbx_cache)
            res2 = run_batch([(build_cmd(tool, args.struo, args.sr, args.mbx), co2, env2)])
            if any(rc != 0 for rc in res2["returncodes"]):
                raise RuntimeError(f"worktree-2nd {tool} r{rnd} failed: {res2['outputs'][0][-1000:]}")
            sha2 = validate_all(tool, [co2], True)
            counts2 = parse_counts(tool, res2["outputs"])
            record({
                "scenario": "worktree-2nd",
                "tool": tool,
                "round": rnd,
                "worktrees": 1,
                "duration_s": res2["duration_s"],
                "cpu_user_s": res2["cpu_user_s"],
                "cpu_sys_s": res2["cpu_sys_s"],
                "cpu_total_s": res2["cpu_total_s"],
                "peak_rss_mb": res2["peak_rss_mb"],
                "search_sha256": sha2,
                **counts2,
            })

            # 3rd fresh worktree (different path, fresh uncached leaf edit)
            co3 = work_dir / f"seq-wt3-leaf-{tool}-r{rnd}"
            home3 = work_dir / f"home-seq-wt3-leaf-{tool}-r{rnd}"
            clone_checkout(args.ripgrep_base, co3)
            apply_leaf_edit(co3, f"seq-leaf-{tool}-r{rnd}-{time.time_ns()}")
            env3 = make_env(tool, home3, args.cargo_home, args.rust_bin, args.bench_bin, rustup_home, struo_cache, subrosa_store, mbx_cache)
            res3 = run_batch([(build_cmd(tool, args.struo, args.sr, args.mbx), co3, env3)])
            if any(rc != 0 for rc in res3["returncodes"]):
                raise RuntimeError(f"worktree-2nd-leaf {tool} r{rnd} failed: {res3['outputs'][0][-1000:]}")
            sha3 = validate_all(tool, [co3], True)
            counts3 = parse_counts(tool, res3["outputs"])
            record({
                "scenario": "worktree-2nd-leaf",
                "tool": tool,
                "round": rnd,
                "worktrees": 1,
                "duration_s": res3["duration_s"],
                "cpu_user_s": res3["cpu_user_s"],
                "cpu_sys_s": res3["cpu_sys_s"],
                "cpu_total_s": res3["cpu_total_s"],
                "peak_rss_mb": res3["peak_rss_mb"],
                "search_sha256": sha3,
                **counts3,
            })

            for p in (co1, home1, co2, home2, co3, home3):
                wipe(p)

    # Scenario 4: 5 concurrent fresh worktrees from an empty shared store
    n = args.concurrency
    for rnd in range(1, args.rounds + 1):
        for tool in wt_tools:
            reset_local_store(tool, struo_cache, subrosa_store, args.subrosa_fetched, mbx_cache)
            checkouts = []
            homes = []
            invocations = []
            for i in range(1, n + 1):
                co = work_dir / f"conc-cold-{tool}-r{rnd}-w{i}"
                home = work_dir / f"home-conc-cold-{tool}-r{rnd}-w{i}"
                clone_checkout(args.ripgrep_base, co)
                env = make_env(tool, home, args.cargo_home, args.rust_bin, args.bench_bin, rustup_home, struo_cache, subrosa_store, mbx_cache)
                checkouts.append(co)
                homes.append(home)
                invocations.append((build_cmd(tool, args.struo, args.sr, args.mbx), co, env))
            res = run_batch(invocations)
            if any(rc != 0 for rc in res["returncodes"]):
                raise RuntimeError(f"worktree-5x-cold {tool} r{rnd} failed: {res['returncodes']}")
            sha = validate_all(tool, checkouts, True)
            counts = parse_counts(tool, res["outputs"])
            record({
                "scenario": f"worktree-{n}x-cold",
                "tool": tool,
                "round": rnd,
                "worktrees": n,
                "duration_s": res["duration_s"],
                "cpu_user_s": res["cpu_user_s"],
                "cpu_sys_s": res["cpu_sys_s"],
                "cpu_total_s": res["cpu_total_s"],
                "peak_rss_mb": res["peak_rss_mb"],
                "search_sha256": sha,
                **counts,
            })
            for p in checkouts + homes:
                wipe(p)

    # Scenario 5: 5 concurrent fresh worktrees with distinct uncached leaf edits after main is warm
    for rnd in range(1, args.rounds + 1):
        for tool in wt_tools:
            reset_local_store(tool, struo_cache, subrosa_store, args.subrosa_fetched, mbx_cache)
            co0 = work_dir / f"conc-warm-seed-{tool}-r{rnd}"
            home0 = work_dir / f"home-conc-warm-seed-{tool}-r{rnd}"
            clone_checkout(args.ripgrep_base, co0)
            env0 = make_env(tool, home0, args.cargo_home, args.rust_bin, args.bench_bin, rustup_home, struo_cache, subrosa_store, mbx_cache)
            seed_res = run_batch([(build_cmd(tool, args.struo, args.sr, args.mbx), co0, env0)])
            if any(rc != 0 for rc in seed_res["returncodes"]):
                raise RuntimeError(f"warm-seed {tool} r{rnd} failed")
            validate_all(tool, [co0], True)
            wipe(co0)
            wipe(home0)

            checkouts = []
            homes = []
            invocations = []
            for i in range(1, n + 1):
                co = work_dir / f"conc-warm-{tool}-r{rnd}-w{i}"
                home = work_dir / f"home-conc-warm-{tool}-r{rnd}-w{i}"
                clone_checkout(args.ripgrep_base, co)
                apply_leaf_edit(co, f"warm-{tool}-r{rnd}-w{i}-{time.time_ns()}")
                env = make_env(tool, home, args.cargo_home, args.rust_bin, args.bench_bin, rustup_home, struo_cache, subrosa_store, mbx_cache)
                checkouts.append(co)
                homes.append(home)
                invocations.append((build_cmd(tool, args.struo, args.sr, args.mbx), co, env))
            res = run_batch(invocations)
            if any(rc != 0 for rc in res["returncodes"]):
                raise RuntimeError(f"worktree-5x-warm-leaf {tool} r{rnd} failed: {res['returncodes']}")
            sha = validate_all(tool, checkouts, True)
            counts = parse_counts(tool, res["outputs"])
            record({
                "scenario": f"worktree-{n}x-warm-leaf",
                "tool": tool,
                "round": rnd,
                "worktrees": n,
                "duration_s": res["duration_s"],
                "cpu_user_s": res["cpu_user_s"],
                "cpu_sys_s": res["cpu_sys_s"],
                "cpu_total_s": res["cpu_total_s"],
                "peak_rss_mb": res["peak_rss_mb"],
                "search_sha256": sha,
                **counts,
            })
            for p in checkouts + homes:
                wipe(p)

    # Clean up background daemon & temp dir
    if uses_subrosa:
        stop_subrosa_daemons(subrosa_store)
    wipe(work_dir)

    # Summarize
    summary: dict[str, dict[str, Any]] = {}
    by_key: dict[tuple[str, str], list[dict[str, Any]]] = {}
    for s in all_samples:
        by_key.setdefault((s["scenario"], s["tool"]), []).append(s)

    for (scenario, tool), rows in sorted(by_key.items()):
        durs = sorted(r["duration_s"] for r in rows)
        cpus = sorted(r["cpu_total_s"] for r in rows)
        rss = sorted(r["peak_rss_mb"] for r in rows)
        summary.setdefault(scenario, {})[tool] = {
            "n": len(rows),
            "median_s": round(statistics.median(durs), 3),
            "min_s": round(durs[0], 3),
            "max_s": round(durs[-1], 3),
            "median_cpu_s": round(statistics.median(cpus), 2),
            "median_peak_rss_mb": round(statistics.median(rss), 1),
            "median_units_built": int(statistics.median(r["units_built"] for r in rows)),
            "median_units_cached": int(statistics.median(r["units_cached"] for r in rows)),
            "all_durations_s": [round(r["duration_s"], 3) for r in rows],
        }

    (out_dir / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print("\n=== SUMMARY ===")
    print(json.dumps(summary, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
