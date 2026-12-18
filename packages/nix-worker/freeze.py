#!/usr/bin/env python3
import argparse
import json
import re
import subprocess
import tempfile
from pathlib import Path


def query(*args):
    return subprocess.check_output(args, text=True).splitlines()


def main():
    parser = argparse.ArgumentParser(description="Freeze a Nix derivation graph and seed export for Struo.")
    parser.add_argument("derivation", help="exact root .drv path from a pinned Nix evaluation")
    parser.add_argument("directory", type=Path, help="new directory for graph.json and seed.export")
    parser.add_argument("--prebuilt", action="append", default=[], metavar="DRV",
                        help="stop at this derivation and seed all its realized outputs")
    args = parser.parse_args()
    if args.directory.exists():
        parser.error(f"output directory already exists: {args.directory}")
    prefix = "/nix/store/"
    prebuilt = set(args.prebuilt)
    for drv in [args.derivation, *prebuilt]:
        if not re.fullmatch(r"/nix/store/[0123456789abcdfghijklmnpqrsvwxyz]{32}-[A-Za-z0-9+._?=-]+\.drv", drv):
            parser.error(f"expected an exact /nix/store derivation path: {drv}")
    if args.derivation in prebuilt:
        parser.error("the root derivation must be built, not preseeded")
    raw = json.loads(subprocess.check_output([
        "nix", "--extra-experimental-features", "nix-command", "derivation",
        "show", "--recursive", args.derivation,
    ]))
    if raw.get("version") != 4:
        parser.error("expected version 4 derivation JSON (use Nix 2.34)")
    entries = raw["derivations"]
    system = entries[args.derivation.removeprefix(prefix)]["system"]
    graph, planned, cuts = {}, set(), set()
    pending = [args.derivation]
    while pending:
        drv = pending.pop()
        if drv in graph or drv in cuts:
            continue
        if drv in prebuilt:
            cuts.add(drv)
            continue
        entry = entries[drv.removeprefix(prefix)]
        if entry["system"] != system:
            parser.error(f"{drv} has a different system; preseed it or use a single-system closure")
        outputs = [output.get("path") for output in entry["outputs"].values()]
        if not outputs or not all(outputs):
            parser.error(f"{drv} needs static, known output paths")
        planned.update(prefix + output for output in outputs)
        dependencies = entry["inputs"]["drvs"]
        if any(dep["dynamicOutputs"] for dep in dependencies.values()):
            parser.error(f"{drv} uses dynamic derivation dependencies")
        direct = sorted(prefix + key for key in dependencies)
        graph[drv] = {"system": system, "inputs": [dep for dep in direct if dep not in prebuilt]}
        pending.extend(direct)
    if len(graph) > 4096:
        parser.error("a Nix graph may contain at most 4096 derivations")
    if prebuilt - cuts:
        parser.error("unused prebuilt derivations: " + ", ".join(sorted(prebuilt - cuts)))
    seed_roots = [args.derivation]
    for drv in sorted(cuts):
        seed_roots.extend(query("nix-store", "--query", "--outputs", drv))
    seed = sorted(set(query("nix-store", "--query", "--requisites", *seed_roots)))
    overlap = planned.intersection(seed)
    if overlap:
        parser.error("seed contains outputs scheduled for building: " + ", ".join(sorted(overlap)))
    with tempfile.TemporaryDirectory(dir=args.directory.parent) as temporary:
        staging = Path(temporary) / "closure"
        staging.mkdir()
        (staging / "graph.json").write_text(json.dumps({"version": 1, "derivations": graph}, indent=2, sort_keys=True) + "\n")
        with (staging / "seed.export").open("wb") as archive:
            subprocess.run(["nix-store", "--export", *seed], stdout=archive, check=True)
        staging.rename(args.directory)


if __name__ == "__main__":
    main()
