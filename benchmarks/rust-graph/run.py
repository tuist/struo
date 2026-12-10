#!/usr/bin/env python3
"""Build the same generated Rust crate graph with Struo, Cargo, Bazel and Buck2."""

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
import time


HERE = Path(__file__).resolve().parent
TARGET = "cargo_app_bin_app"
CASES = ("cold", "no-op", "leaf", "core", "revert")


def run(command, root, env):
    return subprocess.run(command, cwd=root, env=env, text=True, capture_output=True, check=True).stdout.strip()


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def graph(width):
    libraries = [f"lib{i:03}" for i in range(width)]
    return [("core_lib", []), *((name, ["core_lib"]) for name in libraries), ("app", libraries)]


def prepare(root, crates, engine, rustc, env):
    root.mkdir()
    (root / "Cargo.toml").write_text(
        f"[workspace]\nresolver = '2'\nmembers = {json.dumps([name for name, _ in crates])}\n"
        "[profile.dev]\ndebug = 0\ncodegen-units = 16\nincremental = false\n"
    )
    (root / ".gitignore").write_text("/target/\n/.struo/\n/bazel-*\n/buck-out/\n")
    build = []
    for name, deps in crates:
        binary = name == "app"
        source = f"{name}/src/{'main' if binary else 'lib'}.rs"
        (root / source).parent.mkdir(parents=True)
        (root / name / "Cargo.toml").write_text(
            f"[package]\nname = '{name}'\nversion = '0.1.0'\nedition = '2021'\n[dependencies]\n"
            + "".join(f"{dep} = {{path = '../{dep}'}}\n" for dep in deps)
        )
        if binary:
            code = 'fn main() { println!("{}", 7 + ' + " + ".join(f"{dep}::value()" for dep in deps) + "); }\n"
        else:
            value = "3" if name == "core_lib" else f"core_lib::value() + {int(name[3:])}"
            code = f"#[inline(never)]\npub fn value() -> u64 {{ {value} }}\n"
        (root / source).write_text(code)
        if engine in ("bazel", "buck2"):
            fields = dict(name=json.dumps(name), deps=json.dumps([f":{dep}" for dep in deps]),
                          src=json.dumps(source), binary=str(binary), rustc=json.dumps(str(rustc)))
            if engine == "buck2":
                fields["path"] = json.dumps(env["PATH"])
            build.append("rust_crate(" + ", ".join(f"{key} = {value}" for key, value in fields.items()) + ")")
    run(["cargo", "generate-lockfile", "--offline"], root, env)
    if engine == "bazel":
        (root / "MODULE.bazel").write_text('module(name = "rust_graph_benchmark")\n')
        shutil.copyfile(HERE / "bazel.bzl", root / "bazel.bzl")
        (root / "BUILD.bazel").write_text('load(":bazel.bzl", "rust_crate")\n' + "\n".join(build) + "\n")
    elif engine == "buck2":
        (root / ".buckconfig").write_text("[cells]\n root = .\n[build]\n execution_platforms = root//:platforms\n")
        shutil.copyfile(HERE / "buck.bzl", root / "buck.bzl")
        (root / "BUCK").write_text('load(":buck.bzl", "rust_crate", "platforms")\n'
                                  'platforms(name = "platforms")\n' + "\n".join(build) + "\n")
    run(["git", "init", "-q"], root, env)


def command(engine, binary, root, jobs, memory):
    if engine == "cargo":
        return [str(binary), "build", "--locked", "--offline", "-p", "app", "--jobs", str(jobs)]
    if engine == "bazel":
        return [str(binary), "--ignore_all_rc_files", f"--install_base={root.parent.parent}/bazel-install",
                f"--output_base={root.parent}/bazel-state", "--host_jvm_args=-Xmx1g", "build", "//:app", f"--jobs={jobs}",
                f"--repository_cache={root.parent.parent}/bazel-repositories", "--spawn_strategy=local", "--noshow_progress", "--color=no"]
    if engine == "buck2":
        return [str(binary), "build", "//:app", "--num-threads", str(jobs), "--local-only",
                "--console", "simple", "--show-full-json-output"]
    return [str(binary), "build", TARGET, "--format", "json", "--quiet", "--cpu-limit", str(jobs), "--memory-limit", memory]


def executable(engine, root, stdout):
    if engine == "cargo":
        return root / "target/debug/app"
    if engine == "bazel":
        return root / "bazel-bin/app/app"
    if engine == "buck2":
        return root / next(iter(json.loads(stdout).values()))
    return root / ".struo/out" / TARGET / "app"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("struo", type=Path)
    parser.add_argument("directory", type=Path, help="New directory for workspaces and raw samples")
    parser.add_argument("--baseline", type=Path, help="Optional second Struo binary")
    parser.add_argument("--runs", type=int, default=20)
    parser.add_argument("--width", type=int, default=24)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--struo-memory", default="2GiB")
    parser.add_argument("--cold-only", action="store_true", help="Compare cold builds against Cargo and Buck2 only")
    args = parser.parse_args()
    if min(args.runs, args.width, args.jobs) < 1:
        parser.error("runs, width and jobs must be positive")
    directory = args.directory.resolve()
    directory.mkdir(parents=True)
    env = {key: value for key, value in os.environ.items()
           if key == "CARGO_HOME" or (not key.startswith(("CARGO_", "RUSTC_", "STRUO_")) and key not in {"RUSTFLAGS", "RUSTC"})}
    env.update(USE_BAZEL_VERSION="9.3.3", BAZELISK_HOME=str(directory / "bazelisk"), STRUO_CACHE_PROVIDER="local")
    rustc = Path(run(["rustc", "--print", "sysroot"], directory, env)) / "bin/rustc"
    env["PATH"] = str(rustc.parent) + os.pathsep + env["PATH"]
    tools = {"struo": args.struo.resolve()}
    cases = ("cold",) if args.cold_only else CASES
    for engine, name in [("cargo", "cargo"), ("bazel", "bazelisk"), ("buck2", "buck2")]:
        if args.cold_only and engine == "bazel":
            continue
        binary = shutil.which(name, path=env["PATH"])
        if not binary:
            parser.error(f"{name} is required on PATH; run this script through mise")
        tools[engine] = Path(binary)
    if args.baseline:
        tools["baseline"] = args.baseline.resolve()
    versions = {engine: run([str(binary), *(["--ignore_all_rc_files", "--batch", f"--install_base={directory}/bazel-install", "version"]
                                           if engine == "bazel" else ["--version"])], directory, env) for engine, binary in tools.items()}
    (directory / "meta.json").write_text(json.dumps({
        "versions": versions, "rustc": run([str(rustc), "-vV"], directory, env), "host": list(platform.uname()),
        "logical_cpus": len(os.sched_getaffinity(0)), "width": args.width, "jobs": args.jobs,
        "struo_memory": args.struo_memory, "rounds": args.runs,
        "binaries": {engine: {"path": str(binary), "sha256": sha(binary)}
                     for engine, binary in tools.items()},
        **({"bazel_sha256": sha(next((directory / "bazelisk/downloads").glob("sha256/*/bin/bazel")))} if "bazel" in tools else {}),
    }, indent=2) + "\n")
    crates = graph(args.width)
    seed = 7 + 3 * args.width + sum(range(args.width))
    samples = {(engine, case): [] for engine in tools for case in cases}
    for round_index in range(args.runs):
        state = directory / f"round-{round_index:02}"
        state.mkdir()
        workspaces = {}
        for engine, binary in tools.items():
            root = state / engine
            isolated = env | dict(XDG_CACHE_HOME=str(state / f"{engine}-cache"),
                                  XDG_STATE_HOME=str(state / f"{engine}-logs"), XDG_CONFIG_HOME=str(state / f"{engine}-config"))
            prepare(root, crates, engine, rustc, isolated)
            workspaces[engine] = root, isolated, command(engine, binary, root, args.jobs, args.struo_memory)
        order = list(tools)
        try:
            for case_index, case in enumerate(cases):
                rotation = (round_index + case_index) % len(order)
                for engine in order[rotation:] + order[:rotation]:
                    root, isolated, argv = workspaces[engine]
                    leaf, core = root / "app/src/main.rs", root / "core_lib/src/lib.rs"
                    if case == "leaf":
                        leaf.write_text(leaf.read_text().replace("7 +", "11 +", 1))
                    if case == "core":
                        core.write_text(core.read_text().replace("{ 3 }", "{ 5 }"))
                    if case == "revert":
                        leaf.write_text(leaf.read_text().replace("11 +", "7 +", 1))
                        core.write_text(core.read_text().replace("{ 5 }", "{ 3 }"))
                    expected = seed + {"leaf": 4, "core": 4 + 2 * args.width}.get(case, 0)
                    start = time.perf_counter_ns()
                    result = subprocess.run(argv, cwd=root, env=isolated, capture_output=True, text=True)
                    elapsed = time.perf_counter_ns() - start
                    (state / f"{engine}-{case}.stdout").write_text(result.stdout)
                    (state / f"{engine}-{case}.stderr").write_text(result.stderr)
                    result.check_returncode()
                    output = executable(engine, root, result.stdout)
                    actual = run([str(output)], root, isolated)
                    if actual != str(expected):
                        raise RuntimeError(f"{engine} {case}: {output} printed {actual!r}, expected {expected}")
                    row = dict(round=round_index, engine=engine, case=case, ns=elapsed, argv=argv, output=int(actual),
                               edited_sources={str(path.relative_to(root)): sha(path) for path in (leaf, core)})
                    with (directory / "samples.jsonl").open("a") as log:
                        log.write(json.dumps(row) + "\n")
                    samples[engine, case].append(elapsed)
                    print(f"{round_index:02} {engine:<8} {case:<8} {elapsed / 1e6:8.1f} ms", flush=True)
        finally:
            for engine, (root, isolated, argv) in workspaces.items():
                if engine in ("bazel", "buck2"):
                    stop = argv[:argv.index("build")] + ["shutdown" if engine == "bazel" else "kill"]
                    subprocess.run(stop, cwd=root, env=isolated, capture_output=True)
    summary = {}
    for case in cases:
        summary[case] = {}
        for engine in tools:
            times = samples[engine, case]
            cell = {"median_ms": statistics.median(times) / 1e6}
            if len(times) >= 20:
                cell["exploratory_p95_ms"] = sorted(times)[math.ceil(0.95 * len(times)) - 1] / 1e6
            if engine != "struo":
                pairs = list(zip(samples["struo", case], times, strict=True))
                cell["struo_wins"] = sum(candidate < reference for candidate, reference in pairs)
                cell["median_struo_to_reference_ratio"] = statistics.median(candidate / reference for candidate, reference in pairs)
            summary[case][engine] = cell
    (directory / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")


if __name__ == "__main__":
    main()
