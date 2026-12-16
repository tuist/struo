import datetime
import importlib.util
import json
import mmap
import os
from pathlib import Path
import shutil
import subprocess
import threading
import time

root = Path.cwd()
spec = importlib.util.spec_from_file_location("driver", root / "benchmarks/codex/warm-edit.py")
driver = importlib.util.module_from_spec(spec)
spec.loader.exec_module(driver)
reference = root / ".struo/benchmarks/codex-reference"
scratch = root / ".struo/benchmarks/codex-final-state"
results = root / ".amp/in/orb-backup/codex-final-cold-cargo"
rust = Path.home() / ".rustup/toolchains/1.99.1-x86_64-unknown-linux-gnu/bin"
assert not scratch.exists() and not results.exists()
assert driver.output(["git", "rev-parse", "HEAD"], reference) == driver.CODEX
assert not driver.output(["git", "status", "--porcelain"], reference)
results.mkdir()
shutil.copy2(__file__, results / "run.py")
shutil.copy2(root / "benchmarks/codex/warm-edit.py", results / "warm-edit.py")
for variant in ("cargo", "stateless"):
    checkout = scratch / variant / "checkout"
    subprocess.run(["git", "clone", "--quiet", "--shared", str(reference), str(checkout)], check=True)
    subprocess.run(["git", "checkout", "--quiet", "--detach", driver.CODEX], cwd=checkout, check=True)
    assert not (checkout / "codex-rs/target").exists()
    assert not (checkout / "codex-rs/.struo").exists()
    assert not (checkout / "codex-rs/struo.toml").exists()
base = scratch / "cargo"
checkout = base / "checkout"
env = {"PATH": f"{rust}:/usr/local/bin:/usr/bin:/bin", "USER": "user", "LANG": "C.UTF-8", "TERM": "dumb"}
for key, relative in [("HOME", "home"), ("CARGO_HOME", "cargo-home"), ("XDG_CACHE_HOME", "cache"), ("XDG_CONFIG_HOME", "config"), ("XDG_STATE_HOME", "logs"), ("TMPDIR", "tmp")]:
    directory = base / relative
    directory.mkdir()
    assert not any(directory.iterdir())
    env[key] = str(directory)
env["RUSTFLAGS"] = "-C linker=/usr/bin/cc -C link-arg=-fuse-ld=mold -C link-arg=-Wl,--threads=16"
command = [str(rust / "cargo"), "build", "-p", "codex-cli", "--bin", "codex"]
meta = {
    "utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
    "codex_revision": driver.CODEX,
    "source_revision": driver.output(["git", "rev-parse", "HEAD"], root),
    "rustc": driver.output([str(rust / "rustc"), "-vV"]),
    "rustc_sha256": driver.sha(rust / "rustc"),
    "cargo": driver.output([str(rust / "cargo"), "-vV"]),
    "cargo_sha256": driver.sha(rust / "cargo"),
    "cpu_affinity": sorted(os.sched_getaffinity(0)),
    "cpu": Path("/proc/cpuinfo").read_text(),
    "memory": Path("/proc/meminfo").read_text(),
    "memory_limit": Path("/sys/fs/cgroup/amp.slice/amp-workload.slice/memory.max").read_text(),
    "storage": driver.output(["df", "-B1", "-T", str(scratch)]),
    "processes_before": driver.output(["ps", "-eo", "pid,ppid,pcpu,comm"]),
    "command": command,
    "environment": env,
    "initial_download_and_build_caches_empty": True,
    "policy": "One native cold observation on physical ext4, toolchain installed, empty client downloads and build outputs. Retain this exact state for the following warm comparison. Network conditions and OS page caches are not controlled.",
}
(results / "meta.json").write_text(json.dumps(meta, indent=2) + "\n")
with (results / "cold.stdout").open("wb") as stdout, (results / "cold.stderr").open("wb") as stderr:
    start = time.perf_counter()
    process = subprocess.Popen(command, cwd=checkout / "codex-rs", env=env, stdout=stdout, stderr=stderr)
    stop = threading.Event()
    monitor = threading.Thread(target=driver.observe, args=(process.pid, stop, results / "cold.execs.jsonl"), daemon=True)
    monitor.start()
    code = process.wait()
    elapsed = time.perf_counter() - start
    stop.set()
    monitor.join()
sample = {"variant": "cargo", "scenario": "cold", "elapsed_seconds": elapsed, "exit": code}
(results / "sample.json").write_text(json.dumps(sample, indent=2) + "\n")
print(json.dumps(sample), flush=True)
assert code == 0
binary = checkout / "codex-rs/target/debug/codex"
version = subprocess.run([str(binary), "--version"], cwd=checkout / "codex-rs", env=env, capture_output=True, text=True)
with binary.open("rb") as handle, mmap.mmap(handle.fileno(), 0, access=mmap.ACCESS_READ) as mapped:
    any_marker = mapped.find(b"codex_incremental_") >= 0
validation = {"sha256": driver.sha(binary), "size_bytes": binary.stat().st_size, "version_exit": version.returncode, "version_stdout": version.stdout, "any_edit_marker_present": any_marker}
(results / "validation.json").write_text(json.dumps(validation, indent=2) + "\n")
assert not any_marker and version.returncode == 0 and version.stdout.strip() == "codex-cli 0.0.0"
assert not driver.output(["git", "status", "--porcelain", "--untracked-files=no"], checkout)
(results / "completed.json").write_text(json.dumps({"harness_sha256": driver.sha(Path(__file__))}) + "\n")
