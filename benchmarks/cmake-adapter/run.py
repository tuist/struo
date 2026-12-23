#!/usr/bin/env python3
"""Linux local benchmark: alternate two Struo binaries and native CMake/Ninja."""

import argparse
from datetime import datetime, timezone
import hashlib
import itertools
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


REVISION = "51b7f2abdade71cd9bb0e7a373ef2610ec6f9daf"
MANIFEST = """cmake_project(
    name = "tree",
    srcs = ["CMakeLists.txt", "*.c", "*.h", "*.cmakein", "zlib.map"],
    build_type = "Debug",
    build_targets = ["zlib"],
    build_args = ["--parallel", "2"],
    configure_args = ["-DZLIB_BUILD_EXAMPLES=OFF"],
    export_build_tree = True,
    native_paths = True,
"""
PRODUCT = """\
    products = ["libz.so.1.3.1"],
)
"""
CONSUMER = """\
)

cmake_project(
    name = "zlib",
    deps = ["tree"],
"""
DISCOVERED = """cmake_native_workspace(
    name = "cmake",
    srcs = ["CMakeLists.txt"],
    build_type = "Debug",
    configure_args = ["-DZLIB_BUILD_EXAMPLES=OFF"],
)
"""
CHECK = """
import ctypes, sys
version = ctypes.CDLL(sys.argv[1]).zlibVersion
version.restype = ctypes.c_char_p
actual = version().decode()
if actual != sys.argv[2]:
    sys.exit(f'expected {sys.argv[2]}, got {actual}')
"""


def run(argv, cwd=None, env=None):
    result = subprocess.run(argv, cwd=cwd, env=env, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True)
    if result.returncode:
        raise SystemExit(f"{argv!r} failed ({result.returncode}):\n{result.stdout}")
    return result.stdout


def record(argv, cwd, env, product, value):
    start = time.perf_counter_ns()
    log = run(argv, cwd, env)
    ns = time.perf_counter_ns() - start
    run(["python3", "-c", CHECK, str(product), value], cwd, env)
    return {"ns": ns, "log": log, "verified": value}


def tool_path(name):
    path = shutil.which(name)
    if path is None:
        raise SystemExit(f"{name} not on PATH")
    resolved = Path(path).resolve()
    if resolved.name == "mise":
        resolved = Path(run([str(resolved), "which", name]).strip()).resolve(strict=True)
    return str(resolved)


def benchmark(args, root):
    source = root / "seed"
    run(["git", "init", "-q", str(source)])
    run(["git", "fetch", "-q", "--depth=1", "https://github.com/madler/zlib", REVISION], source)
    run(["git", "checkout", "-q", "--detach", REVISION], source)
    run(["git", "reset", "--hard", REVISION], source)
    shutil.rmtree(source / ".git")
    (source / "zconf.h").rename(source / "zconf.h.included")
    original = (source / "zutil.c").read_text()
    needle = "return ZLIB_VERSION;"
    assert original.count(needle) == 1

    binaries = {"before": args.before.resolve(), "after": args.after.resolve()}
    modes = [*binaries, "native"]
    # Resolve mise's real executables before isolating HOME.
    tools = {name: tool_path(name) for name in ("cmake", "ninja", "cc")}
    common_env = {"PATH": os.pathsep.join(dict.fromkeys(
        [str(Path(path).parent) for path in tools.values()] + ["/usr/bin", "/bin"])),
        "LC_ALL": "C", "STRUO_CACHE_PROVIDER": "local", "STRUO_CHANGE_TRACKER": "0"}
    for name, tool in tools.items():
        selected = shutil.which(name, path=common_env["PATH"])
        if not selected or Path(selected).resolve() != Path(tool):
            raise SystemExit(f"isolated PATH does not select {name} at {tool}")
    meta = {"revision": REVISION, "rounds": args.rounds, "layout": args.layout,
            "examples": args.examples,
            "platform": platform.platform(),
            "started_utc": datetime.now(timezone.utc).isoformat(),
            "cpus": len(os.sched_getaffinity(0)), "tools": tools,
            "versions": {name: run([tool, "--version"], env=common_env).splitlines()[0]
                         for name, tool in tools.items()},
            "binaries": {name: {"sha256": hashlib.file_digest(path.open("rb"), "sha256").hexdigest(),
                                 "source": revision} for (name, path), revision in
                         zip(binaries.items(), [args.before_revision, args.after_revision], strict=True)}}
    loops = {}
    samples = []
    for mode in modes:
        state = root / mode
        work = state / "work"
        shutil.copytree(source, work)
        env = dict(common_env, HOME=str(state / "home"))
        Path(env["HOME"]).mkdir()
        if mode == "native":
            build = state / "build"
            examples = "ON" if args.examples else "OFF"
            run([tools["cmake"], "-S", str(work), "-B", str(build), "-G", "Ninja",
                 "-DCMAKE_BUILD_TYPE=Debug", f"-DZLIB_BUILD_EXAMPLES={examples}"], work, env)
            argv = [tools["cmake"], "--build", str(build), "--target", "zlib"]
            argv += ["zlibstatic"] if args.layout == "discovered" else ["--parallel", "2"]
            if args.examples:
                argv += ["example", "minigzip", "example64", "minigzip64"]
            product = build / "libz.so.1.3.1"
        else:
            if args.layout == "discovered":
                manifest = DISCOVERED.replace("-DZLIB_BUILD_EXAMPLES=OFF", "-DZLIB_BUILD_EXAMPLES=ON") if args.examples else DISCOVERED
            elif args.layout == "consumer":
                manifest = MANIFEST + CONSUMER + PRODUCT
            else:
                manifest = MANIFEST.replace('name = "tree"', 'name = "zlib"') + PRODUCT
            (work / "struo.star").write_text(manifest)
            argv = [str(binaries[mode]), "--format", "json", "build", "zlib"]
            product = work / ".struo/out/zlib/products" / ("libz.so" if args.layout == "discovered" else "libz.so.1.3.1")
        loops[mode] = (argv, work, env, product)
        samples.append(dict(mode=mode, scenario="seed", **record(*loops[mode], "1.3.1")))

    source_versions = {}
    permutations = list(itertools.permutations(modes))
    for scenario in ("no-op", "warm-edit"):
        for i in range(args.rounds):
            value = "1.3.1" if scenario == "no-op" else f"1.3.1-bench-{i:04d}"
            order = permutations[i % len(permutations)]
            if scenario == "warm-edit":
                edited = original.replace(needle, f'return "{value}";')
                source_versions[value] = hashlib.sha256(edited.encode()).hexdigest()
                for mode in order:
                    (loops[mode][1] / "zutil.c").write_text(edited)
            for mode in order:
                samples.append(dict(mode=mode, scenario=scenario, round=i,
                                    **record(*loops[mode], value)))

    summary = {}
    for scenario in ("no-op", "warm-edit"):
        summary[scenario] = {}
        for mode in modes:
            seconds = sorted(sample["ns"] / 1e9 for sample in samples
                             if sample["scenario"] == scenario and sample["mode"] == mode)
            summary[scenario][mode] = {"median": statistics.median(seconds),
                                       "p95": seconds[math.ceil(0.95 * len(seconds)) - 1],
                                       "min": seconds[0], "max": seconds[-1]}
    result = {"metadata": meta, "summary_seconds": summary, "edited_source_sha256": source_versions,
              "commands": {mode: argv for mode, (argv, _, _, _) in loops.items()},
              "samples": samples}
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(summary, indent=2), flush=True)

    if args.trace:
        args.trace.mkdir(parents=True, exist_ok=True)
        for mode in binaries:
            argv, work, env, product = loops[mode]
            for scenario, expected in [("no-op", value), ("warm-edit", "1.3.1-trace")]:
                if scenario == "warm-edit":
                    (work / "zutil.c").write_text(original.replace(needle, f'return "{expected}";'))
                trace = args.trace / f"{mode}-{scenario}.trace"
                command = ["strace", "-f", "-ttt", "-s", "240", "-e",
                           "trace=execve,newfstatat,statx,getdents64", "-o", str(trace), *argv]
                run(command, work, env)
                run(["python3", "-c", CHECK, str(product), expected], work, env)

    for mode, loop in loops.items():
        (loop[1] / "zutil.c").write_text(original)
        samples.append(dict(mode=mode, scenario="revert-control", **record(*loop, "1.3.1")))
    args.output.write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--before-revision", required=True)
    parser.add_argument("--after-revision", required=True)
    parser.add_argument("--rounds", type=int, default=24)
    parser.add_argument("--layout", choices=("consumer", "direct", "discovered"), default="consumer")
    parser.add_argument("--examples", action="store_true", help="enable the pinned zlib executable targets in the discovered layout")
    parser.add_argument("--trace", type=lambda p: Path(p).resolve())
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    if args.examples and args.layout != "discovered":
        parser.error("--examples requires the discovered layout")
    with tempfile.TemporaryDirectory(prefix="struo-cmake-benchmark-") as temp:
        benchmark(args, Path(temp))
