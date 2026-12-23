"""Profile orchestration outside the Kotlin compiler; traced runs are not timings.

Uses the same pinned project, manifest and dependencies as startup.py. Keeps
untraced controls separate from process-only and filesystem syscall probes.
"""

import argparse
from datetime import datetime, timezone
import gzip
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time
import urllib.request

import startup


def version_probes(results, env, cwd):
    rows = []
    tools = ["kotlinc", "java", "javac"]
    for round_number in range(5):
        offset = round_number % len(tools)
        for tool in tools[offset:] + tools[:offset]:
            argv = [shutil.which(tool), "-version"]
            started = time.perf_counter()
            subprocess.run(argv, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=True)
            rows.append({"round": round_number + 1, "argv": argv, "seconds": time.perf_counter() - started})
    report = {
        "date": datetime.now(timezone.utc).isoformat(),
        "method": "Five untraced standalone -version invocations per tool, rotating order, same installed tools and isolated HOME/XDG settings as profile.py. Not an in-build causal attribution.",
        "samples": rows,
        "median_seconds": {tool: statistics.median(row["seconds"] for row in rows if Path(row["argv"][0]).name == tool) for tool in tools},
    }
    (results / "version-probes.json").write_text(json.dumps(report, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--results", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=5)
    args = parser.parse_args()
    assert args.samples > 0
    binary = args.binary.resolve()
    results = args.results.resolve()
    results.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(__file__, results / "profile.py")
    shutil.copyfile(Path(__file__).with_name("startup.py"), results / "startup.py")
    meta = {"date": datetime.now(timezone.utc).isoformat(), "binary": str(binary), "sha256": startup.digest(binary), "revision": startup.REVISION, "samples": args.samples, "change_tracker": False, "trace_warning": "strace perturbs duration; traced runs establish process identities and syscall counts only"}
    (results / "meta.json").write_text(json.dumps(meta, indent=2) + "\n")
    rows = []
    with tempfile.TemporaryDirectory(prefix="struo-kotlin-profile-") as temporary:
        root = Path(temporary)
        work = root / "work"
        subprocess.run(["git", "clone", "--quiet", "--depth", "1", "--branch", "v6.1.0", startup.REPOSITORY, str(work)], check=True)
        assert startup.output(["git", "-C", str(work), "rev-parse", "HEAD"]) == startup.REVISION
        (work / "libs").mkdir()
        for artifact, expected in startup.ARTIFACTS:
            path = work / "libs" / artifact.rsplit("/", 1)[1]
            with urllib.request.urlopen("https://repo.maven.apache.org/maven2/" + artifact, timeout=60) as response, path.open("wb") as stream:
                shutil.copyfileobj(response, stream, 65536)
            assert startup.digest(path) == expected
        manifest = 'local_execution_state(enabled = True, max_size = "512MiB")\n\n' + startup.MANIFEST
        (work / "struo.star").write_text(manifest)
        (results / "struo.star").write_text(manifest)
        home = root / "home"
        env = dict(os.environ, HOME=str(home), XDG_CACHE_HOME=str(home / "cache"), XDG_CONFIG_HOME=str(home / "config"), XDG_STATE_HOME=str(home / "state"), STRUO_CHANGE_TRACKER="0", STRUO_CACHE_PROVIDER="local")
        baseline = (work / startup.EDIT).read_text()

        def run(label, number=None, trace=None):
            if number is not None:
                (work / startup.EDIT).write_text(baseline.replace("    return castNull()", f"    return if (kClass == Int::class) {number} as T else castNull()"))
            argv = [str(binary), "--format", "json", "build", "library"]
            if trace:
                argv = ["strace", "-f", "-ttt", "-T", "-s", "192", "-yy", "-e", "trace=" + trace, "-o", str(results / (label + ".trace"))] + argv
            started = time.perf_counter()
            with (results / (label + ".log")).open("w") as stream:
                subprocess.run(argv, cwd=work, env=env, stdout=stream, stderr=subprocess.STDOUT, check=True)
            seconds = time.perf_counter() - started
            session = sorted((home / "state/struo/logs").glob("*.log"))[-1]
            shutil.copyfile(session, results / (label + ".session.jsonl"))
            if number is not None:
                jar = work / ".struo/out/library/library.jar"
                stdlib = Path(shutil.which("kotlinc")).parents[1] / "lib/kotlin-stdlib.jar"
                assert startup.output(["java", "-cp", str(root / "probe") + ":" + str(jar) + ":" + str(stdlib), "Probe"]) == str(number)
            rows.append({"label": label, "seconds": seconds, "traced": trace is not None})
            print(label, seconds, flush=True)

        run("seed")
        probe = root / "Probe.java"
        probe.write_text(startup.PROBE)
        stdlib = Path(shutil.which("kotlinc")).parents[1] / "lib/kotlin-stdlib.jar"
        subprocess.run(["javac", "--release", "11", "-cp", str(work / ".struo/out/library/library.jar") + ":" + str(stdlib), "-d", str(root / "probe"), str(probe)], check=True)
        run("noop-1")
        run("noop-2")
        for number in range(1, args.samples + 1):
            run(f"edit-{number}", number)
        run("process", args.samples + 1, "process")
        run("filesystem", args.samples + 2, "process,newfstatat,statx,getdents64")
        version_probes(results, env, work)
        counts = {}
        for directory in sorted((work / ".struo/out/library/incremental/support").iterdir()):
            paths = [directory] if directory.is_file() else [directory] + list(directory.rglob("*"))
            files = [path for path in paths if path.is_file()]
            counts[directory.name] = {"files": len(files), "directories": sum(path.is_dir() for path in paths), "bytes": sum(path.stat().st_size for path in files)}
        (results / "support-trees.json").write_text(json.dumps(counts, indent=2) + "\n")
    (results / "timings.json").write_text(json.dumps(rows, indent=2) + "\n")
    for path in results.glob("*.trace"):
        with path.open("rb") as source, gzip.open(str(path) + ".gz", "wb") as destination:
            shutil.copyfileobj(source, destination)
        path.unlink()


if __name__ == "__main__":
    main()
