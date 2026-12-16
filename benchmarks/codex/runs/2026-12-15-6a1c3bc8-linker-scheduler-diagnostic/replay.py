import hashlib
import json
import mmap
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import time

capture = Path(sys.argv[1]).resolve()
destination = Path(sys.argv[2]).resolve()
destination.mkdir(exist_ok=False)
shutil.copy2(__file__, destination / "replay.py")
record = json.loads((capture / "linker.json").read_text())
metadata = json.loads((capture / "meta.json").read_text())
argv = [record["copied_inputs"].get(arg, arg) for arg in record["argv"]]
output_index = argv.index("-o") + 1
argv[output_index] = str(destination / "codex")
inputs = sorted({str((Path(record["cwd"]) / arg).resolve()) for i, arg in enumerate(argv[1:], 1) if i != output_index and not arg.startswith("-") and (Path(record["cwd"]) / arg).is_file()})
with (destination / "inputs.jsonl").open("w") as handle:
    for arg in inputs:
        path = Path(arg)
        with path.open("rb") as source:
            digest = hashlib.file_digest(source, "sha256").hexdigest()
        handle.write(json.dumps({"path": arg, "size": path.stat().st_size, "sha256": digest}) + "\n")
configs = {
    "lld-default": argv,
    "mold-16": [shutil.which("mold"), *argv[3:], "--threads=16"],
    "lld-1": [*argv, "--threads=1"],
    "lld-4": [*argv, "--threads=4"],
}
(destination / "meta.json").write_text(json.dumps({"scope": "Standalone warm linker replay on identical inputs; not an end-to-end Cargo/Struo comparison", "capture": str(capture), "affinity": sorted(os.sched_getaffinity(0)), "input_hashing": "Input manifest hashing warms file pages before replay. No compiler runs between cases.", "lld_version": subprocess.check_output([argv[0], "-flavor", "gnu", "--version"], text=True), "mold_version": subprocess.check_output(["mold", "--version"], text=True), "configurations": configs}, indent=2) + "\n")
samples = []
for round in range(4):
    names = list(configs)
    names = names[round:] + names[:round]
    for name in names:
        command = configs[name]
        if round == 0 and name == "lld-default":
            command = [*command, "--time-trace=" + str(destination / "lld-trace.json")]
        started = time.perf_counter()
        with (destination / f"{round}-{name}.stdout").open("wb") as out, (destination / f"{round}-{name}.stderr").open("wb") as err:
            result = subprocess.run(command, cwd=record["cwd"], stdout=out, stderr=err)
        row = {"round": round, "configuration": name, "command": command, "exit": result.returncode, "elapsed_seconds": time.perf_counter() - started, "scope": "preparation" if round == 0 else "measured"}
        with (destination / "samples.jsonl").open("a") as handle:
            handle.write(json.dumps(row) + "\n")
        print(json.dumps(row), flush=True)
        assert result.returncode == 0, (destination / f"{round}-{name}.stderr").read_text()
        binary = destination / "codex"
        assert subprocess.check_output([str(binary), "--version"], cwd=record["cwd"], text=True).strip() == "codex-cli 0.0.0"
        with binary.open("rb") as handle, mmap.mmap(handle.fileno(), 0, access=mmap.ACCESS_READ) as mapped:
            assert mapped.find(metadata["marker"].encode()) >= 0
        with binary.open("rb") as handle:
            digest = hashlib.file_digest(handle, "sha256").hexdigest()
        if name.startswith("lld"):
            assert digest == metadata["changed_sha256"], "Replayed LLD inputs did not reproduce the captured artifact"
        with (destination / "validations.jsonl").open("a") as handle:
            handle.write(json.dumps({"round": round, "configuration": name, "sha256": digest, "size": binary.stat().st_size, "marker_present": True, "version": "codex-cli 0.0.0"}) + "\n")
        if round:
            samples.append(row)
summary = {name: {"n": 3, "median_seconds": statistics.median(row["elapsed_seconds"] for row in samples if row["configuration"] == name), "range_seconds": [min(row["elapsed_seconds"] for row in samples if row["configuration"] == name), max(row["elapsed_seconds"] for row in samples if row["configuration"] == name)]} for name in configs}
(destination / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
print(json.dumps(summary), flush=True)
