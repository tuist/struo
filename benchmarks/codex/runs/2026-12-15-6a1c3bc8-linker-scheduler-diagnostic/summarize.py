import json
from pathlib import Path
import statistics
import sys


root = Path(sys.argv[1]).resolve()


def rows(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def stats(values):
    return {
        "n": len(values),
        "median_seconds": statistics.median(values),
        "range_seconds": [min(values), max(values)],
    }


linker = rows(root / "codex-linker-replay-v3/samples.jsonl")
linker_checks = rows(root / "codex-linker-replay-v3/validations.jsonl")
assert len(linker) == len(linker_checks) == 16
assert all(row["exit"] == 0 for row in linker)
assert all(row["marker_present"] and row["version"] == "codex-cli 0.0.0" for row in linker_checks)
lld_hashes = {row["sha256"] for row in linker_checks if row["configuration"].startswith("lld")}
assert len(lld_hashes) == 1
linker_stats = {
    name: stats([row["elapsed_seconds"] for row in linker if row["configuration"] == name and row["scope"] == "measured"])
    for name in sorted({row["configuration"] for row in linker})
}
assert all(row["n"] == 3 for row in linker_stats.values())

model = rows(root / "scheduler-model.jsonl")
assert len(model) == 26
assert all(row["correct"] and row["edges"] == 2400000 for row in model)
model_stats = {
    name: stats([row["seconds"] for row in model if row["fused"] == fused and row["round"] > 0])
    for name, fused in [("baseline", False), ("patched", True)]
}
assert all(row["n"] == 12 for row in model_stats.values())

engine_root = root / "codex-scheduler-lookup-isolated"
engine = rows(engine_root / "samples.jsonl")
engine_checks = rows(engine_root / "validations.jsonl")
assert len(engine) == len(engine_checks) == 26
assert all(row["exit"] == 0 for row in engine)
engine_stats = {}
for name in ["baseline", "patched"]:
    prepared = None
    for check in engine_checks:
        if check["variant"] != name:
            continue
        if check["label"].startswith("prepare"):
            prepared = check["sha256"]
        else:
            assert check["sha256"] == prepared
            events = rows(engine_root / f"{check['label']}-{name}.stdout")
            assert any(event.get("target") == "cargo_codex_cli_bin_codex" and event.get("cache") == "hit" for event in events)
    engine_stats[name] = stats([row["elapsed_seconds"] for row in engine if row["variant"] == name and not row["label"].startswith("prepare")])
    assert engine_stats[name]["n"] == 6

paired_ratios = []
for round in range(1, 7):
    pair = {row["variant"]: row["elapsed_seconds"] for row in engine if row["label"] == str(round)}
    paired_ratios.append(pair["patched"] / pair["baseline"])

trace = json.loads((root / "codex-linker-replay-v3/lld-trace.json").read_text())["traceEvents"]
trace = sorted(
    [{"name": row["name"], "seconds": row["dur"] / 1e6} for row in trace if row.get("ph") == "X" and not row["name"].startswith("Total ")],
    key=lambda row: row["seconds"], reverse=True,
)[:20]

print(json.dumps({
    "scope": "Unpublished diagnostics; standalone linker, synthetic scheduling and unchanged-source graph validation are separate experiments.",
    "linker": linker_stats,
    "linker_ratio_of_medians_lld_over_mold": linker_stats["lld-default"]["median_seconds"] / linker_stats["mold-16"]["median_seconds"],
    "scheduler_model": model_stats,
    "graph_validation": engine_stats,
    "graph_validation_patched_over_baseline_median_paired_ratio": statistics.median(paired_ratios),
    "graph_validation_patched_over_baseline_pair_ratios": paired_ratios,
    "lld_preparation_trace_longest_spans_overlapping": trace,
    "checks_passed": True,
}, indent=2))
