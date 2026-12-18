#!/usr/bin/env python3
"""Compare native Cargo, stateless Struo and incremental Struo on root Codex edits."""
import argparse
import datetime
import hashlib
import itertools
import json
import mmap
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import threading
import time
import uuid

CODEX = "6837a0f91427b6e31a8b360befacdab0552bbc36"
MAIN = Path("codex-rs/cli/src/main.rs")
VARIANTS = ("cargo", "stateless", "incremental")


def sha(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def append(path, record):
    with path.open("a") as handle:
        handle.write(json.dumps(record) + "\n")


def output(command, cwd=None):
    return subprocess.check_output(command, cwd=cwd, text=True).strip()


CGROUP = Path('/sys/fs/cgroup/amp.slice/amp-workload.slice')


def observe(pid, stop, path, workspace):
    seen = set()
    trackers = []
    for p in Path('/proc').glob('[0-9]*'):
        try:
            args = (p/'cmdline').read_bytes().split(b'\0')
            if b'__change-tracker' in args and bytes(workspace) in args:
                trackers.append(int(p.name))
        except OSError:
            pass
    with path.open("w") as handle, path.with_suffix('.memory.jsonl').open('w') as memory:
        while not stop.is_set():
            queue = [*trackers, pid]
            visited = set()
            sample = {}
            now = time.monotonic()
            while queue:
                current = queue.pop()
                if current in visited:
                    continue
                visited.add(current)
                proc = Path(f"/proc/{current}")
                try:
                    for task in (proc / "task").iterdir():
                        try:
                            queue.extend(map(int, (task / "children").read_text().split()))
                        except OSError:
                            pass
                    name = (proc/'comm').read_text().strip()
                    group = 'driver' if current == pid else ('watcher' if name.startswith('tracker-v') else name)
                    stats = {line.split(':')[0]:int(line.split()[1]) for line in (proc/'smaps_rollup').read_text().splitlines() if line.startswith(('Pss:', 'Pss_Anon:', 'Pss_File:', 'Pss_Shmem:'))}
                    for k, v in stats.items():
                        bucket = sample.setdefault(group,{})
                        bucket[k] = bucket.get(k,0)+v
                    if current in seen:
                        continue
                    argv = [a.decode(errors="replace") for a in (proc / "cmdline").read_bytes().rstrip(b"\0").split(b"\0")]
                    if Path(argv[0]).name not in ("rustc", "cc", "collect2", "rust-lld", "mold", "ld.mold"):
                        continue
                    seen.add(current)
                    responses = {}
                    for arg in argv[1:]:
                        if arg.startswith("@"):
                            file = Path(arg[1:])
                            if not file.is_absolute():
                                file = proc / "cwd" / file
                            responses[arg] = file.read_text()
                    handle.write(json.dumps({"utc": datetime.datetime.now(datetime.timezone.utc).isoformat(), "pid": current, "argv": argv, "response_files": responses}) + "\n")
                    handle.flush()
                except (OSError, ValueError, IndexError):
                    continue
            memory.write(json.dumps(dict(at=now,processes=sample,seconds=time.monotonic()-now))+'\n')
            stop.wait(max(0,0.1-(time.monotonic()-now)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("scratch", type=Path)
    parser.add_argument("results", type=Path)
    parser.add_argument("--struo", required=True, type=Path)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--rust-bin", required=True, type=Path)
    parser.add_argument("--rounds", type=int, default=6)
    parser.add_argument("--edit-scope", choices=("cli", "build-info"), default="cli", help="Edit the CLI entry point or its shared runtime build-info library")
    parser.add_argument("--variants", nargs="+", choices=VARIANTS, default=list(VARIANTS), help="Select routes; separate paired runs need less simultaneous storage")
    parser.add_argument("--reuse-scratch", action="store_true", help="Reseed existing clean checkouts and caches into a new results directory")
    parser.add_argument("--cache-max-size", help="Explicitly collect both Struo caches to this budget between rounds, outside warm timings")
    parser.add_argument("--state-max-size", default="16GiB", help="Managed compiler-state disk budget for the incremental route")
    parser.add_argument("--rustflags", help="Apply the same explicit RUSTFLAGS to every route, including seeds and restore controls")
    args = parser.parse_args()
    assert args.rounds > 0
    edit_path, needle = (
        (MAIN, "codex_build_info::initialize!();")
        if args.edit_scope == "cli"
        else (Path("codex-rs/build-info/src/lib.rs"), "pub fn initialize(build_commit: &'static str) {")
    )
    variants = tuple(args.variants)
    assert len(variants) == len(set(variants)) and len(variants) >= 1
    args.reference = args.reference.resolve()
    args.scratch = args.scratch.resolve()
    args.results = args.results.resolve()
    args.struo = args.struo.resolve()
    args.source = args.source.resolve()
    args.rust_bin = args.rust_bin.resolve()
    assert output(["git", "rev-parse", "HEAD"], args.reference) == CODEX
    assert not output(["git", "status", "--porcelain"], args.reference)
    assert not args.results.exists()
    assert args.scratch.is_dir() if args.reuse_scratch else not args.scratch.exists()
    assert not (args.reference / "codex-rs/target").exists()
    assert not (args.reference / "codex-rs/.struo").exists()
    assert not (args.reference / "codex-rs/struo.toml").exists()
    args.scratch.mkdir(parents=True, exist_ok=args.reuse_scratch)
    args.results.mkdir(parents=True)
    shutil.copy2(__file__, args.results / "run.py")
    assert not output(["git", "ls-files", "--others", "--exclude-standard", "--", "crates"], args.source), "use git add -N for new production files so source.patch includes them"
    source_patch = subprocess.check_output(["git", "diff", "HEAD", "--", "crates", "Cargo.toml", "Cargo.lock"], cwd=args.source, text=True)
    (args.results / "source.patch").write_text(source_patch)
    meta = {
        "utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
        "codex_revision": CODEX,
        "source_revision": output(["git", "rev-parse", "HEAD"], args.source),
        "source_patch_sha256": sha(args.results / "source.patch"),
        "struo_sha256": sha(args.struo),
        "struo_version": output([str(args.struo), "--version"]),
        "rustc": output([str(args.rust_bin / "rustc"), "-vV"]),
        "rustc_sha256": sha(args.rust_bin / "rustc"),
        "cargo": output([str(args.rust_bin / "cargo"), "-vV"]),
        "cargo_sha256": sha(args.rust_bin / "cargo"),
        "harness_sha256": sha(Path(__file__)),
        "rounds": args.rounds,
        "edit_scope": args.edit_scope,
        "variants": variants,
        "edit_namespace": os.environ['EDIT_NAMESPACE'],
        "reuse_scratch": args.reuse_scratch,
        "cache_max_size": args.cache_max_size,
        "state_max_size": args.state_max_size,
        "cpu_affinity": sorted(os.sched_getaffinity(0)),
        "cpu": Path("/proc/cpuinfo").read_text(),
        "memory": Path("/proc/meminfo").read_text(),
        "uname": output(["uname", "-a"]),
        "storage": output(["df", "-B1", "-T", str(args.scratch)]),
        "cc": output(["cc", "--version"]),
        "compiler_sampling": "All routes: sample live process arguments and response files every 100ms; may miss short-lived processes.",
        "restore_policy": "After warm samples, remove each final CLI artifact before rebuilding the original source; this checks missing-output and revert recovery while leaving staging headroom. Restore timings are not warm samples.",
        "rustflags": args.rustflags,
        "policy": "Sequential seeds, rotating successive edits; native Cargo incremental defaults; Struo local state off/on with recorded disk budgets; only the recorded RUSTFLAGS override, no profile overrides. Fresh seeds start with empty client download and build caches; reused seeds are preparation, not cold observations. Scratch is retained.",
    }
    meta["cgroup"] = {}
    for file in ("memory.max", "cpu.max", "cpuset.cpus.effective"):
        path = CGROUP / file
        meta["cgroup"][file] = path.read_text() if path.exists() else None
    (args.results / "meta.json").write_text(json.dumps(meta, indent=2) + "\n")
    environments = {}
    originals = {}
    for variant in variants:
        base = args.scratch / variant
        checkout = base / "checkout"
        if args.reuse_scratch:
            assert output(["git", "rev-parse", "HEAD"], checkout) == CODEX
            assert not output(["git", "status", "--porcelain", "--untracked-files=no"], checkout)
        else:
            subprocess.run(["git", "clone", "--quiet", "--shared", str(args.reference), str(checkout)], check=True)
            subprocess.run(["git", "checkout", "--quiet", "--detach", CODEX], cwd=checkout, check=True)
        env = {"PATH": f"{args.rust_bin}:/usr/local/bin:/usr/bin:/bin", "USER": "user", "LANG": "C.UTF-8", "TERM": "dumb"}
        for key, relative in [("HOME", "home"), ("CARGO_HOME", "cargo-home"), ("XDG_CACHE_HOME", "cache"), ("XDG_CONFIG_HOME", "config"), ("XDG_STATE_HOME", "logs"), ("TMPDIR", "tmp")]:
            path = base / relative
            path.mkdir(exist_ok=args.reuse_scratch)
            env[key] = str(path)
        if args.cache_max_size and variant != "cargo":
            env["STRUO_CACHE_MAX_SIZE"] = args.cache_max_size
        if args.rustflags is not None:
            env["RUSTFLAGS"] = args.rustflags
        environments[variant] = env
        originals[variant] = (checkout / edit_path).read_text()
        if variant == "incremental":
            manifest = checkout / "codex-rs/struo.toml"
            expected = '[local_execution_state]\nenabled = true\nmax_size = ' + json.dumps(args.state_max_size) + '\n'
            if args.reuse_scratch:
                assert manifest.read_text() == expected
            else:
                manifest.write_text(expected)
        else:
            assert not (checkout / "codex-rs/struo.toml").exists()
        (args.results / variant).mkdir()

    meta["initial_cache_state"] = {}
    for variant in variants:
        state = {key: not any(Path(environments[variant][key]).iterdir()) for key in ("CARGO_HOME", "XDG_CACHE_HOME")}
        state["cargo_target_absent"] = not (args.scratch / variant / "checkout/codex-rs/target").exists()
        state["struo_outputs_absent"] = not (args.scratch / variant / "checkout/codex-rs/.struo").exists()
        if not args.reuse_scratch:
            assert all(state.values()), state
        meta["initial_cache_state"][variant] = state
    (args.results / "meta.json").write_text(json.dumps(meta, indent=2) + "\n")

    def measure(variant, scenario):
        checkout = args.scratch / variant / "checkout"
        command = ([str(args.rust_bin / "cargo"), "build", "-p", "codex-cli", "--bin", "codex"] if variant == "cargo" else [str(args.struo), "--format", "json", "build", "cargo_codex_cli_bin_codex"])
        folder = args.results / variant
        with (folder / f"{scenario}.stdout").open("wb") as stdout, (folder / f"{scenario}.stderr").open("wb") as stderr:
            started = time.perf_counter()
            process = subprocess.Popen(command, cwd=checkout / "codex-rs", env=environments[variant], stdout=stdout, stderr=stderr)
            stop = threading.Event()
            monitor = threading.Thread(target=observe, args=(process.pid, stop, folder / f"{scenario}.execs.jsonl",checkout/'codex-rs'), daemon=True)
            monitor.start()
            code = process.wait()
            elapsed = time.perf_counter() - started
            stop.set()
            monitor.join()
        record = {"variant": variant, "scenario": scenario, "elapsed_seconds": elapsed, "exit": code, "command": command, "environment": environments[variant]}
        append(args.results / "samples.jsonl", record)
        print(json.dumps(record), flush=True)
        assert code == 0, record

    binaries = {variant: args.scratch / variant / "checkout/codex-rs" / ("target/debug/codex" if variant == "cargo" else ".struo/out/cargo_codex_cli_bin_codex/codex") for variant in variants}

    def validate(variant, scenario, marker=None):
        checkout = args.scratch / variant / "checkout"
        binary = binaries[variant]
        version = subprocess.run([str(binary), "--version"], cwd=checkout / "codex-rs", env=environments[variant], text=True, capture_output=True)
        with binary.open("rb") as handle, mmap.mmap(handle.fileno(), 0, access=mmap.ACCESS_READ) as mapped:
            found = mapped.find(marker.encode()) >= 0 if marker else None
            any_marker = mapped.find(b"codex_incremental_") >= 0
        record = {"variant": variant, "scenario": scenario, "sha256": sha(binary), "size_bytes": binary.stat().st_size, "version_exit": version.returncode, "version_stdout": version.stdout, "marker": marker, "marker_present": found, "any_edit_marker_present": any_marker}
        append(args.results / "validations.jsonl", record)
        assert version.returncode == 0 and version.stdout.strip() == "codex-cli 0.0.0", record
        assert marker is None or found, record
        assert marker is not None or not any_marker, "baseline still contains an edit marker"
        return record["sha256"]

    hashes = {variant: set() for variant in variants}
    for variant in variants:
        measure(variant, "seed")
        hashes[variant].add(validate(variant, "seed"))
    try:
        orders = list(itertools.permutations(variants))
        for round in range(1, args.rounds + 1):
            order = orders[(round - 1) % len(orders)]
            for variant in order:
                measure(variant, f"noop-{round}")
            marker = f"codex_incremental_{args.edit_scope}_{meta['edit_namespace']}_{round:03d}"
            patches = []
            for variant in order:
                checkout = args.scratch / variant / "checkout"
                assert originals[variant].count(needle) == 1
                changed = originals[variant].replace(needle, needle + f'\n    let _ = std::hint::black_box("{marker}");', 1)
                (checkout / edit_path).write_text(changed)
                patch = output(["git", "diff", "--", str(edit_path)], checkout)
                patches.append(patch)
                assert all(p == patch for p in patches), "source edits must match"
                (args.results / variant / f"edit-{round}.patch").write_text(patch)
                measure(variant, f"edit-{round}")
                if variant != "cargo":
                    reports = [json.loads(line) for line in (args.results / variant / f"edit-{round}.stdout").read_text().splitlines() if line.startswith("{")]
                    assert any(report.get("target") == "cargo_codex_cli_bin_codex" and report.get("cache") == "miss" for report in reports), "fresh semantic edit reused a cached root artifact"
                digest = validate(variant, f"edit-{round}", marker)
                assert digest not in hashes[variant], "edit did not change the binary"
                hashes[variant].add(digest)
            if args.cache_max_size:
                for variant in (variant for variant in variants if variant != "cargo"):
                    command = [str(args.struo), "--format", "json", "cache", "gc", "--max-size", args.cache_max_size]
                    started = time.perf_counter()
                    result = subprocess.run(command, cwd=args.scratch / variant / "checkout/codex-rs", env=environments[variant], text=True, capture_output=True)
                    append(args.results / "maintenance.jsonl", {"round": round, "variant": variant, "command": command, "elapsed_seconds": time.perf_counter() - started, "exit": result.returncode, "stdout": result.stdout, "stderr": result.stderr})
                    assert result.returncode == 0, result.stderr
    finally:
        for variant in variants:
            (args.scratch / variant / "checkout" / edit_path).write_text(originals[variant])
    for variant in variants:
        binaries[variant].unlink()
        measure(variant, "restore")
        validate(variant, "restore")
        shutil.copytree(args.scratch / variant / "logs", args.results / variant / "logs")
    samples = [json.loads(line) for line in (args.results / "samples.jsonl").read_text().splitlines()]
    cells = []
    for variant in variants:
        for scenario in ("noop", "edit"):
            times = [r["elapsed_seconds"] for r in samples if r["variant"] == variant and r["scenario"].startswith(scenario + "-")]
            cells.append({"variant": variant, "scenario": scenario, "n": len(times), "median_seconds": statistics.median(times), "min_seconds": min(times), "max_seconds": max(times)})
    (args.results / "summary.json").write_text(json.dumps(cells, indent=2) + "\n")
    (args.results / "completed.json").write_text(json.dumps({"harness_sha256": sha(Path(__file__))}) + "\n")


if __name__ == "__main__":
    main()
