import datetime
import importlib.util
import json
import os
from pathlib import Path
import shutil
import sys
import time

REPO = Path.cwd()
spec = importlib.util.spec_from_file_location("warm_edit", REPO / "benchmarks/codex/warm-edit.py")
harness = importlib.util.module_from_spec(spec)
spec.loader.exec_module(harness)


def observe(pid, stop, path):
    clock = os.sysconf("SC_CLK_TCK")
    started = time.perf_counter()
    records = {}
    active = {}
    with path.open("w") as output:
        while True:
            now = time.perf_counter()
            queue = [pid]
            visited = set()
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
                    argv = [arg.decode(errors="replace") for arg in (proc / "cmdline").read_bytes().rstrip(b"\0").split(b"\0")]
                    if not argv[0]:
                        continue
                    key = (current, argv[0])
                    if key in records:
                        continue
                    if current in active:
                        previous = records[active[current]]
                        previous["exit_upper_seconds"] = now - started
                        previous["end_reason"] = "exec transition"
                    active[current] = key
                    responses = {}
                    for arg in argv[1:]:
                        if arg.startswith("@"):
                            file = Path(arg[1:])
                            if not file.is_absolute():
                                file = proc / "cwd" / file
                            responses[arg] = file.read_text()
                    record = {"utc": datetime.datetime.now(datetime.timezone.utc).isoformat(), "pid": current, "argv": argv, "response_files": responses}
                    if Path(argv[0]).name in ("rustc", "cc", "collect2", "rust-lld"):
                        output.write(json.dumps(record) + "\n")
                        output.flush()
                    records[key] = {**record, "first_seen_seconds": now - started, "last_seen_seconds": now - started, "exit_upper_seconds": None}
                except (OSError, ValueError):
                    continue
            for record in records.values():
                if record["exit_upper_seconds"] is not None:
                    continue
                current = record["pid"]
                try:
                    fields = Path(f"/proc/{current}/stat").read_text().rpartition(")")[2].split()
                    if fields[0] == "Z":
                        record["exit_upper_seconds"] = now - started
                        continue
                    record["last_seen_seconds"] = now - started
                    record["cpu_user_seconds"] = int(fields[11]) / clock
                    record["cpu_system_seconds"] = int(fields[12]) / clock
                    record["process_start_monotonic_seconds"] = int(fields[19]) / clock
                except (OSError, ValueError):
                    record["exit_upper_seconds"] = now - started
            if stop.is_set():
                break
            stop.wait(0.1)
    with path.with_suffix(".lifetimes.jsonl").open("w") as output:
        for record in records.values():
            output.write(json.dumps(record) + "\n")


harness.observe = observe
destination = Path(sys.argv[3]).resolve()
try:
    harness.main()
finally:
    if destination.exists():
        shutil.copy2(__file__, destination / "trace-driver.py")
        (destination / "diagnostic-scope.json").write_text(json.dumps({
            "scope": "Separate process-lifetime diagnostic, not a replacement benchmark population",
            "sampler_version": 2,
            "sampling_seconds": 0.1,
            "limitations": "First/last observations bracket process lifetimes to sampling precision; may miss short-lived processes and final CPU ticks. Compiler lifetime includes its linker child. Do not add nested lifetimes together.",
            "cargo_source_revision": "5f94df4789f005f9a352888e8355ffc645b7ed0e",
        }, indent=2) + "\n")
