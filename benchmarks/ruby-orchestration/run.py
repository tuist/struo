#!/usr/bin/env python3
"""Paired local comparison of two Struo executables with the same Ruby tools."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import tempfile
import time


BASE = "1ebb59e1a8509fe82a8d579e8994cb0722eec5d3"
EXAMPLES = 10_000
ROOT = Path(__file__).resolve().parents[2]


def command(argv, **kwargs):
    return subprocess.check_output(argv, text=True, **kwargs).strip()


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")


def checked(argv, cwd, env, evidence):
    started = time.perf_counter_ns()
    with (evidence / "stdout").open("wb") as stdout, (evidence / "stderr").open("wb") as stderr:
        subprocess.run(
            ["/usr/bin/time", "-f", "%M", "-o", str(evidence / "rss-kib"),
             "timeout", "--kill-after=5s", "90s", *argv],
            cwd=cwd, env=env, check=True, stdout=stdout, stderr=stderr,
        )
        seconds = (time.perf_counter_ns() - started) / 1e9
    return seconds, int((evidence / "rss-kib").read_text())


def run_pair(work, raw, binaries, ruby, runner, rounds, base, compact, include_plans, lean_inventory):
    workspaces = {}
    for variant, binary in (*binaries.items(), ("native", None)):
        xdg = {key: str(work / variant / key) for key in ("XDG_STATE_HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME")}
        env = {**os.environ, **xdg, "STRUO_CHANGE_TRACKER": "off", "STRUO_CACHE_PROVIDER": "local"}
        for kind in ("rspec", "minitest"):
            cwd = work / variant / kind
            cwd.mkdir(parents=True)
            prefix = f"crates/struo-frontend/prelude/examples/{kind}-test-minimal"
            paths = command(["git", "ls-tree", "-r", "--name-only", base, prefix], cwd=ROOT)
            for path in paths.splitlines():
                dest = cwd / path.removeprefix(prefix + "/")
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(subprocess.check_output(["git", "show", f"{base}:{path}"], cwd=ROOT))
            if (cwd / "struo.toml").exists():
                command([binaries["after"], "-C", str(cwd), "edit", "migrate"], cwd=cwd)
            if binary:
                evidence = raw / f"seed-{variant}-{kind}"
                evidence.mkdir()
                checked([binary, "test", "tests", "--format", "json"], cwd, env, evidence)
                out = cwd / ".struo/out/tests/test"
                report = json.loads((out / "test_results.json").read_bytes())
                assert report["summary"]["total"] == report["summary"]["passed"] == 2, report
                shutil.copyfile(out / "test_results.json", evidence / "test_results.json")
                if compact and (variant == "after" or lean_inventory) and kind == "rspec":
                    manifest = cwd / "struo.star"
                    original = manifest.read_text()
                    (cwd / "product.rb").write_text("def sample; 42; end\n")
                    manifest.write_text(original.replace(
                        'name = "tests",', 'name = "tests", compact_inventory = True, coverage_per_test = True, coverage_sources = ["product.rb"],'
                        + (' args = ["--", "--seed", "42"],' if lean_inventory else "")))
                    coverage = raw / f"seed-{variant}-rspec-coverage"
                    coverage.mkdir()
                    checked([binary, "test", "tests", "--format", "json"], cwd, env, coverage)
                    inventory = out / "inventory.json"
                    assert len(json.loads(inventory.read_bytes())["units"]) == 2
                    shutil.copyfile(inventory, coverage / "inventory.json")
                    shutil.copyfile(out / "struo_rspec_inventory_formatter.rb", cwd / "inventory_formatter.rb")
                    if lean_inventory and variant == "after":
                        shutil.copyfile(out / "struo_rspec_inventory_adapter.rb", cwd / "inventory_adapter.rb")
                    manifest.write_text(original)
                    if include_plans:
                        restored = raw / f"seed-{variant}-rspec-plan"
                        restored.mkdir()
                        checked([binary, "test", "tests", "--format", "json"], cwd, env, restored)
            workspaces[variant, kind] = cwd, env
            if kind == "rspec":
                (cwd / "large.rb").write_text(
                    f"RSpec.describe 'generated' do\n  {EXAMPLES}.times do |index|\n"
                    "    it(\"example #{index}\") { raise 'dry-run executed a body' }\n  end\nend\n"
                )
    measurements = []
    scenarios = ("rspec-plan", "minitest-plan", "rspec-inventory") if include_plans else ("rspec-inventory",)
    for n in range(rounds):
        for scenario in scenarios:
            pair = []
            observed = []
            order = ["before", "after"] if n % 2 == 0 else ["after", "before"]
            if scenario == "rspec-inventory":
                order.insert(n % 3, "native")
            for variant in order:
                kind = scenario.split("-")[0]
                cwd, env = workspaces[variant, kind]
                evidence = raw / f"{n + 1:02}-{scenario}-{variant}"
                evidence.mkdir()
                if scenario.endswith("-plan"):
                    argv = [binaries[variant], "query", "test-plan", "--target", "tests", "--format", "json"]
                elif variant == "native":
                    argv = [runner, "large.rb", "--format", "RSpec::Core::Formatters::JsonFormatter",
                            "--out", "native.json", "--dry-run"]
                elif lean_inventory and variant == "after":
                    argv = [ruby, cwd / "inventory_adapter.rb", "tests", "inventory.json", "native.json", runner,
                            cwd / "inventory_formatter.rb", "large.rb"]
                else:
                    adapter = cwd / ".struo/out/tests/test/struo_rspec_adapter.rb"
                    argv = [ruby, adapter, "--struo-runner", runner, "--struo-target", "tests",
                            "--struo-source", "large.rb", "--struo-results", "inventory.json",
                            "--struo-native-results", "native.json", "--struo-inventory"]
                    if compact and (variant == "after" or lean_inventory):
                        argv.extend(["--struo-inventory-formatter", cwd / "inventory_formatter.rb"])
                seconds, rss = checked(argv, cwd, env, evidence)
                record = {"variant": variant, "seconds": seconds, "peak_rss_kib": rss}
                if scenario.endswith("-plan"):
                    value = json.loads((evidence / "stdout").read_bytes())
                    assert value["plan"]["batches"][0]["target"] == "tests", value
                    bindings = value["bindings"]
                    assert len(bindings) == 1 and len(bindings[0]["fingerprint"]) == 64, bindings
                    observed.append((value["plan"], bindings[0]["target"], bindings[0]["manifest"]))
                elif variant == "native":
                    examples = json.loads((cwd / "native.json").read_bytes())["examples"]
                    observed.append(sorted("tests::" + example["id"] for example in examples))
                else:
                    inventory = cwd / "inventory.json"
                    units = json.loads(inventory.read_bytes())["units"]
                    assert units == sorted(f"tests::./large.rb[1:{i}]" for i in range(1, EXAMPLES + 1))
                    observed.append(units)
                    record["inventory_sha256"] = sha256(inventory)
                    if n == 0:
                        shutil.copyfile(inventory, evidence / "inventory.json")
                pair.append(record)
            assert all(value == observed[0] for value in observed[1:]), (n, scenario)
            measurements.append({"round": n + 1, "scenario": scenario, "pair": pair})
    return measurements


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("results", type=Path)
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--base", default=BASE)
    parser.add_argument("--compact", action="store_true", help="Use the compact formatter in the after inventory arm")
    parser.add_argument("--lean-inventory", action="store_true", help="Compare the old and lean adapters with both using the compact formatter")
    parser.add_argument("--include-plans", action="store_true", help="Also measure both plan exports in compact mode")
    args = parser.parse_args()
    if args.lean_inventory:
        args.compact = True
    binaries = {name: str(getattr(args, name).resolve(strict=True)) for name in ("before", "after")}
    ruby, runner = map(shutil.which, ("ruby", "rspec"))
    assert ruby and runner and args.rounds > 0
    raw = args.results.resolve() / "raw"
    raw.mkdir(parents=True, exist_ok=False)
    include_plans = args.include_plans or not args.compact
    write_json(raw.parent / "meta.json", {
        "baseline": args.base, "compact": args.compact, "include_plans": include_plans,
        "lean_inventory": args.lean_inventory,
        "version": command([ruby, "--version"]),
        "rspec": command([runner, "--version"]),
        "minitest": command([ruby, "-rminitest", "-e", "print Minitest::VERSION"]),
        "ruby_sha256": sha256(Path(ruby)), "rspec_launcher_sha256": sha256(Path(runner)),
        "binary_sha256": {key: sha256(Path(value)) for key, value in binaries.items()},
        "host": platform.platform(), "cpus": len(os.sched_getaffinity(0)),
        "utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "rounds": args.rounds, "inventory_examples": EXAMPLES,
    })
    with tempfile.TemporaryDirectory(prefix="struo-ruby-benchmark-") as temp:
        samples = run_pair(Path(temp), raw, binaries, ruby, runner, args.rounds, args.base, args.compact,
                           include_plans, args.lean_inventory)
    write_json(raw.parent / "samples.json", samples)
    summary = {}
    for scenario in sorted({sample["scenario"] for sample in samples}):
        summary[scenario] = {}
        for variant in (*binaries, "native"):
            runs = [run for sample in samples if sample["scenario"] == scenario
                    for run in sample["pair"] if run["variant"] == variant]
            if not runs:
                continue
            seconds = sorted(run["seconds"] for run in runs)
            summary[scenario][variant] = {
                "median_s": statistics.median(seconds),
                "p95_s": seconds[math.ceil(0.95 * len(seconds)) - 1],
                "median_peak_rss_kib": statistics.median(run["peak_rss_kib"] for run in runs),
            }
    write_json(raw.parent / "summary.json", summary)
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
