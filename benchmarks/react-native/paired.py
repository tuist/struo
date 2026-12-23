#!/usr/bin/env python3
"""Compare pinned Struo and native binaries on a locked React Native bundle workload."""

import argparse
import hashlib
import io
import itertools
import json
import math
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import tarfile
import tempfile
import time


FIXTURE = "1ebb59e1a8509fe82a8d579e8994cb0722eec5d3:crates/struo-frontend/prelude/examples/react-native-application-minimal"
TARGET = "AndroidBundle"


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def save(path, data):
    path.write_text(json.dumps(data, indent=2) + "\n")


def require(condition, context):
    if not condition:
        raise ValueError(context)


def environment(home):
    return {"PATH": os.environ["PATH"], "HOME": str(home), "TMPDIR": str(home),
            "XDG_STATE_HOME": str(home / "state"), "XDG_CACHE_HOME": str(home / "cache"),
            "XDG_CONFIG_HOME": str(home / "config"), "XDG_DATA_HOME": str(home / "data"),
            "LC_ALL": "C.UTF-8", "CI": "1"}


def verify(bundle, assets, project, source, marker):
    source_map = bundle.with_suffix(".jsbundle.map")
    bytecode = bundle.read_bytes()
    require(bytecode[:8] == bytes.fromhex("c61fbc03c103191f"), bundle)
    require(marker.encode() in bytecode, (bundle, marker))
    require(bytecode.count(b"RNPaired") == int(marker.startswith("RNPaired")), bundle)
    mapping = json.loads(source_map.read_text())
    require(mapping["version"] == 3 and len(mapping["mappings"]) > 1000, source_map)
    app_indices = [i for i, name in enumerate(mapping["sources"]) if Path(name).name == "App.tsx"]
    require(len(app_indices) == 1, app_indices)
    require(mapping["sourcesContent"][app_indices[0]] == source, source_map)
    mapping["sources"] = [name.removeprefix(str(project) + "/") for name in mapping["sources"]]
    normalized = hashlib.sha256(json.dumps(mapping, sort_keys=True).encode()).hexdigest()
    asset_hashes = {str(path.relative_to(assets)): sha256(path) for path in sorted(assets.rglob("*")) if path.is_file()}
    require(sum(path.endswith(".png") for path in asset_hashes) == 2, (assets, asset_hashes))
    return {"bundle_sha256": sha256(bundle), "map_sha256": sha256(source_map),
            "normalized_map_sha256": normalized, "assets": asset_hashes}


def verify_step(raw, step, row, bundle, assets, project, source, marker):
    if step in {"seed", "01-edit"}:
        sample = raw / f"{step}.outputs"
        sample.mkdir()
        for path in [bundle, bundle.with_suffix(".jsbundle.map")]:
            if path.is_file():
                shutil.copyfile(path, sample / path.name)
        if assets.is_dir():
            shutil.copytree(assets, sample / "assets")
    try:
        row.update(verify(bundle, assets, project, source, marker))
    except (OSError, ValueError, KeyError) as error:
        row["verification_error"] = str(error)
        raise
    finally:
        save(raw / f"{step}.json", row)
    return row


def build(binary, root, home, raw, step, source, marker):
    state = home / "state"
    log_dir = state / "struo/logs"
    prior_logs = set(log_dir.glob("*.log"))
    env = dict(environment(home), STRUO_CACHE_PROVIDER="local",
               STRUO_CHANGE_TRACKER="0", STRUO_LOG_RETAINED_SESSIONS="512")
    command = [str(binary), "-C", str(root), "--memory-limit", "4GiB", "build", TARGET]
    with (raw / f"{step}.stdout").open("wb") as stdout, (raw / f"{step}.stderr").open("wb") as stderr:
        start = time.perf_counter_ns()
        result = subprocess.run(command, env=env, stdout=stdout, stderr=stderr)
        seconds = (time.perf_counter_ns() - start) / 1e9
    (raw / f"{step}.App.tsx").write_text(source)
    logs = set(log_dir.glob("*.log")) - prior_logs
    row = {"seconds": seconds, "exit_code": result.returncode}
    save(raw / f"{step}.json", row)
    require(len(logs) == 1, logs)
    session_log = logs.pop()
    log = session_log.read_bytes()
    (raw / f"{step}.jsonl").write_bytes(log)
    row["session"] = session_log.stem
    save(raw / f"{step}.json", row)
    result.check_returncode()
    target = root / ".struo/out" / TARGET
    return verify_step(raw, step, row, target / "bundle/main.jsbundle", target / "assets",
                       target / "project", source, marker)


def native_build(root, home, raw, step, source, marker):
    output = home / "bundle"
    if output.exists():
        shutil.rmtree(output)
    assets = output / "assets"
    assets.mkdir(parents=True, exist_ok=True)
    packager = str(output / "main.jsbundle.packager")
    packager_map = packager + ".map"
    bytecode = output / "main.jsbundle"
    base = root / "node_modules"
    # Match Struo's minified workload, with the native CLI's warm transform cache.
    commands = [
        ["node", str(base / "@react-native-community/cli/build/bin.js"), "bundle", "--platform", "android",
         "--dev", "false", "--minify", "true", "--entry-file", "index.js", "--max-workers", "4",
         "--config", "metro.config.js", "--bundle-output", packager, "--sourcemap-output", packager_map,
         "--assets-dest", str(assets)],
        [str(base / "hermes-compiler/hermesc/linux64-bin/hermesc"), "-w", "-emit-binary",
         "-max-diagnostic-width=80", "-out", str(bytecode), packager, "-O", "-output-source-map"],
        ["node", str(base / "react-native/scripts/compose-source-maps.js"), packager_map,
         str(bytecode) + ".map", "-o", str(bytecode) + ".map"],
    ]
    (raw / f"{step}.App.tsx").write_text(source)
    save(raw / "commands.json", commands)
    spans = []
    with (raw / f"{step}.stdout").open("wb") as stdout, (raw / f"{step}.stderr").open("wb") as stderr:
        start = time.perf_counter_ns()
        for command in commands:
            phase_start = time.perf_counter_ns()
            result = subprocess.run(command, cwd=root, env=environment(home),
                                    stdout=stdout, stderr=stderr)
            spans.append((time.perf_counter_ns() - phase_start) / 1e9)
            row = {"seconds": (time.perf_counter_ns() - start) / 1e9, "exit_code": result.returncode,
                   "phase_seconds": spans}
            if result.returncode:
                save(raw / f"{step}.json", row)
                result.check_returncode()
    save(raw / f"{step}.json", row)
    return verify_step(raw, step, row, bytecode, assets, root, source, marker)


def summarize(pairs):
    def stats(values):
        ordered = sorted(values)
        return {"median_seconds": statistics.median(ordered),
                "exploratory_p95_seconds": ordered[math.ceil(len(ordered) * .95) - 1] if len(ordered) >= 20 else None,
                "max_seconds": ordered[-1]}

    return {
        scenario: {
            mode: {**stats([pair[mode][scenario]["seconds"] for pair in pairs]), "samples": len(pairs)}
            for mode in ["before", "after", "native"] if mode in pairs[0]
        }
        for scenario in ["edit", "noop"]
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--after", type=Path, help="candidate Struo binary")
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--work-dir", type=Path, default=Path(".amp/in"))
    parser.add_argument("--include-native", action="store_true", help="add the pinned Linux x86_64 native bundle pipeline")
    parser.add_argument("--after-managed-metro", action="store_true", help="enable the experimental cache in the candidate only")
    args = parser.parse_args()
    if platform.system() != "Linux":
        parser.error("the benchmark collects Linux Struo session logs")
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    binaries = {"before": args.before.resolve(strict=True)}
    if args.after:
        binaries["after"] = args.after.resolve(strict=True)
    if not args.after and not args.include_native:
        parser.error("provide --after, --include-native, or both")
    if args.after_managed_metro and not args.after:
        parser.error("--after-managed-metro requires --after")
    if args.include_native:
        if platform.system() != "Linux" or platform.machine() != "x86_64":
            parser.error("the pinned native control requires Linux x86_64")
        binaries["native"] = None
    fixture = subprocess.check_output(["git", "archive", FIXTURE])
    args.work_dir.mkdir(parents=True, exist_ok=True)
    args.output.mkdir(parents=True)
    save(args.output / "metadata.json", {
        "fixture": FIXTURE, "rounds": args.rounds, "platform": platform.platform(),
        "cpu_count": os.cpu_count(), "node": subprocess.check_output(["node", "--version"], text=True).strip(),
        "npm": subprocess.check_output(["npm", "--version"], text=True).strip(),
        "binaries": {mode: {"path": str(binary), "sha256": sha256(binary)} for mode, binary in binaries.items() if binary},
        "include_native": args.include_native,
        "after_managed_metro": args.after_managed_metro,
    })
    with tempfile.TemporaryDirectory(prefix="react-native-paired-", dir=args.work_dir.resolve()) as scratch:
        roots, homes, raws = {}, {}, {}
        for mode, binary in binaries.items():
            roots[mode], homes[mode], raws[mode] = Path(scratch) / mode, Path(scratch) / (mode + "-home"), args.output / mode
            homes[mode].mkdir()
            raws[mode].mkdir()
            with tarfile.open(fileobj=io.BytesIO(fixture)) as archive:
                archive.extractall(roots[mode], filter="data")
            if mode == "after" and args.after_managed_metro:
                subprocess.run([str(binary), "-C", str(roots[mode]), "edit", "migrate"], check=True)
                manifest = roots[mode] / "struo.star"
                original = manifest.read_text()
                target = 'name = "AndroidBundle",'
                require(original.count(target) == 1, "candidate target moved")
                updated = (original.replace(target, target + " metro_transform_cache = True,")
                           + '\nlocal_execution_state(enabled = True, max_size = "2GiB")\n')
                manifest.write_text(updated)
                (raws[mode] / "struo.star").write_text(updated)
            source = (roots[mode] / "App.tsx").read_text()
            require(source.count('templateFileName="App.tsx"') == 1, "fixture edit site moved")
            if binary is None:
                with (raws[mode] / "install.log").open("wb") as log:
                    subprocess.run(["npm", "ci", "--no-audit", "--no-fund"], cwd=roots[mode],
                                   env=environment(homes[mode]), stdout=log,
                                   stderr=subprocess.STDOUT, check=True)
                native_build(roots[mode], homes[mode], raws[mode], "seed", source, "App.tsx")
            else:
                build(binary, roots[mode], homes[mode], raws[mode], "seed", source, "App.tsx")
        pairs = []
        orders = list(itertools.permutations(binaries))
        for index in range(1, args.rounds + 1):
            marker = f"RNPaired{index:04d}"
            edit = source.replace('templateFileName="App.tsx"', f'templateFileName="{marker}"')
            order = orders[(index - 1) % len(orders)]
            pair = {"round": index, "order": order}
            for mode in order:
                (roots[mode] / "App.tsx").write_text(edit)
                runner = native_build if mode == "native" else lambda *values: build(binaries[mode], *values)
                pair[mode] = {scenario: runner(roots[mode], homes[mode], raws[mode],
                                               f"{index:02d}-{scenario}", edit, marker)
                              for scenario in ["edit", "noop"]}
            for scenario in ["edit", "noop"]:
                for mode in order:
                    for key in ["bundle_sha256", "normalized_map_sha256", "assets"]:
                        actual, expected = pair[mode][scenario][key], pair["before"]["edit"][key]
                        if actual != expected:
                            mismatch = {"round": index, "mode": mode, "scenario": scenario,
                                        "key": key, "actual": actual, "expected": expected}
                            save(args.output / "mismatch.json", mismatch)
                            raise ValueError(mismatch)
            pairs.append(pair)
            save(args.output / "pairs.json", pairs)
            print(f"Pair {index}/{args.rounds} verified", flush=True)
        save(args.output / "summary.json", summarize(pairs))


if __name__ == "__main__":
    main()
