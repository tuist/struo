#!/usr/bin/env python3
"""Second-checkout benchmark: Cargo vs two Struo binaries on Helix.

Usage: cross.py OUT ROUNDS
Each Struo binary seeds the machine cache with one untimed cold build of a
checkout. Each round then clones a new checkout per tool, times its first
build and its first core edit, and deletes it. Cargo builds the same clone
from an empty target directory, since it has no cache shared across
checkouts. Tool order rotates each round.
"""
import hashlib, json, os, shutil, subprocess, sys, time

ROOT = "/home/user/hx"
PREPARED = f"{ROOT}/src"
STABLE = os.path.expanduser("~/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin")
TOOLS = {"cargo": None, "base": f"{ROOT}/bin/struo-base", "patched": f"{ROOT}/bin/struo-patched"}
CORE = ("helix-core/src/comment.rs", "pub fn toggle_line_comments(", "    std::hint::black_box({n});\n")
STRUO_TOML = '[local_execution_state]\nenabled = true\nmax_size = "2GiB"\n'

out = os.path.abspath(sys.argv[1])
rounds = int(sys.argv[2])
os.makedirs(out)
samples = []


def env_for(tool):
    env = {k: v for k, v in os.environ.items()
           if not (k.startswith(("CARGO_PROFILE_", "CARGO_BUILD_", "CARGO_TARGET_", "STRUO_", "RUSTC_"))
                   or k in ("CARGO_INCREMENTAL", "RUSTFLAGS", "RUSTDOCFLAGS", "CARGO_ENCODED_RUSTFLAGS"))}
    env["PATH"] = STABLE + ":" + env["PATH"]
    state = f"{ROOT}/state/{tool}"
    env.update(XDG_CONFIG_HOME=f"{state}/config", XDG_CACHE_HOME=f"{state}/cache", XDG_STATE_HOME=f"{state}/logs",
               STRUO_CACHE_PROVIDER="local", STRUO_CHANGE_TRACKER="1", CARGO_NET_OFFLINE="true")
    return env


def command(tool):
    if tool == "cargo":
        return ["taskset", "-c", "0-7", "cargo", "build", "--locked", "--quiet", "-p", "helix-term", "--bin", "hx", "-j", "8", "--offline"]
    return ["taskset", "-c", "0-7", TOOLS[tool], "--cpu-limit", "8", "--memory-limit", "6GiB", "build", "cargo_helix_term_bin_hx", "--quiet"]


def clone(tool, name):
    work = f"{ROOT}/state/{tool}/{name}"
    shutil.rmtree(work, ignore_errors=True)
    subprocess.run(["git", "clone", "-q", "--no-hardlinks", PREPARED, work], check=True)
    if tool != "cargo":
        with open(f"{work}/struo.toml", "w") as f:
            f.write(STRUO_TOML)
    return work


def hx_path(tool, work):
    if tool == "cargo":
        return f"{work}/target/debug/hx"
    return f"{work}/.struo/out/cargo_helix_term_bin_hx/hx"


def output_hashes(work):
    hashes = {}
    root = f"{work}/.struo/out"
    for directory, _, files in os.walk(root):
        for name in files:
            if name.endswith((".d", ".struo-inputs")):
                continue
            path = os.path.join(directory, name)
            if os.path.islink(path) or not os.path.isfile(path):
                continue
            with open(path, "rb") as f:
                hashes[os.path.relpath(path, root)] = hashlib.sha256(f.read()).hexdigest()
    return hashes


def build(tool, work, scenario, round_):
    label = f"{scenario}--{tool}--{round_}"
    start = time.monotonic()
    proc = subprocess.run(command(tool), cwd=work, env=env_for(tool), capture_output=True, text=True)
    elapsed = time.monotonic() - start
    with open(f"{out}/{label}.log", "w") as f:
        f.write(proc.stdout + proc.stderr)
    version = ""
    if proc.returncode == 0:
        version = subprocess.run([hx_path(tool, work), "--version"], capture_output=True, text=True).stdout.strip()
    sample = {"tool": tool, "scenario": scenario, "round": round_, "seconds": round(elapsed, 3),
              "exit": proc.returncode, "hx_version": version}
    samples.append(sample)
    print(json.dumps(sample), flush=True)
    with open(f"{out}/samples.json", "w") as f:
        json.dump(samples, f, indent=1)
    return proc.returncode == 0


def edit(work, n):
    path, anchor, line = CORE
    full = f"{work}/{path}"
    text = open(full).read()
    index = text.index(anchor)
    brace = text.index("{\n", index) + 2
    open(full, "w").write(text[:brace] + line.format(n=n) + text[brace:])


seeds = {}
for tool in ("base", "patched"):
    work = clone(tool, "seed")
    build(tool, work, "seed", 0)
    seeds[tool] = output_hashes(work)
    with open(f"{out}/seed-{tool}.sha.json", "w") as f:
        json.dump(seeds[tool], f, indent=0, sort_keys=True)

order = list(TOOLS)
for r in range(1, rounds + 1):
    for tool in order[r % 3:] + order[:r % 3]:
        work = clone(tool, f"c{r}")
        build(tool, work, "second-checkout", r)
        if tool != "cargo":
            hashes = output_hashes(work)
            same = sum(1 for k, v in hashes.items() if seeds[tool].get(k) == v)
            samples[-1].update(outputs=len(hashes), same_as_seed=same,
                               differing=sorted(k for k, v in hashes.items() if seeds[tool].get(k) != v)[:40])
        edit(work, 1000 + r)
        build(tool, work, "first-core-edit", r)
        if r == rounds:
            for flag, name in (("--version", "version"), ("--health", "health")):
                text = subprocess.run([hx_path(tool, work), flag, *(["rust"] if flag == "--health" else [])],
                                      capture_output=True, text=True).stdout
                open(f"{out}/{tool}-{name}.txt", "w").write(text)
        shutil.rmtree(work)
with open(f"{out}/samples.json", "w") as f:
    json.dump(samples, f, indent=1)
