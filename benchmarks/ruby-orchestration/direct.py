#!/usr/bin/env python3
"""Pair full Struo RSpec coverage runs with the same two native examples."""

import argparse
import json
import math
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import tempfile

from run import ROOT, checked, command, sha256, write_json


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("results", type=Path)
    parser.add_argument("--base", required=True)
    parser.add_argument("--candidate")
    parser.add_argument("--rounds", type=int, default=20)
    opts = parser.parse_args()
    binaries = {name: getattr(opts, name).resolve(strict=True) for name in ("before", "after")}
    binaries["same_binary_adapter"] = binaries["after"]
    runner = shutil.which("rspec")
    assert runner
    raw = opts.results.resolve() / "raw"
    raw.mkdir(parents=True)
    cpu = next((line.partition(":")[2].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                if line.startswith("model name")), "unknown")
    memory = Path("/sys/fs/cgroup/memory.max")
    write_json(raw.parent / "meta.json", {
        "base": opts.base, "rounds": opts.rounds,
        "candidate": opts.candidate, "host": platform.platform(), "cpu": cpu,
        "available_cpus": len(os.sched_getaffinity(0)),
        "memory_limit": memory.read_text().strip() if memory.exists() else None,
        "rust": command(["rustc", "--version"]),
        "ruby": command(["ruby", "--version"]), "rspec": command([runner, "--version"]),
        "sha256": {key: sha256(path) for key, path in binaries.items()},
    })
    prefix = "crates/struo-frontend/prelude/examples/rspec-test-minimal/"
    fixture = command(["git", "ls-tree", "-r", "--name-only", opts.base, prefix], cwd=ROOT).splitlines()
    samples = []
    with tempfile.TemporaryDirectory(prefix="struo-rspec-direct-") as scratch:
        work, envs = {}, {}
        for name in (*binaries, "native"):
            root = Path(scratch) / name
            work[name] = root / "workspace"
            envs[name] = {**os.environ, "STRUO_CHANGE_TRACKER": "off", "STRUO_CACHE_PROVIDER": "local",
                          **{f"XDG_{key}_HOME": str(root / key) for key in ("STATE", "CACHE", "CONFIG", "DATA")}}
            for path in fixture:
                dest = work[name] / path.removeprefix(prefix)
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(subprocess.check_output(["git", "show", f"{opts.base}:{path}"], cwd=ROOT))
            (work[name] / "product.rb").write_text("def product(value); value; end\n")
            for spec in (work[name] / "spec").glob("*_spec.rb"):
                spec.write_text('require_relative "../product"\n' + spec.read_text()
                                .replace('expect(2 + 2)', 'expect(product(2 + 2))')
                                .replace('expect("struo".upcase)', 'expect(product("struo".upcase))'))
            if (work[name] / "struo.toml").exists():
                command([binaries["after"], "-C", str(work[name]), "edit", "migrate"], cwd=work[name])
            manifest = work[name] / "struo.star"
            manifest.write_text(manifest.read_text().replace(
                'name = "tests",', 'name = "tests", compact_inventory = True, coverage_per_test = True, coverage_sources = ["product.rb"],'
                + (" direct_inventory = True," if name == "after" else "")))
        for turn in range(-1, opts.rounds):
            order = ["before", "after"] if turn % 2 == 0 else ["after", "before"]
            order.insert((turn // 2) % 3, "same_binary_adapter")
            order.insert(turn % 4, "native")
            pair, outputs = [], []
            for name in order:
                evidence = raw / f"{turn + 1:02}-{name}"
                evidence.mkdir()
                cwd = work[name]
                if name == "native":
                    (cwd / "native.json").unlink(missing_ok=True)
                    argv = [runner, "spec", "--dry-run", "--format", "RSpec::Core::Formatters::JsonFormatter",
                            "--out", "native.json"]
                else:
                    out = cwd / ".struo/out/tests/test"
                    for report in ("inventory.json", "rspec-results.json", "test_results.json"):
                        (out / report).unlink(missing_ok=True)
                    shutil.rmtree(out / "observations", ignore_errors=True)
                    argv = [binaries[name], "test", "tests", "--format", "json"]
                seconds, rss = checked(argv, cwd, envs[name], evidence)
                if name == "native":
                    report = cwd / "native.json"
                    ids = sorted("tests::" + item["id"] for item in json.loads(report.read_bytes())["examples"])
                else:
                    out = cwd / ".struo/out/tests/test"
                    report = out / "inventory.json"
                    ids = json.loads(report.read_bytes())["units"]
                    results = out / "test_results.json"
                    test_results = json.loads(results.read_bytes())
                    assert test_results["summary"]["passed"] == 2
                    coverage = test_results["coverage_evidence"]
                    assert coverage["status"] == "collected" and coverage["paths"] == ["product.rb"]
                    assert [scope["files"] for scope in coverage["scopes"]] == [[0], [0]]
                    assert len(list((out / "observations").glob("*/test_results.json"))) == 2
                    shutil.copyfile(results, evidence / results.name)
                assert len(ids) == 2
                outputs.append(ids)
                shutil.copyfile(report, evidence / report.name)
                pair.append({"variant": name, "seconds": seconds, "peak_rss_kib": rss})
            assert all(ids == outputs[0] for ids in outputs)
            if turn >= 0:
                samples.append(pair)
    write_json(raw.parent / "samples.json", samples)
    summary = {}
    for name in (*binaries, "native"):
        values = sorted(row["seconds"] for pair in samples for row in pair if row["variant"] == name)
        summary[name] = {"median_s": statistics.median(values), "p95_s": values[math.ceil(.95 * len(values)) - 1]}
    paired = [{row["variant"]: row["seconds"] for row in pair} for pair in samples]
    for control in ("before", "same_binary_adapter"):
        summary[f"paired_after_over_{control}"] = {
            "median": statistics.median(pair["after"] / pair[control] for pair in paired),
            "after_slower_rounds": sum(pair["after"] > pair[control] for pair in paired),
        }
    write_json(raw.parent / "summary.json", summary)
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
