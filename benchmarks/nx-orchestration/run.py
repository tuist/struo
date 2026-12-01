#!/usr/bin/env python3
"""Compare Struo binaries and native Nx on independent live checkouts."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import time


HERE = Path(__file__).resolve().parent
BUILD = ["build", "app__build"]
PROJECTS = 40


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")


def fixture(root):
    root.mkdir()
    shutil.copy(HERE / "package.json", root)
    shutil.copy(HERE / "package-lock.json", root)
    write_json(root / "nx.json", {"defaultBase": "main"})
    (root / ".gitignore").write_text("/node_modules/\n/.nx/\n/.struo/\n/dist/\n")
    for project in ["app", *(f"lib{i:02d}" for i in range(PROJECTS))]:
        directory = root / "projects" / project
        directory.mkdir(parents=True)
        targets = {
            task: {
                "executor": "nx:run-commands",
                "cache": True,
                "outputs": [f"{{workspaceRoot}}/dist/{project}/{task}.txt"],
                "options": {
                    "command": (
                        f"mkdir -p dist/{project} && "
                        f"cat projects/{project}/value.txt > dist/{project}/{task}.txt"
                    ),
                },
            }
            for task in ("build", "test", "lint", "lint-ci", "generate", "package")
        }
        if project == "app":
            targets["build"]["dependsOn"] = ["lib00:build"]
            targets["build"]["inputs"] = ["default", {"dependentTasksOutputFiles": "**/build.txt"}]
            targets["build"]["options"]["command"] = (
                "mkdir -p dist/app && cat dist/lib00/build.txt > dist/app/build.txt"
            )
        write_json(directory / "project.json", {
            "name": project,
            "projectType": "application" if project == "app" else "library",
            "targets": targets,
        })
        (directory / "value.txt").write_text("0\n")


def execute(argv, root, env, logfile):
    with logfile.open("wb") as log:
        start = time.perf_counter_ns()
        result = subprocess.run(argv, cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT)
        seconds = (time.perf_counter_ns() - start) / 1e9
    if result.returncode:
        raise RuntimeError(f"{argv} exited {result.returncode}; see {logfile}")
    return seconds


def metrics(samples):
    return {
        "median_s": statistics.median(samples),
        "exploratory_p95_s": sorted(samples)[math.ceil(len(samples) * .95) - 1],
        "max_s": max(samples),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True, type=Path)
    parser.add_argument("--candidate", type=Path)
    parser.add_argument("--candidate-node-compile-cache", action="store_true",
                        help="Enable Node's module compile cache for candidate build invocations only")
    parser.add_argument("--native", action="store_true", help="Include native Nx task execution with its local cache")
    parser.add_argument("--watched", action="store_true", help="Enable both Struo's change tracker and the Nx daemon")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--pairs", type=int, default=20)
    parser.add_argument("--trace", action="store_true", help="Trace an extra semantic edit; exclude it from timings")
    args = parser.parse_args()
    if args.pairs < 1 or (args.pairs < 2 and args.candidate):
        parser.error("provide at least two pairs for a comparison")
    if args.candidate_node_compile_cache and (not args.candidate or args.watched):
        parser.error("--candidate-node-compile-cache requires a daemonless --candidate")
    node = subprocess.check_output(["node", "--version"], text=True).strip()
    npm = subprocess.check_output(["npm", "--version"], text=True).strip()
    if (node, npm) != ("v26.10.0", "11.19.1"):
        parser.error(f"expected Node v26.10.0 and npm 11.19.1, got {node} / {npm}")
    output = args.output.resolve()
    output.mkdir(parents=True)
    raw = output / "raw"
    raw.mkdir()
    binaries = {name: path.resolve() for name, path in vars(args).items()
                if name in ("baseline", "candidate") and path}
    digests = {name: hashlib.file_digest(path.open("rb"), "sha256").hexdigest()
               for name, path in binaries.items()}
    if args.candidate_node_compile_cache and digests["baseline"] != digests["candidate"]:
        parser.error("--candidate-node-compile-cache requires identical binaries")
    settings = {
        "CI": "1",
        "NX_NO_CLOUD": "true", "NX_TUI": "false", "NO_COLOR": "1",
        "NX_CACHE_DIRECTORY": ".nx/cache", "NX_WORKSPACE_DATA_DIRECTORY": ".nx/workspace-data",
        "STRUO_CACHE_PROVIDER": "local",
        "STRUO_ANALYSIS_MEMO": "1", "STRUO_TARGET_OUTCOMES": "1", "STRUO_LOG": "debug",
    }
    names = list(binaries) + (["native"] if args.native else [])
    environments = {name: {**settings,
                           "NX_DAEMON": "true" if args.watched and name == "native" else "false",
                           "STRUO_CHANGE_TRACKER": "1" if args.watched and name != "native" else "0"}
                    for name in names}
    compile_cache = {"NODE_COMPILE_CACHE": str(output / "candidate-node-compile-cache")} if args.candidate_node_compile_cache else {}
    write_json(output / "meta.json", {
        "binaries": {name: {"sha256": digests[name],
                            "version": subprocess.check_output([path, "--version"], text=True).strip()}
                     for name, path in binaries.items()},
        "fixture_projects": PROJECTS + 1, "node": node, "npm": npm,
        "nx": json.loads((HERE / "package-lock.json").read_text())["packages"]["node_modules/nx"]["version"],
        "pairs": args.pairs, "cpu_count": os.cpu_count(), "system": list(os.uname()),
        "environments": {name: env | (compile_cache if name == "candidate" else {})
                         for name, env in environments.items()},
    })
    workspaces = output / "workspaces"
    workspaces.mkdir()
    envs = {}
    for name in names:
        root = workspaces / name
        fixture(root)
        for directory in ("cache", "data", "state"):
            (workspaces / f"{name}-{directory}").mkdir()
        env = {
            **{key: os.environ[key] for key in ("PATH", "HOME", "TMPDIR") if key in os.environ},
            **environments[name],
            "XDG_CACHE_HOME": str(workspaces / f"{name}-cache"),
            "XDG_DATA_HOME": str(workspaces / f"{name}-data"),
            "XDG_STATE_HOME": str(workspaces / f"{name}-state"),
        }
        envs[name] = env
        execute(["npm", "ci", "--ignore-scripts", "--no-audit", "--no-fund"], root, env, raw / f"{name}-install.log")

    def run(name, phase, edit, trace=False):
        root = workspaces / name
        sessions = workspaces / f"{name}-state" / "struo" / "logs"
        previous_sessions = set(sessions.glob("*.log"))
        daemon_log = root / ".nx/workspace-data/d/daemon.log"
        daemon_offset = daemon_log.stat().st_size if daemon_log.exists() else 0
        if phase != "noop":
            (root / "projects/lib00/value.txt").write_text(f"{edit}\n")
        argv = (["node_modules/.bin/nx", "run", "app:build", "--parallel=1", "--outputStyle=static"]
                if name == "native" else [binaries[name], "--format", "json", *BUILD])
        label = f"{name}-{phase}-{edit:02d}"
        if trace:
            events = "execve,openat" if name == "candidate" and compile_cache else "execve"
            argv = ["strace", "-f", "-s", "512", "-e", f"trace={events}", "-o", raw / f"{label}.execve", *argv]
        logfile = raw / f"{label}.log"
        env = envs[name] | compile_cache if name == "candidate" else envs[name]
        seconds = execute(argv, root, env, logfile)
        log = logfile.read_text()
        cache_path = "tasks"
        watcher_observed = False
        if name == "native":
            kept = "[existing outputs match the cache, left as is]"
            kept_count = 0
            for task in ("lib00:build", "app:build"):
                prefix = f"> nx run {task}"
                statuses = [line.removeprefix(prefix).strip() for line in log.splitlines()
                            if line == prefix or line.startswith(prefix + " ")]
                allowed = {"[local cache]", kept} if args.watched else {"[local cache]"}
                if len(statuses) != 1 or statuses[0] not in (allowed if phase == "noop" else {""}):
                    raise RuntimeError(f"{label}: unexpected {task} native cache status; see {logfile}")
                kept_count += statuses[0] == kept
            if kept_count:
                cache_path = "existing outputs" if kept_count == 2 else "mixed existing outputs and cache restore"
            if args.watched and daemon_log.exists():
                with daemon_log.open("rb") as daemon:
                    daemon.seek(daemon_offset)
                    daemon_slice = daemon.read()
                (raw / f"{label}.daemon.log").write_bytes(daemon_slice)
                watcher_observed = b"Handled json message REQUEST_PROJECT_GRAPH." in daemon_slice
        else:
            expected = "hit" if phase == "noop" else "miss"
            if json.loads(log)["cache"] != expected:
                raise RuntimeError(f"{label}: unexpected Struo root cache status; see {logfile}")
            build_sessions = []
            for session in set(sessions.glob("*.log")) - previous_sessions:
                with session.open() as stream:
                    for line in stream:
                        if not line.endswith("\n"):
                            break
                        fields = json.loads(line)["fields"]
                        if fields.get("message") == "session started":
                            if fields.get("command") == "build":
                                build_sessions.append(session)
                            break
            if len(build_sessions) != 1:
                raise RuntimeError(f"{label}: expected one build session in {sessions}")
            session = build_sessions[0]
            events = [json.loads(line)["fields"] for line in session.read_text().splitlines()]
            actions = {}
            receipt = False
            for fields in events:
                if fields.get("message") == "completed cacheable declared graph action":
                    actions[fields["identifier"]] = fields["cache"]
                if fields.get("message") == "reused unchanged build receipt" and fields.get("target") == "app__build":
                    receipt = True
                if fields.get("message") == "reused the derived graph":
                    watcher_observed = True
            if args.watched and phase == "noop" and receipt and not actions:
                cache_path = "verified receipt"
                watcher_observed = True
            else:
                for task in ("lib00__build", "app__build"):
                    if actions.get(f"{task}:nx-run-commands") != expected:
                        raise RuntimeError(f"{label}: unexpected {task} action cache status; see {session}")
        for project in ("lib00", "app"):
            actual = (root / f"dist/{project}/build.txt").read_text()
            if actual != f"{edit}\n":
                raise RuntimeError(f"{label}: stale {project} output: {actual!r}")
        return {"variant": name, "phase": phase, "edit": edit, "seconds": seconds,
                "cache_path": cache_path, "watcher_observed": watcher_observed}

    samples = []
    for name in names:
        samples.append(run(name, "seed", 0))
    if compile_cache:
        files = {str(path): path.stat().st_size for path in Path(compile_cache["NODE_COMPILE_CACHE"]).rglob("*")
                 if path.is_file() and path.stat().st_size}
        if not files:
            raise RuntimeError("the candidate seed did not populate Node's compile cache")
        write_json(raw / "candidate-node-compile-cache.json", {
            "seed_files": len(files), "seed_bytes": sum(files.values()),
        })
    for edit in range(1, args.pairs + 1):
        offset = (edit - 1) % len(names)
        order = names[offset:] + names[:offset]
        for name in order:
            samples.append(run(name, "edit", edit))
        for name in order[::-1]:
            samples.append(run(name, "noop", edit))
        write_json(output / "samples.json", samples)
    if args.trace:
        for name in names:
            run(name, "trace", args.pairs + 1, trace=True)
    if compile_cache and args.trace:
        run("candidate", "noop", args.pairs + 1, trace=True)
        for phase in ("trace", "noop"):
            trace = (raw / f"candidate-{phase}-{args.pairs + 1:02d}.execve").read_text()
            if not any(f'"{path}", O_RDONLY' in line and " = -1 " not in line
                       for line in trace.splitlines() if "openat(" in line and " = " in line
                       for path in files):
                raise RuntimeError(f"candidate {phase} did not open any seeded compile-cache entries")
    for name in names:
        logs = workspaces / f"{name}-state" / "struo" / "logs"
        if logs.exists():
            shutil.copytree(logs, raw / f"{name}-sessions")
    if args.watched:
        unverified = [f"{row['variant']}-{row['phase']}-{row['edit']:02d}" for row in samples
                      if row["phase"] != "seed" and not row["watcher_observed"]]
        if unverified:
            raise RuntimeError(f"watcher use unverified for {', '.join(unverified)}; see {raw}")
    write_json(output / "summary.json", {
        name: {phase: metrics([row["seconds"] for row in samples
                               if row["phase"] == phase and row["variant"] == name])
               for phase in ("edit", "noop")}
        for name in names
    })


if __name__ == "__main__":
    main()
