#!/usr/bin/env python3
"""Sequential, published-release Codex benchmark. Requires gh, git and Rust 1.99.1."""
import datetime
import hashlib
import json
import mmap
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tarfile
import threading
import time

OUT = Path(__file__).resolve().parent
ROOT = Path(sys.argv[1] if len(sys.argv) > 1 else "/tmp/codex-release-3.3.0-cargo-split")
DOWNLOAD_HOME = Path("/dev/shm/codex-release-3.3.0-cargo-home")
REFERENCE = Path(sys.argv[2] if len(sys.argv) > 2 else "/tmp/codex-ref")
RUST = Path.home() / ".rustup/toolchains/1.99.1-x86_64-unknown-linux-gnu/bin"
CODEX = "6837a0f91427b6e31a8b360befacdab0552bbc36"
ASSET = "struo-3.3.0-x86_64-unknown-linux-gnu.tar.gz"
ASSET_SHA = "5ea8f300007b26755f014fd0a4c2a3ca7ca2c5db80f0849f51b3617ef5fd3101"
STR = OUT / "release/struo"
MAIN = Path("codex-rs/cli/src/main.rs")


def utc():
    return datetime.datetime.now(datetime.timezone.utc).isoformat()


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")


def append(path, value):
    with path.open("a") as handle:
        handle.write(json.dumps(value) + "\n")


def sha(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def setup_command(command, cwd=None):
    result = subprocess.run(command, cwd=cwd, text=True, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT)
    append(OUT / "setup.jsonl", {"utc": utc(), "command": command,
           "cwd": str(cwd) if cwd else None, "exit": result.returncode,
           "output": result.stdout})
    result.check_returncode()
    return result.stdout


def environment(tool):
    base = ROOT / tool
    return {"PATH": f"{RUST}:/usr/local/bin:/usr/bin:/bin",
            "HOME": str(base / "home"), "CARGO_HOME": str(DOWNLOAD_HOME),
            "XDG_CACHE_HOME": str(base / "cache"),
            "XDG_CONFIG_HOME": str(base / "config"),
            "XDG_STATE_HOME": str(OUT / tool / "state"),
            "USER": "user", "LANG": "C.UTF-8", "TERM": "dumb", "TMPDIR": "/tmp"}


def system_snapshot():
    result = {}
    for command in [["uname", "-a"], ["lscpu"], ["nproc"], ["free", "-b"],
                    ["df", "-B1", "/tmp", "/dev/shm", "/workspace"],
                    ["findmnt", "-T", str(ROOT)], ["findmnt", "-T", "/dev/shm"],
                    ["ps", "-eo", "pid,ppid,pcpu,pmem,args", "--sort=-pcpu"]]:
        result[" ".join(command)] = subprocess.run(command, text=True,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT).stdout
    result["affinity"] = sorted(os.sched_getaffinity(0))
    for file in ["/proc/self/cgroup", "/sys/fs/cgroup/memory.max",
                 "/sys/fs/cgroup/cpu.max", "/sys/fs/cgroup/cpuset.cpus.effective"]:
        try:
            result[file] = Path(file).read_text()
        except OSError as error:
            result[file] = str(error)
    return result


def observe(pid, stop, path, metrics):
    seen = set()
    with path.open("w") as handle:
        while not stop.is_set():
            queue = [pid]
            while queue:
                current = queue.pop()
                proc = Path(f"/proc/{current}")
                try:
                    for task in (proc / "task").iterdir():
                        try:
                            queue.extend(map(int, (task / "children").read_text().split()))
                        except OSError:
                            pass
                    if current in seen:
                        continue
                    args = (proc / "cmdline").read_bytes().rstrip(b"\0").split(b"\0")
                    argv = [a.decode(errors="replace") for a in args]
                    name = Path(argv[0]).name if argv else ""
                    if name in ["rustc", "cc", "gcc", "clang", "clang++", "collect2", "rust-lld", "ld.lld", "git"]:
                        seen.add(current)
                        handle.write(json.dumps({"utc": utc(), "pid": current, "argv": argv}) + "\n")
                        handle.flush()
                except (OSError, ValueError, IndexError):
                    continue
            fs = os.statvfs(ROOT)
            metrics["peak_mount_used_bytes"] = max(metrics["peak_mount_used_bytes"],
                (fs.f_blocks - fs.f_bfree) * fs.f_frsize)
            home_fs = os.statvfs("/dev/shm")
            metrics["peak_download_mount_used_bytes"] = max(metrics.get("peak_download_mount_used_bytes", 0),
                (home_fs.f_blocks - home_fs.f_bfree) * home_fs.f_frsize)
            stop.wait(0.1)


def measure(tool, label, checkout):
    folder = OUT / tool
    folder.mkdir(exist_ok=True)
    env = environment(tool)
    cwd = checkout / "codex-rs"
    command = ([str(STR), "--format", "json", "build", "cargo_codex_cli_bin_codex"]
               if tool == "struo" else [str(RUST / "cargo"), "build", "-p", "codex-cli", "--bin", "codex"])
    fs = os.statvfs(ROOT)
    metrics = {"mount_used_before_bytes": (fs.f_blocks - fs.f_bfree) * fs.f_frsize,
               "peak_mount_used_bytes": 0}
    stop = threading.Event()
    before = utc()
    with (folder / f"{label}.stdout").open("wb") as stdout, (folder / f"{label}.stderr").open("wb") as stderr:
        started = time.perf_counter()
        process = subprocess.Popen(command, cwd=cwd, env=env, stdout=stdout, stderr=stderr)
        monitor = threading.Thread(target=observe, args=(process.pid, stop,
            folder / f"{label}.observed-execs.jsonl", metrics), daemon=True)
        monitor.start()
        code = process.wait()
        elapsed = time.perf_counter() - started
        stop.set()
        monitor.join()
    sample = {"tool": tool, "scenario": label, "start_utc": before,
              "end_utc": utc(), "elapsed_seconds": elapsed, "exit": code,
              "command": command, "cwd": str(cwd), "environment": env, **metrics}
    append(OUT / "samples.jsonl", sample)
    print(json.dumps(sample), flush=True)
    return code == 0


def validate(tool, label, checkout, marker=None):
    binary = checkout / "codex-rs" / (".struo/out/cargo_codex_cli_bin_codex/codex"
             if tool == "struo" else "target/debug/codex")
    result = subprocess.run([str(binary), "--version"], env=environment(tool),
                            cwd=checkout / "codex-rs", text=True, capture_output=True)
    found = None
    if marker:
        with binary.open("rb") as handle, mmap.mmap(handle.fileno(), 0, access=mmap.ACCESS_READ) as mapped:
            found = mapped.find(marker.encode()) >= 0
    record = {"tool": tool, "scenario": label, "utc": utc(), "binary": str(binary),
              "size_bytes": binary.stat().st_size, "sha256": sha(binary),
              "version_exit": result.returncode, "version_stdout": result.stdout,
              "version_stderr": result.stderr, "edit_marker": marker,
              "edit_marker_present": found}
    append(OUT / "validations.jsonl", record)
    assert result.returncode == 0 and result.stdout.strip() == "codex-cli 0.0.0", record
    assert marker is None or found, record


def stop_trackers():
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            args = (entry / "cmdline").read_bytes().split(b"\0")
            if str(ROOT).encode() in b" ".join(args) and any(b"change-tracker" == arg for arg in args):
                os.kill(int(entry.name), signal.SIGTERM)
        except (OSError, ProcessLookupError):
            pass


def run_tool(tool):
    base = ROOT / tool
    base.mkdir()
    for key, value in environment(tool).items():
        if key in ["HOME", "CARGO_HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME"]:
            Path(value).mkdir(parents=True)
    checkout = base / "checkout-1"
    shutil.copytree(REFERENCE, checkout, symlinks=True)
    assert setup_command(["git", "rev-parse", "HEAD"], checkout).strip() == CODEX
    assert not setup_command(["git", "status", "--porcelain"], checkout).strip()
    assert not (checkout / "codex-rs/target").exists()
    assert not (checkout / "codex-rs/.struo").exists()
    write_json(OUT / tool / "host-before.json", system_snapshot())
    success = measure(tool, "cold-empty-downloads", checkout)
    if not success:
        success = measure(tool, "resume-after-cold-failure", checkout)
    if not success:
        write_json(OUT / tool / "aborted.json", {"reason": "cold and one resume failed"})
        stop_trackers()
        shutil.rmtree(base)
        return
    validate(tool, "baseline", checkout)
    for run in range(1, 4):
        assert measure(tool, f"noop-{run}", checkout)
    original = (checkout / MAIN).read_text()
    needle = "codex_build_info::initialize!();"
    assert original.count(needle) == 1
    try:
        for run in range(1, 4):
            marker = f"release_bench_leaf_edit_{run:02d}"
            changed = original.replace(needle, needle + f'\n    let _ = std::hint::black_box("{marker}");', 1)
            (checkout / MAIN).write_text(changed)
            patch = subprocess.run(["git", "diff", "--", str(MAIN)], cwd=checkout,
                                   capture_output=True, text=True, check=True).stdout
            (OUT / tool / f"edit-{run}.patch").write_text(patch)
            assert measure(tool, f"edit-sequence-{run}", checkout)
            validate(tool, f"edit-sequence-{run}", checkout, marker)
    finally:
        (checkout / MAIN).write_text(original)
    if tool == "struo":
        assert measure(tool, "restore-baseline-control", checkout)
        validate(tool, "restored-baseline", checkout)
        stop_trackers()
        shutil.rmtree(checkout)
        checkout = base / "checkout-2"
        shutil.copytree(REFERENCE, checkout, symlinks=True)
        assert measure(tool, "second-checkout-local-cache", checkout)
        validate(tool, "second-checkout-local-cache", checkout)
    setup_command(["du", "-sb", str(base)])
    write_json(OUT / tool / "host-after.json", system_snapshot())
    stop_trackers()
    shutil.rmtree(base)


def main():
    assert not ROOT.exists(), f"scratch already exists: {ROOT}"
    assert not DOWNLOAD_HOME.exists(), f"download home already exists: {DOWNLOAD_HOME}"
    assert shutil.disk_usage("/tmp").free > 21_000_000_000, "need 21 GB free for outputs and linker temporaries"
    assert shutil.disk_usage("/dev/shm").free > 6_000_000_000, "need 6 GB free for downloads"
    assert not (OUT / "samples.jsonl").exists(), "refusing to overwrite evidence"
    ROOT.mkdir()
    (OUT / "release").mkdir()
    setup_command(["gh", "release", "download", "3.3.0", "--repo", "tuist/struo",
                   "--pattern", ASSET + "*", "--dir", str(OUT / "release")])
    release_metadata = setup_command(["gh", "release", "view", "3.3.0", "--repo", "tuist/struo",
                                      "--json", "tagName,publishedAt,assets"])
    (OUT / "release-metadata.json").write_text(release_metadata)
    tag_metadata = setup_command(["gh", "api", "repos/tuist/struo/git/ref/tags/3.3.0"])
    (OUT / "release-tag.json").write_text(tag_metadata)
    archive = OUT / "release" / ASSET
    assert sha(archive) == ASSET_SHA
    setup_command(["sha256sum", "-c", ASSET + ".sha256"], OUT / "release")
    with tarfile.open(archive) as handle:
        handle.extractall(OUT / "release", filter="data")
    if not STR.exists():
        matches = list((OUT / "release").rglob("struo"))
        assert len(matches) == 1, matches
        shutil.copy2(matches[0], STR)
    assert setup_command(["git", "rev-parse", "HEAD"], REFERENCE).strip() == CODEX
    assert not setup_command(["git", "status", "--porcelain"], REFERENCE).strip()
    versions = {"struo": setup_command([str(STR), "--version"]),
                "rustc": setup_command([str(RUST / "rustc"), "-vV"]),
                "cargo": setup_command([str(RUST / "cargo"), "-vV"]),
                "cc": setup_command(["cc", "--version"]),
                "lld": setup_command(["ld.lld", "--version"])}
    assert "3.3.0" in versions["struo"]
    write_json(OUT / "attestation-before.json", {"utc": utc(), "codex_revision": CODEX,
        "release_asset": ASSET, "asset_sha256": sha(archive), "struo_sha256": sha(STR),
        "rustc_sha256": sha(RUST / "rustc"), "cargo_sha256": sha(RUST / "cargo"),
        "harness_sha256": sha(Path(__file__)), "versions": versions,
        "host": system_snapshot(), "execution_order": ["cargo"],
        "compiler_argv_capture": "sampled live process argv every 100ms; short processes may be missed",
        "policy": "toolchains preinstalled; separate initially empty tool download/build caches; native defaults; no profile/incremental/RUSTFLAGS overrides; successive edits"})
    for tool in ["cargo"]:
        run_tool(tool)
    setup_command(["du", "-sb", str(DOWNLOAD_HOME)])
    shutil.rmtree(DOWNLOAD_HOME)
    write_json(OUT / "completed.json", {"utc": utc(), "harness_sha256": sha(Path(__file__)),
                                       "struo_sha256": sha(STR)})


if __name__ == "__main__":
    main()
