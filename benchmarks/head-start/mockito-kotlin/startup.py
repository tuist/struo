"""Compare stateless, previous incremental and optimized incremental Kotlin builds.

Run through mise on an idle machine. This builds the production JVM module,
not Gradle, tests or publishing. Downloads happen before all timed builds.
"""

import argparse
from datetime import datetime, timezone
import hashlib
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
import urllib.request

REVISION = "29a7a996b29c83cfd4c08b5f2f85c88728640da2"
REPOSITORY = "https://github.com/mockito/mockito-kotlin.git"
ARTIFACTS = [
    ("org/mockito/mockito-core/5.20.0/mockito-core-5.20.0.jar", "d1a96d252128d3a4247cfd8a2e76412efa3cc103977be17933c942117a24f374"),
    ("org/jetbrains/kotlinx/kotlinx-coroutines-core-jvm/1.10.2/kotlinx-coroutines-core-jvm-1.10.2.jar", "5ca175b38df331fd64155b35cd8cae1251fa9ee369709b36d42e0a288ccce3fd"),
]
MANIFEST = """java_import(name = "dependencies", jars = ["libs/*.jar"])

kotlin_jvm_library(
    name = "library",
    srcs = ["mockito-kotlin/src/main/kotlin/**/*.kt"],
    deps = ["./dependencies"],
    jvm_target = "11",
)
"""
EDIT = "mockito-kotlin/src/main/kotlin/org/mockito/kotlin/internal/CreateInstance.kt"
PROBE = """public class Probe {
  public static void main(String[] args) {
    Integer value = org.mockito.kotlin.internal.CreateInstanceKt.createInstance(
        kotlin.jvm.JvmClassMappingKt.getKotlinClass(int.class));
    System.out.print(value);
  }
}
"""


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def output(argv, **kwargs):
    return subprocess.check_output(argv, text=True, stderr=subprocess.STDOUT, **kwargs).strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", type=Path, required=True)
    parser.add_argument("--after", type=Path, required=True)
    parser.add_argument("--results", type=Path, required=True)
    parser.add_argument("--runs", type=int, default=20)
    parser.add_argument("--modes", nargs="+", choices=["stateless", "before", "after"], default=["stateless", "before", "after"])
    args = parser.parse_args()
    assert args.runs > 0
    results = args.results.resolve()
    results.mkdir(parents=True, exist_ok=False)
    raw = results / "raw"
    raw.mkdir()
    shutil.copyfile(__file__, results / "startup.py")
    available = {"stateless": args.after.resolve(), "before": args.before.resolve(), "after": args.after.resolve()}
    binaries = {mode: available[mode] for mode in args.modes}
    kotlin_home = Path(shutil.which("kotlinc")).parents[1]
    stdlib = kotlin_home / "lib/kotlin-stdlib.jar"
    metadata = {
        "date": datetime.now(timezone.utc).isoformat(), "repository": REPOSITORY,
        "revision": REVISION, "release": "6.1.0", "runs": args.runs,
        "machine": platform.platform(), "cpus": os.cpu_count(),
        "memory": Path("/proc/meminfo").read_text().splitlines()[0],
        "cgroup_memory_max": Path("/sys/fs/cgroup/memory.max").read_text().strip() if Path("/sys/fs/cgroup/memory.max").exists() else None,
        "java": output(["java", "-version"]), "kotlin": output(["kotlinc", "-version"]),
        "binaries": {name: {"path": str(path), "sha256": digest(path)} for name, path in binaries.items()},
        "dependencies": ARTIFACTS, "manifest": MANIFEST, "edit_file": EDIT,
        "edit": "In the existing non-inline createInstance(KClass) overload, return the round number for Int and retain castNull for other classes; check actual JVM execution",
        "method": "Independent live checkouts, retained compiler states, rotating order, change tracker disabled, local cache only, untimed seed per mode",
        "limitations": "Unpublished debug binaries with CLI debug symbols stripped. No Gradle, network shaping, tests or publishing. Compiler is Kotlin 2.4.21, not the upstream Gradle compiler pin. p95 is exploratory nearest-rank.",
    }
    (results / "meta.json").write_text(json.dumps(metadata, indent=2) + "\n")
    rows = []
    with tempfile.TemporaryDirectory(prefix="struo-kotlin-startup-") as temporary:
        root = Path(temporary)
        source = root / "source"
        subprocess.run(["git", "clone", "--quiet", "--no-checkout", "--depth", "1", "--branch", "v6.1.0", REPOSITORY, str(source)], check=True)
        subprocess.run(["git", "-C", str(source), "checkout", "--quiet", "--detach", REVISION], check=True)
        assert output(["git", "-C", str(source), "rev-parse", "HEAD"]) == REVISION
        sources = sorted(source.glob("mockito-kotlin/src/main/kotlin/**/*.kt"))
        metadata["source_files"] = {str(path.relative_to(source)): digest(path) for path in sources}
        metadata["source_lines"] = sum(len(path.read_text().splitlines()) for path in sources)
        libs = source / "libs"
        libs.mkdir()
        for artifact, expected in ARTIFACTS:
            path = libs / artifact.rsplit("/", 1)[1]
            with urllib.request.urlopen("https://repo.maven.apache.org/maven2/" + artifact, timeout=60) as response, path.open("wb") as stream:
                shutil.copyfileobj(response, stream, 65536)
            assert digest(path) == expected, path
        baseline = (source / EDIT).read_text()
        assert baseline.count("    return castNull()") == 1
        environments = {}
        retained = {}
        for mode in binaries:
            work = root / mode
            shutil.copytree(source, work, ignore=shutil.ignore_patterns(".git"))
            manifest = MANIFEST
            if mode != "stateless":
                manifest = 'local_execution_state(enabled = True, max_size = "512MiB")\n\n' + manifest
            (work / "struo.star").write_text(manifest)
            home = work / "home"
            environments[mode] = dict(os.environ, HOME=str(home), XDG_CACHE_HOME=str(home / "cache"), XDG_CONFIG_HOME=str(home / "config"), XDG_STATE_HOME=str(home / "state"), STRUO_CHANGE_TRACKER="0", STRUO_CACHE_PROVIDER="local")

        def build(mode, round_number):
            work = root / mode
            started = time.perf_counter()
            with (raw / f"{mode}-{round_number}.log").open("w") as log:
                run = subprocess.run([str(binaries[mode]), "--format", "json", "build", "library"], cwd=work, env=environments[mode], stdout=log, stderr=subprocess.STDOUT)
            elapsed = time.perf_counter() - started
            row = {"mode": mode, "round": round_number, "seconds": elapsed, "exit": run.returncode}
            rows.append(row)
            (results / "timings.json").write_text(json.dumps(rows, indent=2) + "\n")
            assert run.returncode == 0, raw / f"{mode}-{round_number}.log"
            jar = work / ".struo/out/library/library.jar"
            value = output(["java", "-cp", str(root / "probe") + ":" + str(jar) + ":" + str(stdlib), "Probe"])
            assert value == (str(round_number) if round_number else "null"), (mode, round_number, value)
            if mode != "stateless":
                unchanged = next((work / ".struo/local-execution-state/data").glob("*/classes/org/mockito/kotlin/KStubbing.class"))
                if round_number == 0:
                    retained[mode] = unchanged.stat().st_mtime_ns
                else:
                    assert unchanged.stat().st_mtime_ns == retained[mode], "unrelated class was recompiled"
            print(mode, round_number, f"{elapsed:.4f}s", flush=True)

        probe = root / "Probe.java"
        probe.write_text(PROBE)
        # Seed once before compiling the behavioral probe, outside every edit timer.
        first_mode = next(iter(binaries))
        first = root / first_mode
        with (raw / "probe-seed.log").open("w") as log:
            subprocess.run([str(binaries[first_mode]), "build", "library", "--quiet"], cwd=first, env=environments[first_mode], stdout=log, stderr=subprocess.STDOUT, check=True)
        subprocess.run(["javac", "--release", "11", "-cp", str(first / ".struo/out/library/library.jar") + ":" + str(stdlib), "-d", str(root / "probe"), str(probe)], check=True)
        for mode in binaries:
            # Remove the probe seed's working outputs so every timed seed compiles.
            if mode == first_mode:
                shutil.rmtree(first / ".struo")
                shutil.rmtree(first / "home")
            build(mode, 0)
        for round_number in range(1, args.runs + 1):
            modes = list(binaries)
            offset = (round_number - 1) % len(modes)
            for mode in modes[offset:] + modes[:offset]:
                (root / mode / EDIT).write_text(baseline.replace("    return castNull()", f"    return if (kClass == Int::class) {round_number} as T else castNull()"))
                build(mode, round_number)
        with tarfile.open(results / "session-logs.tar.gz", "w:gz") as archive:
            for mode in binaries:
                for path in sorted((root / mode / "home/state").rglob("*.log")):
                    archive.add(path, arcname=mode + "/" + str(path.relative_to(root / mode / "home/state")))
    summary = {}
    for mode in binaries:
        values = [row["seconds"] for row in rows if row["mode"] == mode and row["round"] > 0]
        summary[mode] = {"samples": len(values), "median": statistics.median(values), "p95": sorted(values)[math.ceil(.95 * len(values)) - 1], "min": min(values), "max": max(values)}
    (results / "meta.json").write_text(json.dumps(metadata, indent=2) + "\n")
    (results / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
