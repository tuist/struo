#!/usr/bin/env python3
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


FIXTURE = Path(__file__).resolve().parent
TARGETS = ("first", "second", "third")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def save(path, data):
    path.write_text(json.dumps(data, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser()
    for name in ("baseline", "candidate", "zig", "results"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--rounds", type=int, choices=range(1, 100), default=20)
    parser.add_argument("--candidate-jobs", type=int, choices=range(1, 100))
    parser.add_argument("--no-tracker", action="store_true")
    args = parser.parse_args()
    zig = args.zig.resolve(strict=True)
    assert subprocess.check_output([zig, "version"], text=True).strip() == "0.16.0"
    executables = {name: getattr(args, name).resolve(strict=True) for name in ("baseline", "candidate")}
    executables["native"] = zig
    results = args.results.resolve()
    results.mkdir(parents=True)
    raw = results / "commands"
    raw.mkdir()
    template = (FIXTURE / "src/main.zig").read_text()
    fixture_paths = ("build.zig", "struo.star", "group.star", "src/main.zig")
    sources = {path: digest(FIXTURE / path) for path in (*fixture_paths, "run.py")}
    cases = list(executables)
    samples = []
    with tempfile.TemporaryDirectory(prefix="struo-zig-bench-") as work:
        root = Path(work)
        commands = {
            mode: [str(executable), "build", "-j3"] if mode == "native" else [
                str(executable), "--format", "json", "--cpu-limit", "3", "--memory-limit", "2GiB", "build", "all"
            ] for mode, executable in executables.items()
        }
        save(results / "meta.json", {
            "platform": platform.platform(), "processor": platform.processor(),
            "cpus": len(os.sched_getaffinity(0)), "rounds": args.rounds,
            "work": work, "sources": sources, "commands": commands,
            "binary_sha256": {name: digest(path) for name, path in executables.items()},
            "zig_version": "0.16.0", "tracker": "off" if args.no_tracker else "on", "cache": "local",
        })
        environments = {}
        for mode in cases:
            workspace = root / mode / "work"
            (workspace / "src").mkdir(parents=True)
            for path in fixture_paths:
                shutil.copyfile(FIXTURE / path, workspace / path)
            if mode == "candidate" and args.candidate_jobs is not None:
                manifest = workspace / "struo.star"
                text = manifest.read_text()
                anchor = '    zig_version = "0.16.0",\n'
                assert text.count(anchor) == len(TARGETS)
                manifest.write_text(text.replace(anchor, f'{anchor}    zigopt = ["-j{args.candidate_jobs}"],\n'))
                shutil.copyfile(manifest, results / "candidate-struo.star")
            home = workspace.parent / "home"
            home.mkdir()
            environments[mode] = dict(
                PATH=f"{zig.parent}:/usr/bin:/bin", HOME=str(home), LANG="C", NO_COLOR="1",
                STRUO_CACHE_PROVIDER="local", STRUO_CHANGE_TRACKER="0" if args.no_tracker else "1",
            )

        def run(mode, phase, round_index, value, position):
            workspace = root / mode / "work"
            source = workspace / "src/main.zig"
            if phase == "edit":
                source.write_text(template.replace("return 40;", f"return {value};"))
            start = time.perf_counter_ns()
            build = subprocess.run(commands[mode], cwd=workspace, env=environments[mode], capture_output=True)
            elapsed = time.perf_counter_ns() - start
            stem = raw / f"{phase}-{round_index:02}-{mode}"
            stem.with_suffix(".stdout").write_bytes(build.stdout)
            stem.with_suffix(".stderr").write_bytes(build.stderr)
            build.check_returncode()
            outputs = {}
            for target in TARGETS:
                path = workspace / (f"zig-out/bin/{target}" if mode == "native" else f".struo/out/{target}/{target}")
                code = subprocess.run([path], check=False).returncode
                assert code == value, (mode, phase, round_index, target, code, value)
                outputs[target] = {"exit": code, "sha256": digest(path)}
            sample = dict(mode=mode, phase=phase, round=round_index, position=position,
                          expected=value, wall_ns=elapsed, source_sha256=digest(source), outputs=outputs)
            if phase == "seed" and mode != "native":
                caches = (*workspace.glob(".struo/out/*/zig-cache/global"), workspace / ".struo/tmp/zig-global-cache")
                sample["zig_global_cache_bytes"] = sum(
                    entry.stat().st_size for cache in caches for entry in cache.rglob("*") if entry.is_file()
                )
            samples.append(sample)
            with (results / "samples.jsonl").open("a") as stream:
                stream.write(json.dumps(sample, sort_keys=True) + "\n")

        for position, mode in enumerate(cases):
            run(mode, "seed", 0, 40, position)
        for index in range(args.rounds):
            order = cases[index % len(cases):] + cases[:index % len(cases)]
            if (index // len(cases)) % 2:
                order.reverse()
            for phase, value in (("no-op", 40 + index), ("edit", 41 + index)):
                for position, mode in enumerate(order):
                    run(mode, phase, index + 1, value, position)

        for mode in ("baseline", "candidate"):
            logs = root / mode / "home/.local/state/struo/logs"
            if logs.is_dir():
                shutil.make_archive(str(results / f"{mode}-sessions"), "gztar", logs)

    summary = {}
    for phase in ("no-op", "edit"):
        summary[phase] = {}
        for mode in cases:
            times = sorted(row["wall_ns"] / 1e9 for row in samples if row["mode"] == mode and row["phase"] == phase)
            summary[phase][mode] = dict(median_s=statistics.median(times), p95_s=times[math.ceil(.95 * len(times)) - 1])
    save(results / "summary.json", summary)
    shutil.make_archive(str(raw), "gztar", results, raw.name)
    shutil.rmtree(raw)
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
