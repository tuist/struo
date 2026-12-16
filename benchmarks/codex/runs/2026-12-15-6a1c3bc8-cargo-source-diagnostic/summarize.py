import json
from pathlib import Path
import sys

root = Path(sys.argv[1])
samples = {(row["variant"], row["scenario"]): row for row in map(json.loads, (root / "samples.jsonl").read_text().splitlines())}
result = []
for file in sorted(root.glob("*/edit-*.lifetimes.jsonl")):
    variant = file.parent.name
    scenario = file.name.split(".")[0]
    compilers = []
    linkers = []
    for row in map(json.loads, file.read_text().splitlines()):
        name = Path(row["argv"][0]).name
        if name not in ("rustc", "rust-lld"):
            continue
        assert row["exit_upper_seconds"] is not None
        if name == "rust-lld":
            linkers.append(row)
            continue
        args = row["argv"][:]
        for response in row["response_files"].values():
            args.extend(response.splitlines())
        if "--crate-name" in args:
            compilers.append((args[args.index("--crate-name") + 1], row))
    assert sorted(name for name, _ in compilers) == (["codex", "codex_cli"] if variant == "cargo" else ["codex"])
    assert len(linkers) == 1
    compiler = next(row for name, row in compilers if name == "codex")
    linker = linkers[0]
    total = samples[variant, scenario]["elapsed_seconds"]
    before = compiler["first_seen_seconds"]
    rustc = compiler["exit_upper_seconds"] - before
    after = total - compiler["exit_upper_seconds"]
    assert min(before, rustc, after) >= 0
    result.append({
        "variant": variant,
        "scenario": scenario,
        "total_seconds": total,
        "before_root_rustc_seconds": before,
        "root_rustc_including_linker_seconds": rustc,
        "after_root_rustc_seconds": after,
        "linker_subset_seconds": linker["exit_upper_seconds"] - linker["first_seen_seconds"],
        "compiled_crates": [name for name, _ in compilers],
        "scope": "100ms sampled diagnostic; linker is nested in rustc; not additive with root rustc duration",
    })
assert len(result) == 6
print(json.dumps(result, indent=2))
