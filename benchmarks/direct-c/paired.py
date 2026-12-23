#!/usr/bin/env python3
"""Paired local-cache builds of pinned zlib C and its C++ iostream adapter."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import shlex
import shutil
import statistics
import subprocess
import tempfile
import time

REVISION = "51b7f2abdade71cd9bb0e7a373ef2610ec6f9daf"
SOURCES = "adler32 crc32 deflate infback inffast inflate inftrees trees zutil compress uncompr gzclose gzlib gzread gzwrite".split()
ARCHIVE = ".struo/out/zlib/libzlib.a"
OBJECT = ".struo/out/zlib/objects/contrib/iostream3/zfstream.cc.o"
ADAPTER = "contrib/iostream3/zfstream.cc"
PROBE = r"""
#include <cstdio>
#include <cstring>
#include "contrib/iostream3/zfstream.h"
int main() {
    { gzofstream out("probe.gz"); out << "cache-check"; }
    gzifstream in("probe.gz");
    char result[32] = {};
    in >> result;
    if (std::strcmp(result, "cache-check")) return 1;
    std::puts(zError(Z_DATA_ERROR));
}
"""


def run(argv, **kwargs):
    return subprocess.run(argv, check=True, **kwargs)


def output(argv, **kwargs):
    return run(argv, stdout=subprocess.PIPE, text=True, **kwargs).stdout.strip()


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")


def setup(upstream, path, home, cc, cxx, ar, deterministic):
    srcs = [name + ".c" for name in SOURCES] + [ADAPTER]
    headers = sorted(p.name for p in upstream.glob("*.h")) + ["contrib/iostream3/zfstream.h"]
    for source in srcs + headers:
        destination = path / source
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(upstream / source, destination)
    attrs = {
        "compiler": str(cc), "cxx_compiler": str(cxx),
        "copts": ["-O2", "-g0"], "includes": ["."],
        "defines": ["HAVE_UNISTD_H"],
        "header_globs": ["*.h", "contrib/iostream3/zfstream.h"],
    }
    if deterministic:
        attrs["deterministic_archive"] = True
    (path / "struo.star").write_text(
        f'c_library(\n    name = "zlib",\n    srcs = {json.dumps(srcs)},\n'
        + "".join(f"    {k} = {v if isinstance(v, bool) else json.dumps(v)},\n" for k, v in attrs.items())
        + ")\n"
    )
    (home / "probe.cc").write_text(PROBE)
    run([cxx, "-I", path, "-c", "probe.cc", "-o", "probe.o"], cwd=home)
    objects = []
    rules = [
        "rule compile",
        "  command = $compiler -c $in -o $out -DHAVE_UNISTD_H -I . -I contrib/iostream3 -O2 -g0",
        "rule archive",
        f"  command = rm -f $out && {shlex.quote(str(ar))} crs $out $in",
    ]
    for src in sorted(srcs):
        obj = f".struo/out/zlib/objects/{src}.o"
        objects.append(obj)
        rules += [f"build {obj}: compile {src} | {' '.join(headers)}", f"  compiler = {shlex.quote(str(cxx if src == ADAPTER else cc))}"]
    rules += [f"build {ARCHIVE}: archive {' '.join(objects)}", f"default {ARCHIVE}"]
    (path / "build.ninja").write_text("\n".join(rules) + "\n")


def build(binary, workspace, home, evidence, expected, cxx, tracker, *, native=False, profile=False):
    evidence.mkdir()
    logs = home / "state/struo/logs"
    previous_logs = set(logs.glob("*.log"))
    env = {key: os.environ[key] for key in ("PATH",) if key in os.environ}
    env.update({
        "HOME": str(home), "LC_ALL": "C", "STRUO_CACHE_PROVIDER": "local",
        "STRUO_CHANGE_TRACKER": "1" if tracker else "0",
        "STRUO_LOG": "warn,struo=info,struo::commands::graph::build_receipt=debug,struo::commands::graph::analysis::actions=debug",
        "XDG_STATE_HOME": str(home / "state"), "XDG_RUNTIME_DIR": str(home / "run"),
    })
    argv = [binary, "-v"] if native else [binary, "build", "zlib", "--format", "json", "--quiet"]
    if profile:
        argv = ["strace", "-f", "-e", "trace=execve", "-o", evidence / "execve.log", *argv]
    with (evidence / "stdout.log").open("wb") as stdout, (evidence / "stderr.log").open("wb") as stderr:
        start = time.perf_counter_ns()
        result = subprocess.run(argv, cwd=workspace, env=env, stdout=stdout, stderr=stderr)
        elapsed = time.perf_counter_ns() - start
    write_json(evidence / "timing.json", {"seconds": elapsed / 1e9, "returncode": result.returncode})
    if profile and any('cmake", [' in line for line in (evidence / "execve.log").read_text().splitlines()):
        raise RuntimeError(f"{evidence}: direct C workload unexpectedly started CMake")
    actions = {"compile_misses": 0, "archive_misses": 0}
    if not native:
        session_logs = set(logs.glob("*.log")) - previous_logs
        build_logs = []
        for log in sorted(session_logs):
            if any(json.loads(line).get("fields", {}).get("command") == "build" for line in log.read_text().splitlines()):
                build_logs.append(log)
        if len(build_logs) != 1:
            raise RuntimeError(f"expected exactly one Struo build log for {evidence}, found {build_logs}")
        shutil.copyfile(build_logs[0], evidence / "session.jsonl")
        for line in build_logs[0].read_text().splitlines():
            fields = json.loads(line).get("fields", {})
            if fields.get("message") == "completed cacheable declared graph action" and fields.get("cache") == "miss":
                identifier = fields["identifier"]
                actions["compile_misses"] += ":c-compile:" in identifier
                actions["archive_misses"] += identifier.endswith(":c-archive")
    else:
        lines = (evidence / "stdout.log").read_text().splitlines()
        actions["compile_misses"] = sum(" -c " in line for line in lines)
        actions["archive_misses"] = sum(" crs " in line for line in lines)
    result.check_returncode()
    run([cxx, "probe.o", workspace / ARCHIVE, "-o", "probe"], cwd=home)
    actual = output(["./probe"], cwd=home)
    if actual != expected:
        raise RuntimeError(f"{evidence}: expected {expected!r}, got {actual!r}")
    return {
        "seconds": elapsed / 1e9, "expected": expected, "actual": actual,
        "archive_sha256": sha(workspace / ARCHIVE), "cpp_object_sha256": sha(workspace / OBJECT),
        **actions,
    }


def summary(samples):
    ordered = sorted(samples)
    return {"median": statistics.median(ordered), "p95_nearest_rank": ordered[math.ceil(0.95 * len(ordered)) - 1]}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--upstream", type=Path, required=True)
    p.add_argument("--before", type=Path, required=True)
    p.add_argument("--after", type=Path)
    p.add_argument("--before-rev", required=True)
    p.add_argument("--after-rev")
    p.add_argument("--before-deterministic-archive", action="store_true", help="enable archive reuse on the baseline too, when comparing later changes")
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--pairs", type=int, default=20)
    p.add_argument("--ninja", type=Path, help="add an equivalent native Ninja graph")
    p.add_argument("--tracker", action="store_true", help="enable Struo's filesystem tracker")
    p.add_argument("--profile", action="store_true", help="record separate execve traces after timing")
    args = p.parse_args()
    if platform.system() != "Linux":
        p.error("this benchmark uses Linux Struo session logs and GNU ar")
    if args.pairs < 1 or bool(args.after) != bool(args.after_rev) or (args.ninja and not args.after):
        p.error("positive pair count and matching --after/--after-rev required")
    if output(["git", "rev-parse", "HEAD"], cwd=args.upstream) != REVISION or output(
        ["git", "status", "--porcelain"], cwd=args.upstream
    ):
        p.error("upstream must be a clean checkout of " + REVISION)
    destination = args.out.resolve()
    destination.mkdir(parents=True)
    bins = {"before": args.before.resolve()}
    if args.after:
        bins["after"] = args.after.resolve()
    if args.ninja:
        bins["ninja"] = args.ninja.resolve()
    deterministic_modes = {"after"} if args.after else set()
    if args.before_deterministic_archive:
        deterministic_modes.add("before")
    cc, cxx, ar = (Path(shutil.which(tool)) for tool in ("cc", "c++", "ar"))
    if "GNU ar" not in output([ar, "--version"]):
        p.error("archive checksum comparisons require deterministic GNU ar")
    with tempfile.TemporaryDirectory() as preflight:
        member = Path(preflight) / "member.o"
        run([cc, "-x", "c", "-c", "-", "-o", member], input=b"int member(void) { return 23; }\n", env={})
        digests = []
        for i in (1, 2):
            os.utime(member, (i, i))
            archive = Path(preflight) / f"{i}.a"
            run([ar, "crs", archive, member], env={})
            digests.append(sha(archive))
        if digests[0] != digests[1]:
            p.error("ar crs is not deterministic on this host")
    write_json(destination / "meta.json", {
        "fixture": "zlib-direct-sources-v1",
        "zlib_commit": REVISION, "paired_rounds": args.pairs, "host": platform.platform(),
        "logical_cpus": os.cpu_count(), "date_utc": time.strftime("%FT%TZ", time.gmtime()),
        "tracker_enabled": args.tracker, "trace_perturbs_timing": True,
        "deterministic_archive_modes": sorted(deterministic_modes),
        "binaries": {mode: {"sha256": sha(binary), "revision": rev} for (mode, binary), rev in zip(bins.items(), [args.before_rev, args.after_rev, output([bins["ninja"], "--version"]) if args.ninja else None])},
        "toolchain": {str(tool): output([tool, "--version"]) for tool in (cc, cxx, ar)},
    })
    rows = []
    with tempfile.TemporaryDirectory(prefix="struo-direct-c-") as root:
        root = Path(root)
        paths = {mode: (root / mode / "workspace", root / mode / "home") for mode in bins}
        last = {}
        def sample(mode, name, expected, profile=False):
            workspace, home = paths[mode]
            return build(bins[mode], workspace, home, destination / name, expected, cxx, args.tracker, native=mode == "ninja", profile=profile)

        for mode, (workspace, home) in paths.items():
            (home / "run").mkdir(parents=True, mode=0o700)
            setup(args.upstream, workspace, home, cc, cxx, ar, mode in deterministic_modes)
            last[mode] = sample(mode, f"{mode}-seed", "data error")
        original = (args.upstream / "zutil.c").read_text()
        if original.count('"data error"') != 1:
            raise RuntimeError("expected exactly one zError edit site")
        expected = "data error"
        for i in range(args.pairs):
            for scenario in ("no-op", "cpp-comment", "c-semantic"):
                if scenario == "c-semantic":
                    expected = f"data {i:05}"
                group = []
                order = list(bins)
                offset = i % len(order)
                for mode in order[offset:] + order[:offset]:
                    workspace, _ = paths[mode]
                    source_sha256 = None
                    if scenario == "cpp-comment":
                        with (workspace / ADAPTER).open("a") as edit:
                            edit.write(f"\n/* paired comment {i:05} */\n")
                        source_sha256 = sha(workspace / ADAPTER)
                    if scenario == "c-semantic":
                        (workspace / "zutil.c").write_text(original.replace('"data error"', f'"{expected}"'))
                        source_sha256 = sha(workspace / "zutil.c")
                    row = sample(mode, f"{i:02}-{scenario}-{mode}", expected)
                    assert row["compile_misses"] == (scenario != "no-op"), (scenario, mode, row)
                    archive_miss = scenario == "c-semantic" or (scenario == "cpp-comment" and mode not in deterministic_modes)
                    assert row["archive_misses"] == archive_miss, (scenario, mode, row)
                    changed = row["archive_sha256"] != last[mode]["archive_sha256"]
                    assert changed == (scenario == "c-semantic"), (scenario, mode, row)
                    assert row["cpp_object_sha256"] == last[mode]["cpp_object_sha256"], (scenario, mode, row)
                    group.append({"round": i, "scenario": scenario, "mode": mode, "source_sha256": source_sha256, **row})
                    last[mode] = row
                assert len({row["source_sha256"] for row in group}) == 1, group
                assert len({row["archive_sha256"] for row in group}) == 1, group
                rows.extend(group)
                write_json(destination / "samples.json", rows)
        if args.profile:
            for mode, (workspace, _) in paths.items():
                expected = f"data {args.pairs - 1:05}"
                for scenario in ("no-op", "cpp-comment", "c-semantic"):
                    if scenario == "cpp-comment":
                        with (workspace / ADAPTER).open("a") as edit:
                            edit.write("\n/* traced edit */\n")
                    if scenario == "c-semantic":
                        (workspace / "zutil.c").write_text(original.replace('"data error"', '"data trace"'))
                        expected = "data trace"
                    sample(mode, f"profile-{scenario}-{mode}", expected, profile=True)
    write_json(destination / "summary.json", {
        scenario: {mode: summary([row["seconds"] for row in rows if row["scenario"] == scenario and row["mode"] == mode]) for mode in bins}
        for scenario in ("no-op", "cpp-comment", "c-semantic")
    })


if __name__ == "__main__":
    main()
