#!/usr/bin/env python3
"""Compare how Cargo, Struo, and Bazel (rules_rust crate_universe) get from a
Cargo workspace to built crates, dependency resolution included.

Scenarios, each timed around the build command only:

  cold           empty local state; every tool resolves and downloads crates
  remote         a fresh checkout at another path with empty local state and
                 a shared cache seeded from a different checkout, reached
                 through a delay proxy
  remote-manifest  the same, after appending a comment to one member's
                 Cargo.toml, so manifests changed but dependencies did not

See README.md for the method. usage:

  run.py OUT --struo BIN [--projects tracing,regex] [--rounds 5]
         [--scenarios cold,remote,remote-manifest] [--rtt-ms 2] [--mbits 5000]
"""
import argparse
import hashlib
import json
import os
import platform
import shutil
import signal
import subprocess
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECTS = {
    "tracing": {
        "repository": "https://github.com/tokio-rs/tracing",
        "revision": "501518429e224776e5b1d93f00f857d2ffd581a4",
        "manifest_edit": "tracing-core/Cargo.toml",
        "check": None,
    },
    "regex": {
        "repository": "https://github.com/rust-lang/regex",
        "revision": "fde4946d4a3cb367338a21493ec91ec7106a12b4",
        "manifest_edit": "regex-syntax/Cargo.toml",
        "check": {
            "cargo": "target/debug/regex-cli",
            "struo": ".struo/out/cargo_regex_cli_bin_regex_cli/regex-cli",
            "bazel": "bazel-bin/regex-cli/regex-cli",
        },
    },
}
# cargo-ci sets CARGO_INCREMENTAL=0, as CI builds commonly do; Struo and Bazel
# keep no incremental compiler state.
COLD_TOOLS = ["cargo", "cargo-ci", "struo", "bazel-resolve", "bazel-locked"]
REMOTE_TOOLS = ["cargo-registry", "struo", "bazel-locked", "bazel-locked-repos"]
PORTS = {"bazel-remote": (19092, 29092), "s3": (18090, 28090)}
LOCAL_S3_CREDENTIAL = "benchmark"

parser = argparse.ArgumentParser()
parser.add_argument("out", type=Path)
parser.add_argument("--struo", type=Path, required=True)
parser.add_argument(
    "--struo-previous",
    type=Path,
    help="optional earlier Struo build, timed in the cold scenario as struo-previous",
)
parser.add_argument("--projects", default="tracing,regex")
parser.add_argument("--rounds", type=int, default=5)
parser.add_argument("--scenarios", default="cold,remote,remote-manifest")
parser.add_argument("--work", type=Path, default=Path("/home/user/bench/cr"))
parser.add_argument("--rust-bin", type=Path, default=Path.home() / ".rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin")
parser.add_argument("--bazelisk-bin", type=Path, default=Path.home() / ".local/share/mise/installs/github-bazelbuild-bazelisk/1.29.0")
parser.add_argument("--bazel-remote-bin", type=Path, default=Path.home() / ".local/share/mise/installs/github-buchgr-bazel-remote/2.6.2")
parser.add_argument("--node-bin", type=Path, default=Path.home() / ".local/share/mise/installs/node/26.10.0/bin")
parser.add_argument(
    "--versitygw",
    type=Path,
    default=Path("/home/user/bench/tools/vgw/versitygw_v1.12.0_Linux_x86_64/versitygw"),
)
parser.add_argument("--profile", default="same-region")
parser.add_argument("--rtt-ms", type=int, default=2)
parser.add_argument("--mbits", type=int, default=5000)
args = parser.parse_args()

PROXY = {"profile": args.profile, "rtt_ms": args.rtt_ms, "mbits": args.mbits}
args.out.mkdir(parents=True, exist_ok=False)
(args.out / "logs").mkdir()
projects = [p for p in args.projects.split(",") if p]
scenarios = [s for s in args.scenarios.split(",") if s]
work = args.work
base = work / "base"
bazel_shared = work / "bazel-shared"
active = work / "active"
state = work / "state"
stores = work / "stores"
samples_file = args.out / "samples.jsonl"
servers = {}


def wipe(path):
    if path.exists() or path.is_symlink():
        subprocess.run(["chmod", "-R", "u+w", str(path)], check=False)
        shutil.rmtree(path, ignore_errors=True)


def link_tree(source, destination):
    subprocess.run(["cp", "-al", str(source), str(destination)], check=True)


def env_for(role):
    env = {
        k: v
        for k, v in os.environ.items()
        if not k.startswith(("CARGO_", "RUST", "STRUO", "BAZEL", "MISE", "AWS"))
    }
    env.pop("CI", None)
    root = state / role
    for name in ("home", "cargo-home", "xdg-cache", "xdg-state", "xdg-config"):
        (root / name).mkdir(parents=True, exist_ok=True)
    env.update(
        HOME=str(root / "home"),
        PATH=f"{args.rust_bin}:{args.bazelisk_bin}:{args.bazel_remote_bin}:{args.node_bin}:/usr/local/bin:/usr/bin:/bin",
        CARGO_HOME=str(root / "cargo-home"),
        BAZELISK_HOME=str(bazel_shared / "bazelisk"),
        USE_BAZEL_VERSION="9.3.3",
        XDG_CACHE_HOME=str(root / "xdg-cache"),
        XDG_STATE_HOME=str(root / "xdg-state"),
        XDG_CONFIG_HOME=str(root / "xdg-config"),
        AWS_ACCESS_KEY_ID=LOCAL_S3_CREDENTIAL,
        AWS_SECRET_ACCESS_KEY=LOCAL_S3_CREDENTIAL,
    )
    return env


def bazel(role, *command):
    return [
        "bazelisk",
        f"--install_base={bazel_shared}/install",
        f"--output_base={state / role / 'bazel-output'}",
        *command,
    ]


def build_argv(tool, role, remote):
    if tool.startswith("cargo"):
        return ["cargo", "build", "--workspace", "--locked"]
    if tool == "struo":
        return [str(args.struo), "build", "cargo"]
    if tool == "struo-previous":
        return [str(args.struo_previous), "build", "cargo"]
    flags = [
        "--color=no",
        "--curses=no",
        f"--repository_cache={state / role / 'bazel-repos'}",
        f"--disk_cache={state / role / 'bazel-disk'}",
    ]
    if remote:
        flags += [f"--remote_cache=grpc://127.0.0.1:{PORTS['bazel-remote'][1]}", "--remote_instance_name=bench"]
    return bazel(role, "build", *flags, "//...")


def prepare(tool, project, checkout, role, keep_cargo_home=None, repos=None):
    """Fresh checkout and empty local state for one measured build."""
    stop_bazel()
    wipe(active)
    wipe(state / role)
    env = env_for(role)
    kind = "bazel" if tool.startswith("bazel") else "plain"
    shutil.copytree(base / project / kind, checkout, symlinks=True)
    if tool == "bazel-resolve":
        (checkout / "MODULE.bazel.lock").unlink()
    if tool.startswith("bazel"):
        # The Rust toolchain archives and rules_rust's own helper binaries are
        # not about this project; every Bazel run starts with them cached.
        # Hard links: the repository cache holds 2.4 GB of toolchain archives.
        link_tree(repos or bazel_shared / "toolchain-repos", state / role / "bazel-repos")
        shutil.copytree(bazel_shared / "tool-disk-cache", state / role / "bazel-disk")
    if keep_cargo_home:
        wipe(state / role / "cargo-home")
        shutil.copytree(keep_cargo_home, state / role / "cargo-home", symlinks=True)
    return env


def stop_bazel():
    if not active.exists():
        return
    for marker in active.glob("*/*/MODULE.bazel"):
        role = marker.parent.parent.name
        if (state / role / "bazel-output").exists():
            subprocess.run(bazel(role, "shutdown"), cwd=marker.parent, env=env_for(role), capture_output=True)


def write_struo_remote(role):
    config = state / role / "xdg-config/struo/config.toml"
    config.parent.mkdir(parents=True, exist_ok=True)
    config.write_text(
        '[infrastructures.bench]\nkind = "object_store"\nurl = "s3://bench/struo"\n'
        f'options = {{ endpoint = "http://127.0.0.1:{PORTS["s3"][1]}", region = "us-east-1", allow_http = "true" }}\n\n'
        '[infrastructure.cache]\nprovider = "bench"\n'
    )


def proxy_stats(name):
    entry = servers.get(name)
    if not entry:
        return None
    _, proxy, log = entry
    try:
        os.kill(proxy.pid, signal.SIGUSR1)
        time.sleep(0.05)
    except OSError:
        pass
    text = log.read_text().strip() if log.exists() else ""
    return json.loads(text) if text else {"connections": 0, "up": 0, "down": 0}


def struo_fetches(role):
    """Registry index responses and crate archives this build fetched, from its session log."""
    counts = {"fetch_response": 0, "download": 0}
    for log in (state / role / "xdg-state/struo/logs").glob("*.log"):
        for line in log.open():
            if '"completed cacheable declared graph action"' not in line:
                continue
            fields = json.loads(line)["fields"]
            kind = fields.get("identifier", "").split(":", 1)[0]
            if kind in counts and fields.get("cache") == "miss":
                counts[kind] += 1
    return counts


def downloaded_crates(tool, role):
    if tool.startswith("struo"):
        return struo_fetches(role)["download"]
    if tool.startswith("cargo"):
        return len(list((state / role / "cargo-home/registry/cache").glob("*/*.crate")))
    if tool.startswith("bazel"):
        external = state / role / "bazel-output/external"
        return len([p for p in external.glob("*crates__*") if p.is_dir()]) if external.exists() else 0
    return None


def check(tool, project, checkout):
    relative = (PROJECTS[project]["check"] or {}).get(tool.split("-")[0])
    if not relative:
        return None
    binary = checkout / relative
    result = subprocess.run([str(binary), "find", "match", "meta", "-p", "a+", "-y", "xaaay"], capture_output=True, text=True)
    # regex-cli also prints how long each phase took; hash only the results.
    stable = "".join(line + "\n" for line in result.stdout.splitlines() if "time:" not in line)
    return {"exit": result.returncode, "stdout_sha256": hashlib.sha256(stable.encode()).hexdigest()}


def timed(tool, project, scenario, label, checkout, env, role, remote=False):
    log = args.out / "logs" / f"{project}-{scenario}-{tool}-{label}.log"
    argv = build_argv(tool, role, remote)
    if tool.startswith("struo") and not remote:
        env = {**env, "STRUO_CACHE_PROVIDER": "local"}
    if tool == "cargo-ci":
        env = {**env, "CARGO_INCREMENTAL": "0"}
    server = ("s3" if tool == "struo" else "bazel-remote") if remote and not tool.startswith("cargo") else None
    before = proxy_stats(server) if server else None
    started_at = time.time()
    start = time.perf_counter()
    with open(log, "w") as out:
        code = subprocess.run(argv, cwd=checkout, env=env, stdout=out, stderr=subprocess.STDOUT).returncode
    seconds = time.perf_counter() - start
    after = proxy_stats(server) if server else None
    record = {
        "project": project,
        "tool": tool,
        "scenario": scenario,
        "label": label,
        "seconds": round(seconds, 4),
        "exit": code,
        "started_at": started_at,
        "checkout": str(checkout),
        "argv": argv,
        "downloaded_crates": downloaded_crates(tool, role),
        "struo_index_fetches": struo_fetches(role)["fetch_response"] if tool.startswith("struo") else None,
        "check": check(tool, project, checkout) if code == 0 else None,
    }
    if before and after:
        record["proxy_connections"] = after["connections"] - before["connections"]
        record["proxy_up_bytes"] = after["up"] - before["up"]
        record["proxy_down_bytes"] = after["down"] - before["down"]
    with samples_file.open("a") as handle:
        handle.write(json.dumps(record) + "\n")
    print(json.dumps({k: record[k] for k in ("project", "tool", "scenario", "label", "seconds", "exit", "downloaded_crates")}), flush=True)
    sessions = state / role / "xdg-state/struo/logs"
    if tool.startswith("struo") and sessions.exists():
        shutil.copytree(sessions, args.out / "logs" / f"{tool}-sessions-{project}-{scenario}-{label}")
        shutil.rmtree(sessions)
    if code:
        raise SystemExit(f"{project} {tool} {scenario} {label} failed; see {log}")
    return record


def start_server(name):
    store = stores / name
    wipe(store)
    store.mkdir(parents=True)
    log = args.out / "logs" / f"server-{name}.log"
    proxy_log = args.out / "logs" / f"proxy-{name}.json"
    upstream, listen = PORTS[name]
    env = env_for("server")
    if name == "bazel-remote":
        argv = ["bazel-remote", "--dir", str(store), "--max_size", "20", "--grpc_address", f"127.0.0.1:{upstream}", "--http_address", "127.0.0.1:18080"]
    else:
        (store / "bench").mkdir()
        env.update(ROOT_ACCESS_KEY=LOCAL_S3_CREDENTIAL, ROOT_SECRET_KEY=LOCAL_S3_CREDENTIAL)
        argv = [str(args.versitygw), "--port", f"127.0.0.1:{upstream}", "--keep-alive", "--quiet", "posix", str(store)]
    out = open(log, "a")
    server = subprocess.Popen(argv, env=env, stdout=out, stderr=subprocess.STDOUT, start_new_session=True)
    proxy = subprocess.Popen(
        [str(args.node_bin / "node"), str(HERE.parent / "head-start/rust-analyzer/tcp-delay.mjs"), str(listen), f"127.0.0.1:{upstream}", str(args.rtt_ms), str(args.mbits), str(proxy_log)],
        stdout=out,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    )
    time.sleep(2)
    servers[name] = (server, proxy, proxy_log)


def stop_servers():
    for name, (server, proxy, _) in list(servers.items()):
        for process in (proxy, server):
            try:
                os.killpg(process.pid, signal.SIGTERM)
                process.wait(timeout=30)
            except OSError:
                pass
        servers.pop(name)
        wipe(stores / name)


def version(argv, cwd=None):
    result = subprocess.run(argv, env=env_for("version"), capture_output=True, text=True, cwd=cwd)
    lines = (result.stdout or result.stderr).strip().splitlines()
    return lines[0] if lines else ""


def rotate(items, offset):
    offset %= len(items)
    return items[offset:] + items[:offset]


def edit_manifest(project, checkout, index):
    with (checkout / PROJECTS[project]["manifest_edit"]).open("a") as handle:
        handle.write(f"\n# cargo-resolution benchmark edit {index}\n")


def seed(project):
    """One untimed build per shared cache from a checkout at another path."""
    seed_dir = active / "seed" / project
    env = prepare("struo", project, seed_dir, "seed")
    write_struo_remote("seed")
    timed("struo", project, "remote-seed", "seed", seed_dir, env, "seed", remote=True)
    cargo_home = work / "seed-cargo-home"
    wipe(cargo_home)
    env = prepare("cargo-registry", project, seed_dir, "seed")
    timed("cargo-registry", project, "remote-seed", "seed", seed_dir, env, "seed")
    shutil.copytree(state / "seed" / "cargo-home", cargo_home, symlinks=True)
    env = prepare("bazel-locked", project, seed_dir, "seed")
    timed("bazel-locked", project, "remote-seed", "seed", seed_dir, env, "seed", remote=True)
    repos = work / "seed-bazel-repos"
    wipe(repos)
    link_tree(state / "seed" / "bazel-repos", repos)
    stop_bazel()
    return cargo_home, repos


def remote_round(tool, project, scenario, label, cargo_home, repos):
    run_dir = active / "run" / project
    env = prepare(
        tool,
        project,
        run_dir,
        "run",
        keep_cargo_home=cargo_home if tool == "cargo-registry" else None,
        repos=repos if tool == "bazel-locked-repos" else None,
    )
    if tool == "struo":
        write_struo_remote("run")
    if scenario == "remote-manifest":
        edit_manifest(project, run_dir, label)
    timed(tool, project, scenario, label, run_dir, env, "run", remote=not tool.startswith("cargo"))


meta = {
    "date_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    "projects": {p: {k: PROJECTS[p][k] for k in ("repository", "revision", "manifest_edit")} for p in projects},
    "struo": {
        "binary_sha256": hashlib.sha256(args.struo.read_bytes()).hexdigest(),
        "source_revision": os.environ.get("STRUO_SOURCE_REVISION", ""),
        "build_origin": os.environ.get("STRUO_BUILD_ORIGIN", ""),
        "version": version([str(args.struo), "--version"]),
    },
    "struo_previous": {
        "binary_sha256": hashlib.sha256(args.struo_previous.read_bytes()).hexdigest(),
        "source_revision": os.environ.get("STRUO_PREVIOUS_SOURCE_REVISION", ""),
        "build_origin": os.environ.get("STRUO_PREVIOUS_BUILD_ORIGIN", ""),
    }
    if args.struo_previous
    else None,
    "versions": {
        "rustc": version(["rustc", "--version"]),
        "cargo": version(["cargo", "--version"]),
        "bazel": "9.3.3 (bazelisk 1.29.0)",
        "rules_rust": "0.75.0",
        "bazel_remote": version(["bazel-remote", "--version"]),
        "versitygw": version([str(args.versitygw), "--version"]),
        "node": version(["node", "--version"]),
    },
    "host": {
        "os": platform.platform(),
        "cpu": next((l.split(":", 1)[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name")), ""),
        "cpus": os.cpu_count(),
        "memory_bytes": int(open("/proc/meminfo").read().split()[1]) * 1024,
    },
    "parameters": {"rounds": args.rounds, "scenarios": scenarios, "proxy": PROXY},
}
(args.out / "meta.json").write_text(json.dumps(meta, indent=2) + "\n")

try:
    for project in projects:
        if "cold" in scenarios:
            for index in range(args.rounds):
                cold_tools = COLD_TOOLS + (["struo-previous"] if args.struo_previous else [])
                for tool in rotate(cold_tools, index):
                    run_dir = active / "run" / project
                    env = prepare(tool, project, run_dir, "run")
                    timed(tool, project, "cold", f"r{index}", run_dir, env, "run")
        remote_scenarios = [s for s in ("remote", "remote-manifest") if s in scenarios]
        if remote_scenarios:
            start_server("s3")
            start_server("bazel-remote")
            cargo_home, repos = seed(project)
            for scenario in remote_scenarios:
                for index in range(args.rounds):
                    for tool in rotate(REMOTE_TOOLS, index):
                        remote_round(tool, project, scenario, f"r{index}", cargo_home, repos)
            stop_bazel()
            stop_servers()
            wipe(cargo_home)
            wipe(repos)
finally:
    stop_bazel()
    stop_servers()
    wipe(active)
    wipe(state)
