import argparse
import datetime
import hashlib
import importlib.metadata
import io
import json
import math
import os
from pathlib import Path
import platform
import pstats
import re
import statistics
import subprocess
import sys
import tempfile
import time


VERSIONS = {"pytest": "8.3.5", "iniconfig": "2.1.0", "packaging": "25.0", "pluggy": "1.5.0"}
SIZES = {"small": 3, "wide": 500}
RESULTS = Path(".struo/out/tests/test/test_results.json")
ARTIFACTS = (RESULTS, RESULTS.with_name("pytest-results.json"), RESULTS.with_name("pytest.log"))
MANIFEST = Path(".struo/test-manifests/tests/manifest.json")


def dump(path, data):
    path.write_text(json.dumps(data, indent=2) + "\n")


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def source(index, edit):
    return f"def test_{index}_edit_{edit}():\n    assert {index} + {edit} == {index + edit}\n"


def make_fixture(root, count, config=False):
    root.mkdir()
    config_line = '    config = ["pytest.ini"],\n' if config else ""
    (root / "struo.star").write_text(f'''pytest_test(
    name = "tests",
    srcs = ["tests/group*/test_suite_*.py"],
    python = {json.dumps(sys.executable)},
    args = ["-q"],
{config_line}    env = {{"PYTEST_DISABLE_PLUGIN_AUTOLOAD": "1", "PYTHONHASHSEED": "0"}},
)
''')
    files = []
    for i in range(count):
        path = Path(f"tests/group{i:03d}/test_suite_{i:03d}.py")
        files.append(path)
        (root / path).parent.mkdir(parents=True)
        (root / path).write_text(source(i, 0))
        ignored = root / f"tests/group{i:03d}_other"
        ignored.mkdir()
        (ignored / "conftest.py").write_text('raise RuntimeError("undeclared directory entered")\n')
    return files


def run(binary, root, home, files, edit, case, record, require_bound_manifest=False):
    state = home / "state"
    logs = state / "struo/logs"
    env = {"PATH": os.defpath, "HOME": str(home), "LANG": "C.UTF-8", "TZ": "UTC",
           "PYTHONHASHSEED": "0", "STRUO_CHANGE_TRACKER": "0", "STRUO_CACHE_PROVIDER": "local",
           **{f"XDG_{key.upper()}_HOME": str(home / key) for key in ("cache", "config", "data", "state")}}
    assert not list(logs.glob("*.log")), logs
    if case in ("seed", "edit"):
        (root / files[0]).write_text(source(0, edit))
    if case == "restore":
        for path in ARTIFACTS:
            (root / path).unlink()
    if require_bound_manifest:
        (root / MANIFEST).unlink(missing_ok=True)
    started = time.perf_counter_ns()
    result = subprocess.run([binary, "-C", root, "--memory-limit", "512MiB", "--format", "json", "test", "tests"],
                            env=env, capture_output=True)
    ns = time.perf_counter_ns() - started
    record.mkdir(parents=True)
    (record / "stdout.json").write_bytes(result.stdout)
    (record / "stderr.txt").write_bytes(result.stderr)
    [log] = logs.glob("*.log")
    session = log.read_bytes()
    (record / "session.jsonl").write_bytes(session)
    log.unlink()
    assert result.returncode == 0, record
    outcome = json.loads(result.stdout)
    for path in ARTIFACTS:
        (record / path.name).write_bytes((root / path).read_bytes())
    report = (record / RESULTS.name).read_bytes()
    results = json.loads(report)
    expected = {f"{path.as_posix()}::test_{i}_edit_{edit if i == 0 else 0}" for i, path in enumerate(files)}
    actual = {item["runner_metadata"]["nodeid"] for item in results["cases"] if item["status"] == "passed"}
    assert actual == expected and results["summary"]["total"] == len(expected), record
    if require_bound_manifest:
        raw_manifest = (root / MANIFEST).read_bytes()
        (record / "manifest.json").write_bytes(raw_manifest)
        manifest = json.loads(raw_manifest)
        assert manifest.get("discovery_fingerprint") and manifest["runner"] == "pytest", record
        assert manifest["sharding"] == {"supported": True, "granularity": "file"}, record
        assert {unit["id"] for unit in manifest["units"]} == {f"tests::{node}" for node in expected}, record
    warm = case in ("hit", "restore")
    assert outcome["cache"] == ("hit" if warm else "miss"), record
    events = map(json.loads, session.splitlines())
    commands = [int(event["fields"]["duration_ms"]) for event in events
                if event["fields"].get("message") == "local command finished"
                and event.get("span", {}).get("identifier") == "tests:pytest"]
    assert len(commands) == (0 if warm else 1), record
    return {"ns": ns, "runner_ms": commands[0] if commands else None, "cache": outcome["cache"],
            "artifact_sha256": {path.name: sha256(record / path.name) for path in ARTIFACTS}}


def profile(root, home, files, edit, mode, output):
    adapter = root / ".struo/out/tests/test/struo_pytest_adapter.py"
    profile_file = output / f"{mode}.prof"
    runner = """
import cProfile
import runpy
import sys
path = sys.argv[1]
sys.argv = sys.argv[2:]
profile = cProfile.Profile()
try:
    profile.runcall(runpy.run_path, sys.argv[0], run_name="__main__")
finally:
    profile.dump_stats(path)
"""
    command = [sys.executable, "-c", runner, profile_file, str(adapter), "--struo-inventory",
               "--struo-results", "profile/inventory.json", "--struo-native-results", "profile/native.json",
               "--struo-target", "tests"]
    paths = adapter.with_name("pytest-paths.json")
    if paths.is_file():
        command.extend(["--struo-paths", paths])
    else:
        for path in files:
            command.extend(["--struo-source", path])
    result = subprocess.run(command + ["--", "-q"], cwd=root, capture_output=True, env=native_env(home))
    (output / f"{mode}.collection.txt").write_bytes(result.stdout + result.stderr)
    assert result.returncode == 0
    inventory = (root / "profile/inventory.json").read_bytes()
    assert json.loads(inventory)["units"] == sorted(f"tests::{file}::test_{i}_edit_{edit if i == 0 else 0}"
                                                   for i, file in enumerate(files))
    (output / f"{mode}.inventory.json").write_bytes(inventory)
    summary = io.StringIO()
    pstats.Stats(str(profile_file), stream=summary).strip_dirs().sort_stats("cumulative").print_stats(
        r"pytest_ignore_collect|struo_pytest_adapter.py|argparse.py|builtins.any")
    (output / f"{mode}.profile.txt").write_text(summary.getvalue())
    return inventory


def native_env(home):
    return {"PATH": os.defpath, "HOME": str(home), "LANG": "C.UTF-8", "TZ": "UTC", "PYTHONHASHSEED": "0",
            "PYTHONDONTWRITEBYTECODE": "1", "PYTEST_DISABLE_PLUGIN_AUTOLOAD": "1"}


def run_native(root, home, files, edit, case, record):
    if case in ("seed", "edit"):
        (root / files[0]).write_text(source(0, edit))
    command = [sys.executable, "-m", "pytest", "-q", "--", *files]
    started = time.perf_counter_ns()
    result = subprocess.run(command, env=native_env(home), cwd=root, capture_output=True)
    ns = time.perf_counter_ns() - started
    record.mkdir(parents=True)
    (record / "stdout.txt").write_bytes(result.stdout)
    (record / "stderr.txt").write_bytes(result.stderr)
    assert result.returncode == 0 and re.search(rb"^" + str(len(files)).encode() + rb" passed in ",
                                                result.stdout, re.MULTILINE), record
    return {"ns": ns}


def summarize(samples):
    ordered = sorted(samples)
    return {"median_ms": statistics.median(ordered), "p95_ms": ordered[math.ceil(0.95 * len(ordered)) - 1]}


def check_invalidation(root, home, binaries, output, upgrade_cache):
    files = make_fixture(root, SIZES["small"], config=True)
    home.mkdir()
    config = root / "pytest.ini"
    config.write_text("[pytest]\n")
    seed = run(binaries["before"], root, home, files, 0, "seed", output / "before-seed")
    upgrade_case = "hit" if upgrade_cache == "hit" else "upgrade"
    upgrade = run(binaries["after"], root, home, files, 0, upgrade_case, output / "after-upgrade")
    if upgrade_cache == "hit":
        assert upgrade["artifact_sha256"] == seed["artifact_sha256"]
    repeat = run(binaries["after"], root, home, files, 0, "hit", output / "after-unchanged")
    assert repeat["artifact_sha256"] == upgrade["artifact_sha256"]
    config.write_text("[pytest]\naddopts = --strict-markers\n")
    changed = run(binaries["after"], root, home, files, 0, "config", output / "after-config-edit")
    dump(output / "validation.json", {"baseline": seed, "upgrade": upgrade, "repeat": repeat, "config_edit": changed})


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--base-revision", required=True)
    parser.add_argument("--candidate-revision", required=True)
    parser.add_argument("--build-profile", default="bootstrap (strip=debuginfo)")
    parser.add_argument("--pairs", type=int, default=20)
    parser.add_argument("--wide-files", type=int, default=SIZES["wide"])
    parser.add_argument("--upgrade-cache", choices=("hit", "miss"), default="miss")
    parser.add_argument("--require-bound-manifest", action="store_true")
    args = parser.parse_args()
    if args.pairs <= 0 or args.wide_files <= 0 or sys.flags.optimize:
        parser.error("this benchmark requires positive pairs and file counts, and Python assertions enabled")
    assert {name: importlib.metadata.version(name) for name in VERSIONS} == VERSIONS
    sizes = dict(SIZES, wide=args.wide_files)
    binaries = {mode: getattr(args, mode).resolve() for mode in ("before", "after")}
    output = args.output.resolve()
    output.mkdir(parents=True)
    dump(output / "meta.json", {"utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
                               "python": sys.version, "packages": VERSIONS, "platform": platform.platform(),
                               "cpu_affinity": sorted(os.sched_getaffinity(0)), "pairs": args.pairs, "sizes": sizes,
                               "upgrade_cache": args.upgrade_cache,
                               "require_bound_manifest": args.require_bound_manifest,
                               "cgroups": Path("/proc/self/cgroup").read_text().splitlines(),
                               "cpu_quota": {str(path): path.read_text().strip() for path in
                                             map(Path, ("/sys/fs/cgroup/cpu.max", "/sys/fs/cgroup/cpu/cpu.cfs_quota_us",
                                                        "/sys/fs/cgroup/cpu/cpu.cfs_period_us")) if path.is_file()},
                               "harness_sha256": sha256(Path(__file__)), "build_profile": args.build_profile,
                               "revisions": {"before": args.base_revision, "after": args.candidate_revision},
                               "binaries": {mode: sha256(path) for mode, path in binaries.items()}})
    rows = []
    summary = {}
    orders = [("before", "after", "native"), ("native", "after", "before"),
              ("after", "native", "before"), ("before", "native", "after"),
              ("native", "before", "after"), ("after", "before", "native")]
    with tempfile.TemporaryDirectory(prefix="struo-pytest-pairs-") as work:
        for size, count in sizes.items():
            roots = {mode: Path(work) / f"{size}-{mode}" for mode in orders[0]}
            homes = {mode: Path(work) / f"home-{size}-{mode}" for mode in roots}
            for mode in roots:
                files = make_fixture(roots[mode], count)
                homes[mode].mkdir()
            def measure(mode, edit, case, record):
                inputs = (roots[mode], homes[mode], files, edit, case, record)
                return run_native(*inputs) if mode == "native" else run(
                    binaries[mode], *inputs, require_bound_manifest=args.require_bound_manifest)

            for mode in roots:
                measure(mode, 0, "seed", output / "raw" / size / "seed" / mode)
            for edit in range(1, args.pairs + 1):
                order = orders[(edit - 1) % len(orders)]
                misses = {}
                for case in ("edit", "hit", "restore"):
                    for mode in order:
                        record = output / "raw" / size / f"{edit:02}" / case / mode
                        sample = measure(mode, edit, case, record)
                        if mode != "native":
                            if case == "edit":
                                misses[mode] = sample["artifact_sha256"]
                            else:
                                assert sample["artifact_sha256"] == misses[mode], record
                        rows.append(dict(size=size, edit=edit, case=case, mode=mode, **sample))
                        with (output / "samples.jsonl").open("a") as stream:
                            stream.write(json.dumps(rows[-1]) + "\n")
            if size == "wide":
                before = profile(roots["before"], homes["before"], files, args.pairs, "before", output)
                after = profile(roots["after"], homes["after"], files, args.pairs, "after", output)
                assert before == after
            for case in ("edit", "hit", "restore"):
                cell = {mode: [row for row in rows if (row["size"], row["case"], row["mode"]) == (size, case, mode)]
                        for mode in roots}
                pair_ratios = [a["ns"] / b["ns"] for b, a in zip(cell["before"], cell["after"], strict=True)]
                summary[f"{size}/{case}"] = {
                    **{mode: summarize([row["ns"] / 1e6 for row in cell[mode]]) for mode in roots},
                    "paired_after_over_before_median": statistics.median(pair_ratios),
                    "after_slower_pairs": sum(ratio > 1 for ratio in pair_ratios),
                }
                if case == "edit":
                    summary[f"{size}/{case}"]["runner_ms_median"] = {
                        mode: statistics.median(row["runner_ms"] for row in cell[mode]) for mode in binaries}
        check_invalidation(Path(work) / "upgrade", Path(work) / "home-upgrade", binaries,
                           output / "invalidation", args.upgrade_cache)
    dump(output / "summary.json", summary)


if __name__ == "__main__":
    main()
