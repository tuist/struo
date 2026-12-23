#!/usr/bin/env python3
"""Compare local no-ops and semantic edits on pinned Decimal with native Mix."""

import argparse
import hashlib
import io
import itertools
import json
import math
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tarfile
import tempfile
import time


REPO = "https://github.com/ericmj/decimal.git"
REVISION = "592d59ac4474933f91cdc3e8e037f137f7e008b0"
SOURCE = Path("lib/decimal.ex")
BEAM = Path("prod/lib/decimal/ebin/Elixir.Decimal.beam")
MANIFEST = '''mix_project(
    name = "decimal",
    srcs = ["lib/**/*.ex"],
    app_name = "decimal",
    mix_env = "prod",
)
'''


def run(argv, cwd, env, output, timed=False):
    with output.open("wb") as log:
        start = time.monotonic_ns()
        status = subprocess.run(argv, cwd=cwd, env=env, stdout=log, stderr=subprocess.STDOUT)
        elapsed = (time.monotonic_ns() - start) / 1e9
    if status.returncode:
        raise RuntimeError(f"{argv} failed, see {output}")
    return elapsed if timed else None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory for all evidence")
    parser.add_argument("--struo", action="append", required=True, metavar="NAME=BINARY")
    parser.add_argument("--hex-archives", required=True, type=Path, help="directory containing the Hex 2.7.0 archive")
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--trace", action="store_true", help="trace one additional semantic edit per arm (Linux only)")
    parser.add_argument("--explicit", action="store_true", help="use mix_project instead of native graph discovery")
    args = parser.parse_args()
    if args.trace and (os.uname().sysname != "Linux" or not shutil.which("strace")):
        parser.error("--trace requires Linux strace")
    output = args.output.resolve()
    output.mkdir(parents=True)
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    binaries = dict(item.split("=", 1) for item in args.struo)
    if any(not name.isidentifier() or name == "native" for name in binaries):
        parser.error("arm names must be identifiers other than native")
    binaries = {arm: Path(path).resolve(strict=True) for arm, path in binaries.items()}
    native = [shutil.which("mix"), "compile", "--no-deps-check"]
    commands = {"native": native, **{arm: [str(path), "--format", "json", "build"] + (["decimal"] if args.explicit else [])
                                      for arm, path in binaries.items()}}
    env = {key: os.environ[key] for key in ("PATH", "LANG", "LC_ALL") if key in os.environ}
    env.update(MIX_ENV="prod", HEX_OFFLINE="true", STRUO_CHANGE_TRACKER="0", STRUO_CACHE_PROVIDER="local")
    if not native[0] or not shutil.which("elixir"):
        parser.error("use mise exec to put Elixir and Mix on PATH")
    hex_archive = args.hex_archives.resolve() / "hex-2.7.0"
    if not hex_archive.is_file() and not hex_archive.is_dir():
        parser.error("--hex-archives must contain hex-2.7.0")

    with tempfile.TemporaryDirectory(prefix="struo-mix-pairs-") as temp:
        scratch = Path(temp)
        archives = scratch / "archives"
        archives.mkdir()
        if hex_archive.is_dir():
            shutil.copytree(hex_archive, archives / hex_archive.name)
            hex_files = sorted(p for p in hex_archive.rglob("*") if p.is_file())
        else:
            shutil.copy2(hex_archive, archives)
            hex_files = [hex_archive]
        template = scratch / "template"
        subprocess.run(["git", "clone", "--quiet", "--branch", "v2.3.0", "--depth", "1", REPO, template], check=True)
        observed = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=template, text=True).strip()
        if observed != REVISION:
            raise RuntimeError(f"Expected {REVISION}, got {observed}")
        original = (template / SOURCE).read_text()
        marker = "defmodule Decimal do\n"
        if original.count(marker) != 1:
            raise RuntimeError("Decimal module marker changed")
        version_home = scratch / "version-home"
        version_home.mkdir()
        version_env = {**env, "HOME": str(version_home), "MIX_ARCHIVES": str(archives)}
        (output / "meta.json").write_text(json.dumps({
            "project_revision": observed,
            "commands": {arm: ["mix" if arm == "native" else f"<STRUO:{arm}>", *argv[1:]]
                         for arm, argv in commands.items()},
            "binary_sha256": {arm: hashlib.file_digest(path.open("rb"), "sha256").hexdigest()
                              for arm, path in binaries.items()},
            "mix_version": subprocess.check_output([native[0], "--version"], env=version_env, text=True).strip(),
            "hex_sha256": {str(p.relative_to(hex_archive.parent)): hashlib.file_digest(p.open("rb"), "sha256").hexdigest()
                           for p in hex_files},
            "cache_provider": "local",
            "cpu_affinity": sorted(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else None,
            "logical_cpus": os.cpu_count(),
            "platform": [os.uname().sysname, os.uname().release, os.uname().machine],
            "rounds": args.rounds,
        }, indent=2) + "\n")
        if args.explicit:
            (output / "struo.star").write_text(MANIFEST)
        trees, environments = {}, {}
        for arm in commands:
            trees[arm] = shutil.copytree(template, scratch / arm)
            private = scratch / f"{arm}-env"
            home = private / "home"
            home.mkdir(parents=True)
            environments[arm] = {**env, "HOME": str(home), "MIX_ARCHIVES": str(archives)}
            for key in ("CACHE", "STATE", "CONFIG", "DATA", "RUNTIME"):
                directory = private / key.lower()
                directory.mkdir(mode=0o700)
                environments[arm][f"XDG_{key}_{'DIR' if key == 'RUNTIME' else 'HOME'}"] = str(directory)
            if args.explicit and arm in binaries:
                (trees[arm] / "struo.star").write_text(MANIFEST)

        def edit(arm, value):
            text = original.replace(marker, f"{marker}  def struo_bench_value, do: {value}\n", 1)
            (trees[arm] / SOURCE).write_text(text)
            return hashlib.sha256(text.encode()).hexdigest()

        with (output / "samples.jsonl").open("w") as samples:
            def trial(arm, scenario, index, value, digest, trace=False):
                tag = f"{scenario}-{index:02}-{arm}"
                argv = commands[arm]
                if trace:
                    argv = ["strace", "-f", "-e", "trace=execve", "-o", str(output / f"{tag}.exec"), *argv]
                elapsed = run(argv, trees[arm], environments[arm], output / f"{tag}.build.log", timed=not trace)
                root = trees[arm]
                target = "decimal" if args.explicit else "mix_application_prod"
                beam = (Path("_build") if arm == "native" else Path(".struo/out") / target / "mix") / BEAM
                if not (root / beam).is_file():
                    raise RuntimeError(f"missing production BEAM: {root / beam}")
                run(["elixir", "-e", "[beam, value] = System.argv(); "
                     "{:module, Decimal} = :code.load_abs(String.to_charlist(Path.rootname(beam))); "
                     "unless Decimal.struo_bench_value() == String.to_integer(value), do: raise(\"stale BEAM\")",
                     "--", str(root / beam), str(value)],
                    root, environments[arm], output / f"{tag}.check.log")
                if arm in binaries:
                    log_dir = (Path(environments[arm]["HOME"]) / "Library/Logs/Struo"
                               if os.uname().sysname == "Darwin" else
                               Path(environments[arm]["XDG_STATE_HOME"]) / "struo/logs")
                    logs = list(log_dir.glob("*.log"))
                    if len(logs) != 1:
                        raise RuntimeError(f"expected a single session log, got {logs}")
                    shutil.move(logs[0], output / f"{tag}.session.log")
                record = dict(arm=arm, scenario=scenario, round=index, seconds=elapsed, source_sha256=digest,
                              beam=str(beam), value=value,
                              beam_sha256=hashlib.file_digest((root / beam).open("rb"), "sha256").hexdigest())
                samples.write(json.dumps(record) + "\n")
                samples.flush()
                return record

            for arm in commands:
                trial(arm, "seed", 0, 1000, edit(arm, 1000))
            order = list(itertools.permutations(commands))
            timings = []
            for scenario in ("noop", "edit"):
                for index in range(args.rounds):
                    # Mix uses filesystem timestamps. Ensure an edit crosses a whole-second boundary
                    # even if previous build + behavior checks took less than one second.
                    if scenario == "edit":
                        time.sleep(1.05)
                    value = 1000 if scenario == "noop" else 1001 + index
                    for arm in order[index % len(order)]:
                        digest = edit(arm, value) if scenario == "edit" else hashlib.sha256((trees[arm] / SOURCE).read_bytes()).hexdigest()
                        timings.append(trial(arm, scenario, index, value, digest))
                    assert len({row["source_sha256"] for row in timings[-len(commands):]}) == 1
            if args.trace:
                time.sleep(1.05)
                value = 1001 + args.rounds
                for arm in commands:
                    trial(arm, "trace", 0, value, edit(arm, value), trace=True)

        summary = {}
        for scenario in ("noop", "edit"):
            summary[scenario] = {}
            for arm in commands:
                values = sorted(row["seconds"] for row in timings if row["arm"] == arm and row["scenario"] == scenario)
                summary[scenario][arm] = dict(n=len(values), median=statistics.median(values),
                                             exploratory_p95=values[math.ceil(0.95 * len(values)) - 1])
        (output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
        with tarfile.open(output / "raw.tar.gz", "w:gz") as archive:
            aliases = {str(path): f"<STRUO:{arm}>" for arm, path in binaries.items()}
            aliases.update({str(scratch): "<SCRATCH>", str(output): "<OUTPUT>", str(Path.home()): "<HOME>"})
            aliases.update({str(Path(path).resolve()): alias for path, alias in aliases.items()})
            for path in sorted(output.iterdir()):
                if path.suffix in {".log", ".exec"}:
                    data = path.read_bytes()
                    for old, new in sorted(aliases.items(), key=lambda pair: -len(pair[0])):
                        data = data.replace(os.fsencode(old), new.encode())
                    member = tarfile.TarInfo(path.name)
                    member.size = len(data)
                    archive.addfile(member, io.BytesIO(data))
                    path.unlink()
        print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
