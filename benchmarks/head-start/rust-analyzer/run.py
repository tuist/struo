#!/usr/bin/env python3
"""Build rust-analyzer with Cargo, Cargo (no-inc), sccache, Bazel, Buck2 and Struo.

Scenarios, each timed end to end around the build command only:

  cold         no build outputs, local caches or daemons; dependencies fetched
  incremental  a built checkout with each tool's own state, then successive
               public-API edits alternating between a leaf and a core crate
  remote       a fresh checkout at a different path, HOME and CARGO_HOME from
               the seed build, with empty local state behind a delay proxy
  remote-leaf  same fresh cross-checkout restore, plus a fresh uncached edit
               in the leaf crate (rust-analyzer)

See README.md for the method. usage:

  run.py OUT --struo BIN [--rounds 5]
         [--scenarios cold,remote,remote-leaf,incremental]
         [--tools cargo,cargo-ci,sccache,bazel,buck2,struo,struo-stateful]
         [--profile same-region] [--rtt-ms 2] [--mbits 5000]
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
REVISION = "271bcc0ad9d89541511fbd9288e8a613b53bafc5"
REPOSITORY = "https://github.com/rust-lang/rust-analyzer"
STRUO_TARGET = "cargo_rust_analyzer_bin_rust_analyzer"
EDITS = {"leaf": "crates/rust-analyzer/src/lib.rs", "core": "crates/stdx/src/lib.rs"}
# A core edit rebuilds most of the workspace. Buck2 and Subrosa retain
# superseded outputs/incremental state on disk, which exceeds the orb's free
# space across 5 core edits, so both run leaf edits only.
EDIT_KINDS = {"buck2": ["leaf"], "subrosa": ["leaf"]}
ALL_TOOLS = ["cargo", "cargo-ci", "sccache", "bazel", "buck2", "subrosa", "subrosa-ci", "struo", "struo-stateful"]
REMOTE_TOOLS = ["sccache", "bazel", "buck2", "struo"]
WORKTREE_TOOLS = ["cargo", "subrosa", "struo"]
INCREMENTAL_EXCLUDED = {"cargo-ci", "subrosa-ci"}
PORTS = {"bazel-remote": (19092, 29092), "redis": (16379, 26379), "s3": (18090, 28090)}
# Struo's http_cache provider, including `struo cache serve`, cannot store the
# immutable action results Cargo builds publish; object storage can.
SERVER_FOR = {"bazel": "bazel-remote", "buck2": "bazel-remote", "sccache": "redis", "struo": "s3"}
LOCAL_S3_CREDENTIAL = "benchmark"

parser = argparse.ArgumentParser()
parser.add_argument("out", type=Path)
parser.add_argument("--struo", type=Path, required=True)
parser.add_argument("--rounds", type=int, default=5)
parser.add_argument("--scenarios", default="cold,remote,remote-leaf,worktree,incremental")
parser.add_argument("--tools", default=",".join(ALL_TOOLS))
parser.add_argument("--work", type=Path, default=Path("/home/user/bench/work"))
parser.add_argument("--stores", type=Path, default=Path("/workspace/amp/bench/remote"))
parser.add_argument("--cargo-home", type=Path, default=Path("/home/user/bench/cargo-home"))
parser.add_argument("--rust-bin", type=Path, default=Path("/home/user/bench/rust/bin"))
parser.add_argument("--tool-bin", type=Path, default=Path("/home/user/bench/bin"))
parser.add_argument("--bazel-state", type=Path, default=Path("/workspace/amp/bench"))
parser.add_argument("--subrosa-fetched", type=Path, default=Path("/home/user/bench/subrosa-fetched"))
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
tools = [t for t in args.tools.split(",") if t]
scenarios = [s for s in args.scenarios.split(",") if s]
work = args.work
active_dir = work / "active"
run_dir = active_dir / "run" / "rust-analyzer"
seed_dir = active_dir / "seed" / "rust-analyzer"
seed_cargo_home = work / "seed-cargo-home"
state = work / "state"
samples_file = args.out / "samples.jsonl"
validation_file = args.out / "validation.jsonl"
servers = {}
host_rustup_home = os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup"))


def base_env(role="run", ensure_dirs=False):
    env = {
        k: v
        for k, v in os.environ.items()
        if not k.startswith(("CARGO_", "RUST", "SCCACHE", "STRUO", "BAZEL", "BUCK", "SUBROSA"))
    }
    env.pop("CI", None)
    home_dir = state / f"{role}-home"
    if ensure_dirs:
        home_dir.mkdir(parents=True, exist_ok=True)
    cargo_home = seed_cargo_home if role == "seed" else args.cargo_home
    env.update(
        HOME=str(home_dir),
        RUSTUP_HOME=host_rustup_home,
        PATH=f"{args.rust_bin}:{args.tool_bin}:{os.environ['PATH']}",
        CARGO_HOME=str(cargo_home),
        BAZELISK_HOME=str(args.bazel_state / "bazelisk"),
        USE_BAZEL_VERSION="9.3.3",
        XDG_CACHE_HOME=str(state / f"{role}-xdg-cache"),
        XDG_STATE_HOME=str(state / f"{role}-xdg-state"),
        XDG_CONFIG_HOME=str(state / f"{role}-xdg-config"),
        SCCACHE_DIR=str(state / f"{role}-sccache"),
        SCCACHE_CACHE_SIZE="20G",
        SUBROSA_STORE=str(state / f"{role}-subrosa-store"),
        AWS_ACCESS_KEY_ID=LOCAL_S3_CREDENTIAL,
        AWS_SECRET_ACCESS_KEY=LOCAL_S3_CREDENTIAL,
    )
    return env


def wipe(path):
    for attempt in range(5):
        if not path.exists():
            return
        subprocess.run(["chmod", "-R", "u+w", str(path)], check=False)
        try:
            shutil.rmtree(path)
            return
        except FileNotFoundError:
            if not path.exists():
                return
            time.sleep(0.2 * (attempt + 1))
        except OSError:
            if attempt == 4:
                raise
            time.sleep(0.5 * (attempt + 1))


def sh(argv, cwd=None, env=None, log=None, check=True):
    with open(log or os.devnull, "a") as out:
        result = subprocess.run(
            argv, cwd=cwd, env=env or base_env(), stdout=out, stderr=subprocess.STDOUT
        )
    if check and result.returncode:
        raise SystemExit(f"{argv} failed with {result.returncode}; see {log}")
    return result.returncode


def bazel(role, *command):
    return [
        "bazelisk",
        f"--install_base={args.bazel_state}/bazel-install",
        f"--output_base={state}/{role}-bazel-output",
        *command,
    ]


def build_argv(tool, remote, role="run"):
    if tool in ("cargo", "cargo-ci", "sccache"):
        return ["cargo", "build", "--locked", "-p", "rust-analyzer", "--bin", "rust-analyzer"]
    if tool in ("subrosa", "subrosa-ci"):
        return ["sr", "build", "--locked", "-p", "rust-analyzer", "--kind", "bin"]
    if tool == "bazel":
        flags = ["--color=no", "--curses=no", f"--repository_cache={args.bazel_state}/bazel-repos"]
        if remote:
            flags += [
                f"--remote_cache=grpc://127.0.0.1:{PORTS['bazel-remote'][1]}",
                "--remote_instance_name=bazel",
            ]
        return bazel(role, "build", *flags, "//:rust-analyzer")
    if tool == "buck2":
        return ["buck2", "build", "//:rust-analyzer", "--console", "simple"]
    return [str(args.struo), "build", STRUO_TARGET]


def tool_env(tool, remote, role="run"):
    env = base_env(role)
    if tool == "cargo-ci":
        env["CARGO_INCREMENTAL"] = "0"
    if tool == "subrosa-ci":
        env["CI"] = "true"
    if tool == "sccache":
        env.update(RUSTC_WRAPPER="sccache", CARGO_INCREMENTAL="0")
        if remote:
            env["SCCACHE_REDIS_ENDPOINT"] = f"redis://127.0.0.1:{PORTS['redis'][1]}"
    if tool in ("struo", "struo-stateful") and not remote:
        env["STRUO_CACHE_PROVIDER"] = "local"
    return env


def output_binary(tool, checkout_dir, role="run"):
    if tool in ("cargo", "cargo-ci", "sccache"):
        return checkout_dir / "target/debug/rust-analyzer"
    if tool in ("subrosa", "subrosa-ci"):
        matches = sorted(checkout_dir.glob("target/.subrosa/*/debug/rust-analyzer"))
        if not matches:
            raise SystemExit(f"Subrosa output binary not found under {checkout_dir / 'target/.subrosa'}")
        return matches[-1]
    if tool == "bazel":
        return checkout_dir / "bazel-bin/crates/rust-analyzer/rust-analyzer"
    if tool == "buck2":
        listing = subprocess.run(
            ["buck2", "build", "//:rust-analyzer", "--show-full-simple-output", "--console", "none"],
            cwd=checkout_dir,
            env=base_env(role),
            capture_output=True,
            text=True,
        )
        return Path(listing.stdout.strip().splitlines()[-1])
    return checkout_dir / ".struo/out" / STRUO_TARGET / "rust-analyzer"


def stop_subrosa_daemon():
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            cmdline = (entry / "cmdline").read_bytes().split(b"\0")
            if b"--sr-admission-serve" in cmdline:
                os.kill(int(entry.name), signal.SIGTERM)
        except OSError:
            pass


def stop_daemons(checkout_dir=None, role="run", stop_subrosa=True):
    env = base_env(role)
    dirs = [checkout_dir] if checkout_dir else []
    if not dirs and active_dir.exists():
        dirs = [p / "rust-analyzer" for p in active_dir.iterdir() if (p / "rust-analyzer").exists()]
    for directory in dirs:
        if (state / f"{role}-bazel-output").exists() and directory.exists():
            sh(bazel(role, "shutdown"), cwd=directory, env=env, check=False)
        if directory.exists():
            sh(["buck2", "kill"], cwd=directory, env=env, check=False)
    subprocess.run(["sccache", "--stop-server"], env=env, capture_output=True)
    if stop_subrosa:
        stop_subrosa_daemon()


def reset(tool, checkout_dir=run_dir, role="run", keep_state=False):
    """Remove active checkouts (and local caches unless keep_state), then copy a fresh checkout."""
    stop_daemons(role="run", stop_subrosa=not keep_state)
    stop_daemons(role="seed", stop_subrosa=not keep_state)
    wipe(active_dir)
    if not keep_state:
        wipe(state)
        state.mkdir(parents=True)
        if tool in ("subrosa", "subrosa-ci"):
            shutil.copytree(args.subrosa_fetched, state / f"{role}-subrosa-store", symlinks=True)
    (state / f"{role}-home").mkdir(parents=True, exist_ok=True)
    checkout_dir.parent.mkdir(parents=True, exist_ok=True)
    base_name = {"bazel": "bazel", "buck2": "buck2"}.get(tool, "plain")
    shutil.copytree(work / "base" / base_name, checkout_dir, symlinks=True)
    if tool == "struo-stateful":
        (checkout_dir / "struo.star").write_text(
            'local_execution_state(enabled = True, max_size = "8 GiB")\n'
        )


def write_remote_config(tool, checkout_dir, role="run"):
    if tool == "buck2":
        port = PORTS["bazel-remote"][1]
        (checkout_dir / ".buckconfig.local").write_text(
            "[build]\n  execution_platforms = root//platforms:remote\n\n"
            "[buck2]\n  default_allow_cache_upload = true\n\n[buck2_re_client]\n"
            f"  action_cache_address = grpc://127.0.0.1:{port}\n"
            f"  cas_address = grpc://127.0.0.1:{port}\n"
            f"  engine_address = grpc://127.0.0.1:{port}\n"
            "  tls = false\n  instance_name = buck2\n"
        )
    if tool == "struo":
        config = state / f"{role}-xdg-config/struo/config.toml"
        config.parent.mkdir(parents=True, exist_ok=True)
        config.write_text(
            '[infrastructures.bench]\nkind = "object_store"\nurl = "s3://bench/struo"\n'
            f'options = {{ endpoint = "http://127.0.0.1:{PORTS["s3"][1]}", region = "us-east-1", allow_http = "true" }}\n\n'
            '[infrastructure.cache]\nprovider = "bench"\n'
        )


def ensure_seed_cargo_home():
    if seed_cargo_home.exists():
        return
    shutil.copytree(args.cargo_home, seed_cargo_home, symlinks=True)


def validate(tool, scenario, label, checkout_dir, role="run"):
    binary = output_binary(tool, checkout_dir, role=role)
    version_out = subprocess.run(
        [str(binary), "--version"], capture_output=True, text=True
    ).stdout.strip()
    parsed = subprocess.run(
        [str(binary), "parse"],
        input="fn main() { let x = 1 + 2; }\n",
        capture_output=True,
        text=True,
    )
    record = {
        "tool": tool,
        "scenario": scenario,
        "label": label,
        "checkout": str(checkout_dir),
        "version": version_out,
        "parse_sha256": hashlib.sha256(parsed.stdout.encode()).hexdigest(),
        "parse_exit": parsed.returncode,
        "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
    }
    with validation_file.open("a") as handle:
        handle.write(json.dumps(record) + "\n")
    return record


def read_proxy_stats(name):
    entry = servers.get(name)
    if not entry:
        return None
    _, proxy, proxy_log = entry
    try:
        os.kill(proxy.pid, signal.SIGUSR1)
        time.sleep(0.05)
    except OSError:
        pass
    if proxy_log.exists():
        text = proxy_log.read_text().strip()
        if text:
            return json.loads(text)
    return {"connections": 0, "up": 0, "down": 0}


def timed(tool, scenario, label, remote=False, checkout_dir=run_dir, role="run", **extra):
    log = args.out / "logs" / f"{scenario}-{tool}-{label}.log"
    env = tool_env(tool, remote, role=role)
    argv = build_argv(tool, remote, role=role)
    server_name = SERVER_FOR.get(tool) if remote else None
    before_proxy = read_proxy_stats(server_name) if server_name else None
    start_wall = time.time()
    start = time.perf_counter()
    code = sh(argv, cwd=checkout_dir, env=env, log=log, check=False)
    seconds = time.perf_counter() - start
    after_proxy = read_proxy_stats(server_name) if server_name else None
    if tool == "sccache" and remote:
        stats = subprocess.run(
            ["sccache", "--show-stats"], env=env, capture_output=True, text=True
        )
        with open(log, "a") as handle:
            handle.write("\n--- sccache --show-stats ---\n" + stats.stdout + stats.stderr)
    record = {
        "tool": tool,
        "scenario": scenario,
        "label": label,
        "seconds": round(seconds, 4),
        "exit": code,
        "started_at": start_wall,
        "checkout": str(checkout_dir),
        "argv": argv,
        **extra,
    }
    if before_proxy and after_proxy:
        record["proxy_connections"] = after_proxy["connections"] - before_proxy["connections"]
        record["proxy_up_bytes"] = after_proxy["up"] - before_proxy["up"]
        record["proxy_down_bytes"] = after_proxy["down"] - before_proxy["down"]
    with samples_file.open("a") as handle:
        handle.write(json.dumps(record) + "\n")
    print(json.dumps(record), flush=True)
    sessions = state / f"{role}-xdg-state/struo/logs"
    if tool in ("struo", "struo-stateful") and sessions.exists():
        dest = args.out / "logs" / f"struo-sessions-{scenario}-{tool}-{label}"
        shutil.copytree(sessions, dest)
        shutil.rmtree(sessions)
    if code:
        raise SystemExit(f"{tool} {scenario} {label} failed; see {log}")
    validate(tool, scenario, label, checkout_dir, role=role)
    return seconds


def start_server(name, tool):
    if name in servers:
        return
    store = args.stores / name
    wipe(store)
    store.mkdir(parents=True)
    log = args.out / "logs" / f"server-{tool}-{name}.log"
    proxy_log = args.out / "logs" / f"proxy-{tool}-{name}.json"
    upstream, listen = PORTS[name]
    env = base_env("server")
    if name == "bazel-remote":
        argv = [
            "bazel-remote",
            "--dir",
            str(store),
            "--max_size",
            "40",
            "--grpc_address",
            f"127.0.0.1:{upstream}",
            "--http_address",
            "127.0.0.1:18080",
        ]
    elif name == "redis":
        argv = [
            "redis-server",
            "--port",
            str(upstream),
            "--bind",
            "127.0.0.1",
            "--save",
            "",
            "--appendonly",
            "no",
            "--dir",
            str(store),
        ]
    else:
        (store / "bench").mkdir()
        env.update(ROOT_ACCESS_KEY=LOCAL_S3_CREDENTIAL, ROOT_SECRET_KEY=LOCAL_S3_CREDENTIAL)
        # versitygw answers every request with `Connection: close` unless
        # --keep-alive is set; S3 and the other tools' servers keep them open.
        argv = [
            str(args.versitygw),
            "--port",
            f"127.0.0.1:{upstream}",
            "--keep-alive",
            "--quiet",
            "posix",
            str(store),
        ]
    out = open(log, "a")
    server = subprocess.Popen(
        argv, env=env, stdout=out, stderr=subprocess.STDOUT, start_new_session=True
    )
    proxy = subprocess.Popen(
        [
            "node",
            str(HERE / "tcp-delay.mjs"),
            str(listen),
            f"127.0.0.1:{upstream}",
            str(PROXY["rtt_ms"]),
            str(PROXY["mbits"]),
            str(proxy_log),
        ],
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


def version(argv):
    result = subprocess.run(
        argv, env=base_env("version"), capture_output=True, text=True, cwd=work / "base" / "plain"
    )
    out = (result.stdout or result.stderr).strip().splitlines()
    return out[0] if out else ""


def meta():
    memory = int(open("/proc/meminfo").read().split()[1]) * 1024
    cpu = next(
        (line.split(":", 1)[1].strip() for line in open("/proc/cpuinfo") if line.startswith("model name")),
        "",
    )
    return {
        "date_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "project": {
            "repository": REPOSITORY,
            "revision": REVISION,
            "artifact": "rust-analyzer binary, dev profile",
        },
        "struo": {
            "binary_sha256": hashlib.sha256(args.struo.read_bytes()).hexdigest(),
            "source_revision": os.environ.get("STRUO_SOURCE_REVISION", ""),
            "build_origin": os.environ.get("STRUO_BUILD_ORIGIN", ""),
            "version": version([str(args.struo), "--version"]),
        },
        "versions": {
            "rustc": version(["rustc", "--version"]),
            "cargo": version(["cargo", "--version"]),
            "sccache": version(["sccache", "--version"]),
            "bazel": "9.3.3 (bazelisk)",
            "rules_rust": "0.75.0",
            "buck2": version(["buck2", "--version"]),
            "subrosa": version(["sr", "--version"]),
            "bazel_remote": version(["bazel-remote", "--version"]),
            "redis": version(["redis-server", "--version"]),
            "node": version(["node", "--version"]),
            "versitygw": version([str(args.versitygw), "--version"]),
        },
        "host": {
            "os": platform.platform(),
            "arch": platform.machine(),
            "cpu": cpu,
            "cpus": os.cpu_count(),
            "memory_bytes": memory,
        },
        "parameters": {
            "rounds": args.rounds,
            "scenarios": scenarios,
            "tools": tools,
            "edits": EDITS,
            "proxy": PROXY,
            "struo_target": STRUO_TARGET,
            "remote_isolation": {
                "checkout_path": str(run_dir),
                "distinct_home": True,
                "distinct_cargo_home_for_bazel_buck2_struo": True,
                "sccache_same_cargo_home_ci": True,
                "note": (
                    "Remote cache runs use a fixed CI-style checkout path with distinct HOME and CARGO_HOME "
                    "(because rust-analyzer's crates/test-utils compiles env!(\"CARGO_MANIFEST_DIR\"), which "
                    "Cargo and Struo set to the absolute path). Distinct checkout paths are measured in the "
                    "worktree scenario."
                ),
            },
        },
    }


def rotate(items, offset):
    offset %= len(items)
    return items[offset:] + items[:offset]


def edit(kind, index, checkout_dir=run_dir):
    path = checkout_dir / EDITS[kind]
    with path.open("a") as handle:
        handle.write(f"\npub fn head_start_edit_{index}() -> u32 {{\n    {index}\n}}\n")


(args.out / "meta.json").write_text(json.dumps(meta(), indent=2) + "\n")
try:
    if "cold" in scenarios:
        for round_index in range(args.rounds):
            for tool in rotate(tools, round_index):
                reset(tool, checkout_dir=run_dir, role="run")
                timed(tool, "cold", f"r{round_index}", checkout_dir=run_dir, role="run")

    if "remote" in scenarios or "remote-leaf" in scenarios:
        # One tool at a time: the orb's disk cannot hold every seeded store.
        for tool in [t for t in tools if t in REMOTE_TOOLS]:
            same_cargo_home = tool == "sccache"
            seed_role = "run" if same_cargo_home else "seed"
            if not same_cargo_home:
                ensure_seed_cargo_home()
            start_server(SERVER_FOR[tool], tool)
            reset(tool, checkout_dir=run_dir, role=seed_role)
            write_remote_config(tool, checkout_dir=run_dir, role=seed_role)
            timed(tool, "remote-seed", "seed", remote=True, checkout_dir=run_dir, role=seed_role)
            stop_daemons(run_dir, role=seed_role)
            wipe(active_dir)
            wipe(seed_cargo_home)
            if "remote" in scenarios:
                for round_index in range(args.rounds):
                    reset(tool, checkout_dir=run_dir, role="run")
                    write_remote_config(tool, checkout_dir=run_dir, role="run")
                    timed(tool, "remote", f"r{round_index}", remote=True, checkout_dir=run_dir, role="run")
            if "remote-leaf" in scenarios:
                for round_index in range(args.rounds):
                    reset(tool, checkout_dir=run_dir, role="run")
                    write_remote_config(tool, checkout_dir=run_dir, role="run")
                    edit("leaf", 1000 + round_index, checkout_dir=run_dir)
                    timed(
                        tool,
                        "remote-leaf",
                        f"r{round_index}",
                        remote=True,
                        checkout_dir=run_dir,
                        role="run",
                        edit=EDITS["leaf"],
                    )
            stop_daemons(role="run")
            stop_servers()
            wipe(args.stores / SERVER_FOR[tool])
        if "remote-leaf" in scenarios:
            for baseline in [t for t in ("cargo", "cargo-ci") if t in tools]:
                for round_index in range(args.rounds):
                    reset(baseline, checkout_dir=run_dir, role="run")
                    edit("leaf", 1000 + round_index, checkout_dir=run_dir)
                    timed(
                        baseline,
                        "remote-leaf",
                        f"r{round_index}",
                        remote=False,
                        checkout_dir=run_dir,
                        role="run",
                        edit=EDITS["leaf"],
                    )
        wipe(seed_cargo_home)

    if "worktree" in scenarios:
        # Second-worktree local machine-cache reuse (Subrosa's headline scenario):
        # worktree 1 warms the tool's local store; each timed round builds a fresh
        # checkout at a different path with empty checkout-local outputs.
        for tool in [t for t in tools if t in WORKTREE_TOOLS]:
            wt_seed = active_dir / "wt-seed" / "rust-analyzer"
            reset(tool, checkout_dir=wt_seed, role="run", keep_state=False)
            timed(tool, "worktree-seed", "seed", checkout_dir=wt_seed, role="run")
            for round_index in range(args.rounds):
                wt_dir = active_dir / f"wt-fresh-r{round_index}" / "rust-analyzer"
                reset(tool, checkout_dir=wt_dir, role="run", keep_state=True)
                timed(tool, "worktree-fresh", f"r{round_index}", checkout_dir=wt_dir, role="run")
            for round_index in range(args.rounds):
                wt_dir = active_dir / f"wt-leaf-r{round_index}" / "rust-analyzer"
                reset(tool, checkout_dir=wt_dir, role="run", keep_state=True)
                edit("leaf", 2000 + round_index, checkout_dir=wt_dir)
                timed(
                    tool,
                    "worktree-leaf",
                    f"r{round_index}",
                    checkout_dir=wt_dir,
                    role="run",
                    edit=EDITS["leaf"],
                )
            stop_daemons(role="run")

    if "incremental" in scenarios:
        for tool in [t for t in tools if t not in INCREMENTAL_EXCLUDED]:
            reset(tool, checkout_dir=run_dir, role="run")
            timed(tool, "incremental-initial", "initial", checkout_dir=run_dir, role="run")
            kinds = EDIT_KINDS.get(tool, ["leaf", "core"])
            for index in range(len(kinds) * args.rounds):
                kind = kinds[index % len(kinds)]
                edit(kind, index, checkout_dir=run_dir)
                started = time.time()
                timed(
                    tool,
                    f"incremental-{kind}",
                    f"e{index}",
                    checkout_dir=run_dir,
                    role="run",
                    edit=EDITS[kind],
                )
                if tool == "buck2":
                    # Drop outputs this build superseded, outside the timer.
                    window = int(time.time() - started) + 3
                    sh(
                        ["buck2", "clean", "--stale", f"{window}s"],
                        cwd=run_dir,
                        env=base_env("run"),
                        log=args.out / "logs" / f"incremental-buck2-clean-e{index}.log",
                    )
            stop_daemons(run_dir, role="run")
finally:
    stop_daemons(role="run")
    stop_daemons(role="seed")
    stop_servers()
    wipe(active_dir)
    wipe(seed_cargo_home)
    wipe(state)
