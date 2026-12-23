#!/usr/bin/env python3
"""Pair a Struo baseline with a candidate or Gradle on a pinned Android SDK starter."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import select
import shutil
import statistics
import subprocess
import time
import zipfile


STARTER = "crates/struo-frontend/prelude/examples/android-binary-minimal"
TARGET = "apps/hello/Hello"
GRADLE_FILES = Path(__file__).resolve().parent / "gradle"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def capture(*args):
    return subprocess.check_output(args, stderr=subprocess.STDOUT, text=True).strip()


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")


def session_command(path):
    with path.open() as stream:
        for line in stream:
            if not line.endswith("\n"):
                break
            fields = json.loads(line)["fields"]
            if fields.get("message") == "session started":
                return fields["command"]


def timed_build(command, *, cwd, env, log, timeout):
    start = time.monotonic_ns()
    deadline = start + int(timeout * 1e9)
    with subprocess.Popen(command, cwd=cwd, env=env, stdout=log, stderr=subprocess.STDOUT) as child:
        try:
            fd = os.pidfd_open(child.pid)
            try:
                poller = select.poll()
                poller.register(fd, select.POLLIN)
                remaining_ms = max(0, math.ceil((deadline - time.monotonic_ns()) / 1e6))
                if not poller.poll(remaining_ms):
                    raise subprocess.TimeoutExpired(command, timeout)
                return child.wait(), time.monotonic_ns() - start
            finally:
                os.close(fd)
        except BaseException:
            child.kill()
            raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("before", "after", "sdk", "work", "results"):
        parser.add_argument("--" + name, type=lambda p: Path(p).resolve(), required=name != "after")
    for name in ("before-revision", "after-revision", "fixture-revision"):
        parser.add_argument("--" + name, required=name != "after-revision")
    parser.add_argument("--gradle", type=lambda p: Path(p).resolve())
    parser.add_argument("--gradle-home", type=lambda p: Path(p).resolve())
    parser.add_argument("--pairs", type=int, default=20)
    parser.add_argument("--tracker", choices=("default", "disabled"), default="default")
    args = parser.parse_args()
    if args.pairs < 1:
        parser.error("--pairs must be positive")
    if bool(args.gradle) != bool(args.gradle_home):
        parser.error("--gradle and --gradle-home must be supplied together")
    if bool(args.after) != bool(args.after_revision):
        parser.error("--after and --after-revision must be supplied together")
    if not args.after and not args.gradle:
        parser.error("supply either a candidate Struo executable or Gradle")
    try:
        os.close(os.pidfd_open(os.getpid()))
    except (AttributeError, OSError) as error:
        parser.error(f"timing requires Linux with pidfd_open enabled: {error}")

    sdk = args.sdk
    tools = sdk / "build-tools/35.0.0"
    binaries = {"before": args.before}
    if args.after:
        binaries["after"] = args.after
    modes = [*binaries, *(["gradle"] if args.gradle else [])]
    revisions = {mode: getattr(args, mode + "_revision") for mode in binaries}
    for revision in [*revisions.values(), args.fixture_revision]:
        if not re.fullmatch(r"[0-9a-f]{40}", revision):
            parser.error("revisions must be full commit SHAs")

    args.work.mkdir()
    args.results.mkdir()
    raw = args.results / "raw"
    raw.mkdir()
    archive = subprocess.check_output(["git", "archive", args.fixture_revision, STARTER])
    write_json(args.results / "meta.json", {
        "fixture_revision": args.fixture_revision,
        "fixture_archive_sha256": hashlib.sha256(archive).hexdigest(),
        "binaries": {mode: {
            "revision": revisions[mode], "sha256": digest(binary), "version": capture(binary, "--version"),
        } for mode, binary in binaries.items()},
        "pairs": args.pairs, "platform": platform.platform(), "cpus": len(os.sched_getaffinity(0)),
        "timer": "monotonic_ns with pidfd completion",
        "memory": Path("/proc/meminfo").read_text().splitlines()[0],
        "java": capture("java", "-version"), "kotlin": capture("kotlinc", "-version"),
        "aapt2": capture(tools / "aapt2", "version"), "d8": capture(tools / "d8", "--version"),
        "android_jar_sha256": digest(sdk / "platforms/android-35/android.jar"),
        "d8_jar_sha256": digest(tools / "lib/d8.jar"),
        "tracker": args.tracker, "signing": "none",
        "gradle": {"version": capture(args.gradle, "--version"),
                   "settings_sha256": digest(GRADLE_FILES / "settings.gradle"),
                   "build_sha256": digest(GRADLE_FILES / "build.gradle")} if args.gradle else None,
    })

    projects = {}
    for mode in modes:
        base = args.work / mode
        base.mkdir()
        subprocess.run(["tar", "-xf", "-", "-C", base], input=archive, check=True)
        project = base / "project"
        (base / STARTER).rename(project)
        manifest = project / "struo.star"
        text = manifest.read_text()
        anchor = 'name = "Hello",'
        assert text.count(anchor) == 1
        manifest.write_text(text.replace(
            anchor, anchor + ' signing = "none", compile_sdk = 35, build_tools_version = "35.0.0",'))
        if mode == "gradle":
            for name in ("app", "greeting"):
                (project / name).mkdir()
            for source in GRADLE_FILES.glob("*.gradle"):
                shutil.copyfile(source, project / source.name)
        projects[mode] = project

    def trial(mode, scenario, index, expected_label, expected_java):
        base = args.work / mode
        project = projects[mode]
        apk = project / ("app/build/outputs/apk/debug/app-debug-unsigned.apk" if mode == "gradle"
                         else f".struo/out/{TARGET}/Hello.apk")
        if scenario == "warm-restore":
            apk.unlink()
        state = base / "state"
        env = dict(os.environ, ANDROID_HOME=str(sdk), ANDROID_SDK_ROOT=str(sdk),
                   XDG_CACHE_HOME=str(base / "cache"), XDG_STATE_HOME=str(state),
                   STRUO_CACHE_PROVIDER="local",
                   STRUO_LOG="struo=debug,struo_core=debug,warn")
        env.pop("STRUO_CHANGE_TRACKER", None)
        if args.tracker == "disabled":
            env["STRUO_CHANGE_TRACKER"] = "0"
        if mode == "gradle":
            env["GRADLE_USER_HOME"] = str(args.gradle_home)
            command = [args.gradle, ":app:assembleDebug", "--max-workers=4", "--console=plain", "--build-cache"]
            if scenario != "seed":
                command.append("--offline")
        else:
            command = [binaries[mode], "build", TARGET]
        logdir = state / "struo/logs"
        previous = set(logdir.glob("*.log"))
        stem = f"{scenario}-{index:02d}-{mode}"
        with (raw / (stem + ".txt")).open("wb") as log:
            returncode, elapsed_ns = timed_build(command, cwd=project, env=env, log=log, timeout=180)
        session = None
        if mode != "gradle":
            new_sessions = set(logdir.glob("*.log")) - previous
            build_sessions = []
            for path in new_sessions:
                try:
                    is_build = session_command(path) == "build"
                    suffix = "" if is_build and not build_sessions else "-" + path.stem
                    shutil.copyfile(path, raw / (stem + suffix + ".jsonl"))
                except (OSError, ValueError, KeyError, TypeError) as error:
                    print(f"{stem}: could not retain session {path.name}: {error}", flush=True)
                    continue
                if is_build:
                    build_sessions.append(path)
        if returncode:
            raise subprocess.CalledProcessError(returncode, command)
        if mode != "gradle":
            (session,) = build_sessions

        badging = capture(tools / "aapt2", "dump", "badging", apk)
        assert f"application-label:'{expected_label}'" in badging, badging
        with zipfile.ZipFile(apk) as zipped:
            dex = [zipped.read(name) for name in sorted(zipped.namelist()) if re.fullmatch(r"classes\d*\.dex", name)]
            assert any(expected_java.encode() + b"\0" in contents for contents in dex), stem
            assert any(b"Ldev/struo/hello/MainActivity;\0" in contents for contents in dex), stem

        record = {
            "mode": mode, "scenario": scenario, "round": index, "elapsed_ns": elapsed_ns,
            "apk_sha256": digest(apk), "dex_sha256": [hashlib.sha256(contents).hexdigest() for contents in dex],
            "label_verified": expected_label, "java_string_verified": expected_java,
            "session": session.stem if session else None,
        }
        with (args.results / "samples.jsonl").open("a") as samples:
            samples.write(json.dumps(record) + "\n")
        print(f"{stem}: {elapsed_ns / 1e9:.3f}s", flush=True)
        return record

    label, java = "Struo Hello", " from Java"
    for mode in modes:
        trial(mode, "seed", 0, label, java)

    results = {}
    for scenario in ("no-op", "warm-restore", "resource-edit", "java-edit"):
        observations = []
        for index in range(1, args.pairs + 1):
            if scenario == "resource-edit":
                old, label = label, f"Struo Run {index:02d}"
                path = "res/values/strings.xml"
            elif scenario == "java-edit":
                old, java = java, f" from Java {index:02d}"
                path = "src/dev/struo/greeting/Greeting.java"
            else:
                path = None
            if path:
                new = label if scenario == "resource-edit" else java
                for project in projects.values():
                    source = project / "apps/hello" / path
                    original = source.read_text()
                    assert original.count(old) == 1
                    source.write_text(original.replace(old, new))
                assert len({digest(p / "apps/hello" / path) for p in projects.values()}) == 1

            if len(modes) == 3:
                offset = (index - 1) % len(modes)
                order = modes[offset:] + modes[:offset]
                if (index - 1) // len(modes) % 2:
                    order.reverse()
            else:
                order = modes if index % 2 else modes[::-1]
            pair = {mode: trial(mode, scenario, index, label, java) for mode in order}
            if args.after:
                assert pair["before"]["dex_sha256"] == pair["after"]["dex_sha256"], pair
            observations.extend(pair.values())

        result = {}
        for mode in modes:
            values = sorted(r["elapsed_ns"] / 1e9 for r in observations if r["mode"] == mode)
            result[mode] = {"median_seconds": statistics.median(values),
                            "p95_seconds": values[math.ceil(.95 * len(values)) - 1],
                            "max_seconds": values[-1]}
        results[scenario] = result
        write_json(args.results / "summary.json", results)


if __name__ == "__main__":
    main()
