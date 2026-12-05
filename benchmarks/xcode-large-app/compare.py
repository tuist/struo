#!/usr/bin/env python3
import argparse
from dataclasses import asdict
from datetime import datetime, timezone
import hashlib
import json
import mmap
import os
from pathlib import Path
import platform
import plistlib
import re
import shutil
import statistics
import subprocess
import tempfile
import time

from generate import (APP, ATTACHED_LIBRARY, CORE_EDIT, EXTENSIONS, LEAF_EDIT, TESTS, TIERS, add_shape_arguments,
                      core_source, generate, leaf_source, marker, modules, objc_classes, prebuilt_names,
                      shape_arguments, write)


TOOLS = ("xcodebuild", "struo")
SCENARIOS = ("cold", "no-op", "leaf-edit", "core-edit")
XCODEBUILD = "/usr/bin/xcodebuild"


def dump(path, value):
    write(path, json.dumps(value, indent=2) + "\n")


def append(path, value):
    with path.open("a", encoding="utf-8") as file:
        print(json.dumps(value), file=file)


def capture(*command, env=None):
    return subprocess.check_output(command, env=env, text=True).strip()


def sha256(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def service_pids():
    result = subprocess.run(["/usr/bin/pgrep", "-x", "SWBBuildService|XCBBuildService"],
                            capture_output=True, text=True)
    if result.returncode == 1:
        return []
    result.check_returncode()
    return sorted(map(int, result.stdout.split()))


def require(condition, message):
    if not condition:
        raise ValueError(message)


def require_marker(executable, kind, revision):
    with executable.open("rb") as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as data:
        observed = set(re.findall(rb"BENCHMARK_" + kind.encode() + rb"_[0-9]{4}", data))
    expected = {marker(kind, revision).encode()}
    require(observed == expected, f"{executable}: expected {expected}, found {observed}")


def check_simulator_binary(binary):
    require(capture("/usr/bin/lipo", "-archs", binary) == platform.machine(), f"Wrong architecture: {binary}")
    info = capture("/usr/bin/xcrun", "vtool", "-show-build", binary)
    require(re.search(r"\bplatform\s+IOSSIMULATOR\b", info), f"Wrong SDK: {binary}")


def check_linked_libraries(app, shapes):
    executable = app / APP
    loads = capture("/usr/bin/otool", "-L", executable).splitlines()[1:]
    linked = {line.strip().split(" (compatibility version ", 1)[0] for line in loads}
    if shapes.attached_library:
        library = f"/usr/lib/lib{ATTACHED_LIBRARY}.dylib"
        require(library in linked, f"Missing linked library: {library}")
    if shapes.prebuilt_frameworks:
        commands = capture("/usr/bin/otool", "-l", executable)
        require(re.search(r"\bcmd LC_RPATH\s+cmdsize \d+\s+path @(?:executable|loader)_path/Frameworks \(", commands),
                "Missing app framework runpath")
    for name in prebuilt_names(shapes.prebuilt_frameworks):
        relative = f"{name}.framework/{name}"
        binary = app / "Frameworks" / relative
        require(binary.is_file() and binary.stat().st_size > 0, f"Missing or empty prebuilt executable: {binary}")
        check_simulator_binary(binary)
        install_name = f"@rpath/{relative}"
        require(install_name in linked, f"Missing linked prebuilt framework: {name}")
        require(capture("/usr/bin/otool", "-D", binary).splitlines()[1:] == [install_name],
                f"Wrong prebuilt install name: {binary}")


def validate(app, labels, cold, leaf_revision, core_revision, shapes):
    require_marker(app / APP, "LEAF", leaf_revision)
    core = app / "Frameworks/Module000.framework/Module000"
    require_marker(core, "CORE", core_revision)
    if not cold:
        return
    embedded = [app / f"Frameworks/{name}.framework/{name}" for name in labels]
    extensions = [app / f"PlugIns/{name}.appex/{name}" for name in EXTENSIONS]
    for binary in [app / APP, *embedded, *extensions]:
        require(binary.is_file() and binary.stat().st_size > 0, f"Missing or empty executable: {binary}")
    for binary in [app / APP, core, *extensions]:
        check_simulator_binary(binary)
    require((app / "Assets.car").stat().st_size > 0, "Empty asset catalog")
    require((app / "Fixture.txt").read_text() == "Generated application resource.\n", "Unexpected app resource")
    for name in labels[::10]:
        text = app / f"Frameworks/{name}.framework/Module.txt"
        require(text.read_text() == f"Fixture resource for {name}.\n", f"Unexpected framework resource: {text}")
    with (app / "Info.plist").open("rb") as file:
        app_id = plistlib.load(file)["CFBundleIdentifier"]
    for name, point in zip(EXTENSIONS, ("com.apple.share-services", "com.apple.usernotifications.service"), strict=True):
        with (app / f"PlugIns/{name}.appex/Info.plist").open("rb") as file:
            extension = plistlib.load(file)
        require(extension["CFBundleIdentifier"] == f"{app_id}.{name}", f"Wrong embedded bundle identifier: {name}")
        require(extension["NSExtension"]["NSExtensionPointIdentifier"] == point, f"Wrong extension point: {name}")
    declarations = capture("/usr/bin/otool", "-ov", app / APP)
    declared = set(re.findall(r"\bname[ \t]+0x[0-9a-f]+(?:[ \t]+\S+)?[ \t]+(\w+)$", declarations, re.MULTILINE))
    for name in ["BenchmarkBadge", *objc_classes(shapes.objc_sources)]:
        require(name in declared, f"Missing Objective-C class: {name}")
    if shapes.prebuilt_frameworks or shapes.attached_library:
        check_linked_libraries(app, shapes)


class Comparison:
    def __init__(self, args, scratch):
        self.args = args
        self.scratch = scratch
        self.roots = {tool: scratch / tool / "work" for tool in TOOLS}
        self.env = {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "HOME": os.environ["HOME"]}
        if "DEVELOPER_DIR" in os.environ:
            self.env["DEVELOPER_DIR"] = os.environ["DEVELOPER_DIR"]
        self.derived = scratch / "xcodebuild/DerivedData"
        self.commands = {
            "xcodebuild": [XCODEBUILD, "-workspace", f"{APP}.xcworkspace", "-scheme", APP, "-configuration", "Debug",
                           "-destination", "generic/platform=iOS Simulator", "-derivedDataPath", str(self.derived),
                           f"SYMROOT={self.derived}/Build/Products", f"OBJROOT={self.derived}/Build/Intermediates.noindex",
                           "build"],
            "struo": [str(args.struo_binary), "build"],
        }
        self.home = scratch / "struo/home"
        self.home.mkdir(parents=True)
        self.next_order = 0
        self.seed_service = set()
        self.description = None
        self.revisions = {"leaf": 0, "core": 0}

    def prepare(self):
        generate(self.roots["xcodebuild"], self.args.tier, self.args.shapes, env=self.env)
        shutil.copytree(self.roots["xcodebuild"], self.roots["struo"])
        env = self.env
        dump(self.args.output / "meta.json", {
            "utc": datetime.now(timezone.utc).isoformat(),
            "generator_sha256": sha256(Path(__file__).with_name("generate.py")),
            "runner_sha256": sha256(Path(__file__)),
            "struo": {"version": capture(*self.commands["struo"][:1], "--version", env=env | {"HOME": str(self.home)}),
                      "source_revision": self.args.struo_revision,
                      "sha256": sha256(self.args.struo_binary), "origin": self.args.struo_origin},
            "xcode": capture(XCODEBUILD, "-version", env=env),
            "swift": capture("/usr/bin/xcrun", "swiftc", "--version", env=env),
            "clang": capture("/usr/bin/xcrun", "clang", "--version", env=env).splitlines()[:3],
            "simulator_sdk": capture("/usr/bin/xcrun", "--sdk", "iphonesimulator", "--show-sdk-version", env=env),
            "macos": capture("/usr/bin/sw_vers"),
            "host": {"cpu": capture("/usr/sbin/sysctl", "-n", "machdep.cpu.brand_string"), "arch": platform.machine(),
                     "logical_cpus": os.cpu_count(), "memory_bytes": int(capture("/usr/sbin/sysctl", "-n", "hw.memsize"))},
            "python": platform.python_version(),
            "tier": self.args.tier, "framework_count": TIERS[self.args.tier], "warm_pairs": self.args.pairs,
            "shapes": asdict(self.args.shapes),
            "cold_pairs": 1, "timeout_s_per_build": self.args.timeout,
            "commands": {tool: self.redact(command) for tool, command in self.commands.items()},
            "edits": {"leaf": str(LEAF_EDIT), "core": str(CORE_EDIT)},
            "external_dependencies": [], "cache_policy": "see README.md",
        })

    def redact(self, values):
        return [value.replace(str(self.scratch), "$STATE").replace(str(self.args.struo_binary), "$STRUO_BINARY")
                for value in values]

    def measure(self, tool, scenario, pair, position, timed=True):
        self.next_order += 1
        label = f"{scenario}--{tool}--{pair}"
        root = self.roots[tool]
        env = self.env | ({"HOME": str(self.home)} if tool == "struo" else {})
        command = self.commands[tool]
        before = []
        if tool == "xcodebuild":
            existing = subprocess.run(["/usr/bin/pgrep", "-x", "xcodebuild"], capture_output=True, text=True)
            if existing.returncode != 1:
                raise RuntimeError(f"Expected no other xcodebuild process: {existing.stdout}{existing.stderr}")
            before = service_pids()
            cached_before = self.cached_build_descriptions()
        raw = self.args.output / "raw" / label
        raw.mkdir(parents=True)
        with (raw / "stdout").open("wb") as out, (raw / "stderr").open("wb") as err:
            date = datetime.now(timezone.utc).isoformat()
            started = time.perf_counter_ns()
            try:
                proc = subprocess.run(command, cwd=root, env=env, stdout=out, stderr=err, stdin=subprocess.DEVNULL,
                                      timeout=self.args.timeout)
                status = proc.returncode
            except subprocess.TimeoutExpired:
                status = None
            elapsed = (time.perf_counter_ns() - started) / 1e9
        after = service_pids() if tool == "xcodebuild" else []
        retained_service = sorted(set(before) & set(after) & self.seed_service)
        sample = {"tool": tool, "scenario": scenario, "pair": pair, "position": position, "order": self.next_order,
                  "utc": date, "seconds": elapsed, "exit_code": status, "timed": timed, "log": f"raw/{label}",
                  "leaf_revision": self.revisions["leaf"], "core_revision": self.revisions["core"]}
        if tool == "xcodebuild":
            sample["service_before_pids"] = before
            sample["service_after_pids"] = after
            sample["observed_primed_service_pids"] = retained_service
            sample["build_description"] = self.build_description(raw / "stdout")
            sample["cached_descriptions_before"] = cached_before
            sample["cached_descriptions_after"] = self.cached_build_descriptions()
        append(self.args.output / "samples.jsonl", sample)
        print(f"{label}: {elapsed:.3f} s (status {status})", flush=True)
        require(status == 0, f"{label} failed; see {raw}")
        if tool == "xcodebuild":
            reported = sample["build_description"]
            if scenario == "cold":
                require(reported and sample["cached_descriptions_after"] == [reported],
                        f"{label}: cold log does not identify a unique on-disk Xcode build description")
                self.description = reported
            else:
                require(reported in (None, self.description)
                        and cached_before == sample["cached_descriptions_after"] == [self.description],
                        f"{label}: Xcode build description differs from cold")
                if scenario == "prime":
                    self.seed_service = set(after)
        products = (root / ".struo/out" if tool == "struo"
                    else self.derived / "Build/Products/Debug-iphonesimulator")
        app = products / (f"{APP}/{APP}.app" if tool == "struo" else f"{APP}.app")
        tests = products / (f"{TESTS}/{TESTS}.xctest" if tool == "struo" else f"{TESTS}.xctest")
        try:
            cold = scenario == "cold"
            if cold:
                check_simulator_binary(tests / TESTS)
            shapes = self.args.shapes
            validate(app, modules(TIERS[self.args.tier]), cold,
                     leaf_revision=self.revisions["leaf"], core_revision=self.revisions["core"], shapes=shapes)
            checks = "markers"
            if cold:
                checks += ", app and test products, architecture, simulator SDK, resources and Objective-C classes"
                if shapes.projects > 1:
                    checks += f", source frameworks from all {shapes.projects} projects"
                if shapes.prebuilt_frameworks:
                    checks += ", embedded and linked prebuilt simulator frameworks"
                if shapes.attached_library:
                    checks += ", linked system library"
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            append(self.args.output / "validation.jsonl", {"trial": label, "passed": False, "error": str(error)})
            raise
        append(self.args.output / "validation.jsonl", {"trial": label, "passed": True, "checks": checks})

    def build_description(self, log):
        prefix = "Build description path: "
        with log.open(encoding="utf-8", errors="replace") as output:
            for line in output:
                if line.startswith(prefix):
                    return self.redact([line.removeprefix(prefix).strip()])[0]
        return None

    def cached_build_descriptions(self):
        data = self.derived / "Build/Intermediates.noindex/XCBuildData"
        return self.redact(sorted(str(path) for path in data.glob("*.xcbuilddata") if path.is_dir()))

    def edit(self, kind, revision):
        source, contents = (LEAF_EDIT, leaf_source) if kind == "leaf" else (CORE_EDIT, core_source)
        for root in self.roots.values():
            write(root / source, contents(revision))
        self.revisions[kind] = revision

    def pair(self, scenario, pair, *, timed=True):
        order = TOOLS if pair % 2 else tuple(reversed(TOOLS))
        for position, tool in enumerate(order, 1):
            self.measure(tool, scenario, pair, position, timed)

    def run(self):
        self.prepare()
        self.pair("cold", 1)
        self.pair("prime", 0, timed=False)
        for pair in range(1, self.args.pairs + 1):
            self.pair("no-op", pair)
            self.edit("leaf", pair)
            self.pair("leaf-edit", pair)
        for pair in range(1, self.args.pairs + 1):
            self.edit("core", pair)
            self.pair("core-edit", pair)
        self.edit("leaf", 0)
        self.edit("core", 0)
        self.pair("revert", 0, timed=False)
        summarize(self.args.output)


def stats(values):
    return {"median": statistics.median(values), "min": min(values), "max": max(values)}


def summarize(output):
    rows = [json.loads(row) for row in (output / "samples.jsonl").read_text().splitlines()]
    meta = json.loads((output / "meta.json").read_text())
    validation = [json.loads(row) for row in (output / "validation.jsonl").read_text().splitlines()]
    passed = {f"raw/{row['trial']}" for row in validation if row["passed"]}
    require(len(passed) == len(rows) and passed == {row["log"] for row in rows}, "Incomplete or failed validation")
    summary = {}
    report = ["# Build time", "", "Descriptive results; one cold pair is context, not a cold-build comparison claim.", "",
              "| Scenario | Pairs | Xcode median (s) | Struo median (s) | Median paired Struo/Xcode |",
              "| --- | ---: | ---: | ---: | ---: |"]
    for scenario in ("prime", *SCENARIOS, "revert"):
        timed = scenario in SCENARIOS
        expected = list(range(1, meta["cold_pairs" if scenario == "cold" else "warm_pairs"] + 1)) if timed else [0]
        observations = [row for row in rows if row["scenario"] == scenario]
        require(len(observations) == len(expected) * len(TOOLS)
                and all(row["exit_code"] == 0 and row["timed"] is timed for row in observations),
                f"Incomplete or failed benchmark: {scenario}")
        groups = {tool: sorted((row["pair"], row["seconds"]) for row in observations if row["tool"] == tool)
                  for tool in TOOLS}
        require(all([pair for pair, _ in group] == expected for group in groups.values()), f"Broken pairs: {scenario}")
        if not timed:
            continue
        count = len(expected)
        native, struo = [[seconds for _, seconds in groups[tool]] for tool in TOOLS]
        ratios = [s / n for n, s in zip(native, struo, strict=True)]
        summary[scenario] = {"pairs": count, "xcodebuild_seconds": stats(native), "struo_seconds": stats(struo),
                             "paired_struo_over_xcode": stats(ratios)}
        report.append(f"| {scenario} | {count} | {statistics.median(native):.3f} | {statistics.median(struo):.3f} | "
                      f"{statistics.median(ratios):.3f} |")
    dump(output / "summary.json", summary)
    write(output / "RESULTS.md", "\n".join(report) + "\n")
    print("\n".join(report), flush=True)


def main():
    parser = argparse.ArgumentParser(description="Compare end-to-end simulator builds on an idle Mac.")
    parser.add_argument("output", type=Path, help="new results directory, or existing evidence for --summarize")
    parser.add_argument("--struo-binary", type=Path)
    parser.add_argument("--struo-revision", help="full source revision used to build the executable")
    parser.add_argument("--struo-origin", help="release asset URL or exact local build command")
    parser.add_argument("--tier", choices=TIERS, default="large")
    add_shape_arguments(parser)
    parser.add_argument("--pairs", type=int, default=3, help="warm pairs per scenario (default: 3)")
    parser.add_argument("--timeout", type=int, default=600, help="timeout in seconds per build (default: 600)")
    parser.add_argument("--summarize", action="store_true", help="recompute the summary from a completed run")
    args = parser.parse_args()
    args.output = args.output.resolve()
    if args.summarize:
        summarize(args.output)
        return
    args.shapes = shape_arguments(parser, args)
    if platform.system() != "Darwin":
        parser.error("comparison needs macOS and Xcode; generation without prebuilt frameworks is portable")
    if not args.struo_binary or not os.access(args.struo_binary, os.X_OK):
        parser.error("supply an executable --struo-binary")
    if not re.fullmatch("[0-9a-f]{40}", args.struo_revision or "") or not args.struo_origin:
        parser.error("supply --struo-revision as a full commit and --struo-origin")
    if not 1 <= args.pairs <= 9999 or args.timeout < 1:
        parser.error("--pairs must be in 1..9999 and --timeout must be positive")
    args.struo_binary = args.struo_binary.resolve()
    args.output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="struo-xcode-") as temp:
        Comparison(args, Path(temp).resolve()).run()


if __name__ == "__main__":
    main()
