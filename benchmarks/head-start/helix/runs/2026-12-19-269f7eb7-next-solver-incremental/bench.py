#!/usr/bin/env python3
"""Paired warm-edit benchmark: Cargo vs two Struo binaries on a nightly Helix
checkout whose rustflags carry -Znext-solver=no.

Usage: bench.py OUT ROUNDS
Each tool gets its own clone of /home/user/hx/prepared and its own XDG state
under /home/user/hx/state/<tool>. Seeds each tool with an untimed cold build,
then runs ROUNDS rounds of a core edit and a leaf edit, rotating tool order.
"""
import json, os, shutil, subprocess, sys, time

ROOT = "/home/user/hx"
PREPARED = f"{ROOT}/prepared"
NIGHTLY = os.path.expanduser("~/.rustup/toolchains/nightly-x86_64-unknown-linux-gnu/bin")
TOOLS = {"cargo": None, "base": f"{ROOT}/bin/struo-base", "patched": f"{ROOT}/bin/struo-patched"}
CORE = ("helix-core/src/comment.rs", "pub fn toggle_line_comments(", "    std::hint::black_box({n});\n")
LEAF = ("helix-term/src/commands.rs", "fn move_char_left(cx: &mut Context) {", "    std::hint::black_box({n});\n")

out = os.path.abspath(sys.argv[1])
rounds = int(sys.argv[2])
os.makedirs(out)

def env_for(tool):
    env = {k: v for k, v in os.environ.items()
           if not (k.startswith(("CARGO_PROFILE_", "CARGO_BUILD_", "CARGO_TARGET_", "STRUO_", "RUSTC_"))
                   or k in ("CARGO_INCREMENTAL", "RUSTFLAGS", "RUSTDOCFLAGS", "CARGO_ENCODED_RUSTFLAGS"))}
    env["PATH"] = NIGHTLY + ":" + env["PATH"]
    state = f"{ROOT}/state/{tool}"
    env.update(XDG_CONFIG_HOME=f"{state}/config", XDG_CACHE_HOME=f"{state}/cache", XDG_STATE_HOME=f"{state}/logs",
               STRUO_CACHE_PROVIDER="local", STRUO_CHANGE_TRACKER="1", CARGO_NET_OFFLINE="true")
    return env

def work(tool):
    return f"{ROOT}/state/{tool}/work"

def command(tool):
    if tool == "cargo":
        return ["taskset", "-c", "0-7", "cargo", "build", "--locked", "--quiet", "-p", "helix-term", "--bin", "hx", "-j", "8", "--offline"]
    return ["taskset", "-c", "0-7", TOOLS[tool], "--cpu-limit", "8", "--memory-limit", "6GiB", "build", "cargo_helix_term_bin_hx", "--quiet"]

def hx_path(tool):
    if tool == "cargo":
        return f"{work(tool)}/target/debug/hx"
    found = subprocess.run(["find", f"{work(tool)}/.struo", "-type", "f", "-name", "hx", "-path", "*bin*"], capture_output=True, text=True).stdout.split()
    found = [p for p in found if os.access(p, os.X_OK)]
    return sorted(found, key=os.path.getmtime)[-1]

samples = []
def build(tool, scenario, round_):
    label = f"{scenario}--{tool}--{round_}"
    start = time.monotonic()
    proc = subprocess.run(command(tool), cwd=work(tool), env=env_for(tool), capture_output=True, text=True)
    elapsed = time.monotonic() - start
    with open(f"{out}/{label}.stderr", "w") as f:
        f.write(proc.stdout + proc.stderr)
    version = ""
    if proc.returncode == 0:
        version = subprocess.run([hx_path(tool), "--version"], capture_output=True, text=True).stdout.strip()
    sample = {"tool": tool, "scenario": scenario, "round": round_, "seconds": round(elapsed, 3), "exit": proc.returncode, "hx_version": version}
    samples.append(sample)
    print(json.dumps(sample), flush=True)
    with open(f"{out}/samples.json", "w") as f:
        json.dump(samples, f, indent=1)
    if proc.returncode != 0:
        sys.exit(f"{label} failed")

def edit(tool, spec, n):
    path, anchor, line = spec
    full = f"{work(tool)}/{path}"
    subprocess.run(["git", "checkout", "-q", "--", path], cwd=work(tool), check=True)
    text = open(full).read()
    index = text.index(anchor)
    brace = text.index("{\n", index) + 2
    open(full, "w").write(text[:brace] + line.format(n=n) + text[brace:])

order = list(TOOLS)
for tool in order:
    if not os.path.isdir(work(tool)):
        os.makedirs(f"{ROOT}/state/{tool}", exist_ok=True)
        subprocess.run(["git", "clone", "-q", "--no-hardlinks", PREPARED, work(tool)], check=True)
        if tool != "cargo":
            with open(f"{work(tool)}/struo.toml", "w") as f:
                f.write('[local_execution_state]\nenabled = true\nmax_size = "2GiB"\n')
    build(tool, "seed", 0)

for r in range(1, rounds + 1):
    rotation = order[(r - 1) % 3:] + order[:(r - 1) % 3]
    for scenario, spec in (("core-edit", CORE), ("leaf-edit", LEAF)):
        for tool in rotation:
            edit(tool, spec, r * 10 + (1 if spec is CORE else 2))
            build(tool, scenario, r)
for tool in order:
    subprocess.run(["git", "checkout", "-q", "--", "."], cwd=work(tool), check=True)
