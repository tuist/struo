"""Compare two Struo binaries with Cargo on independent live Helix checkouts."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import statistics
import subprocess
import time


HELIX = "1a3fdfda6dfdda4567af6093a6249bb2bb422fc6"
RUST = "1.99.0"
TARGET = "cargo_helix_term_bin_hx"
LEAF = Path("helix-term/src/args.rs")
VERSION = b'"--version" => args.display_version = true,'
UPSTREAM_FLAGS = (
    '[target."cfg(all())"]\n'
    'rustflags = ["--cfg", "tokio_unstable", "-C", "target-feature=-crt-static"]\n'
)


def run(args, *, cwd=None, env=None):
    return subprocess.run(args, cwd=cwd, env=env, check=True, capture_output=True).stdout


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def timed(command, cwd, env):
    start = time.perf_counter_ns()
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True)
    elapsed = time.perf_counter_ns() - start
    if result.returncode:
        raise RuntimeError(f"{command!r} failed: {result.stderr.decode(errors='replace')}")
    return elapsed


def environment():
    env = os.environ.copy()
    for key in list(env):
        if key.startswith(("CARGO_PROFILE_", "CARGO_BUILD_", "CARGO_TARGET_")) or key in {
            "CARGO_INCREMENTAL", "CARGO_ENCODED_RUSTFLAGS", "RUSTFLAGS", "RUSTDOCFLAGS",
            "RUSTC", "RUSTDOC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
        }:
            del env[key]
    return env | {"CARGO_NET_OFFLINE": "true", "RUSTUP_TOOLCHAIN": RUST, "STRUO_CACHE_PROVIDER": "local"}


def prepare(root):
    config = root / ".cargo/config.toml"
    text = config.read_text()
    if text.count(UPSTREAM_FLAGS) != 1:
        raise ValueError(f"unexpected upstream flags in {config}")
    config.write_text(text.replace(UPSTREAM_FLAGS, "") + '\n[env]\nHELIX_DISABLE_AUTO_GRAMMAR_BUILD = "1"\n')
    manifest = root / "Cargo.toml"
    manifest.write_text(manifest.read_text() + "\n[profile.dev]\ndebug = 0\n")


def isolated_environment(work):
    for ancestor in work.parents:
        for config in [".cargo/config.toml", ".cargo/config"]:
            if (ancestor / config).exists():
                raise ValueError(f"benchmark path inherits {ancestor / config}")
    work.mkdir()
    source_cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
    cargo_home = work / "cargo-home"
    cargo_home.mkdir()
    for dependency_cache in ["registry", "git"]:
        source = source_cargo_home / dependency_cache
        if source.is_dir():
            (cargo_home / dependency_cache).symlink_to(source, target_is_directory=True)
    return environment() | {"CARGO_HOME": str(cargo_home)}


def summarize(measurements, variants=("before", "after", "cargo")):
    summary = {}
    for case in ["no-op", "leaf"]:
        by_round = {}
        for row in measurements:
            if row["case"] == case:
                by_round.setdefault(row["round"], {})[row["variant"]] = row
        for trial in by_round.values():
            if set(trial) != set(variants) or len({row["source_sha256"] for row in trial.values()}) != 1:
                raise ValueError(f"incomplete or mismatched pair for {case}: {trial}")
        summary[case] = {}
        for name in variants:
            samples = sorted(trial[name]["ns"] for trial in by_round.values())
            summary[case][name] = {
                "median_ms": statistics.median(samples) / 1e6,
            }
            if len(samples) >= 20:
                summary[case][name]["exploratory_p95_ms"] = samples[math.ceil(len(samples) * 0.95) - 1] / 1e6
        for name in set(variants) - {"before", "cargo"}:
            for reference in ["before", "cargo"]:
                summary[case][f"{name}_vs_{reference}"] = {
                    "median_paired_ratio": statistics.median(trial[name]["ns"] / trial[reference]["ns"] for trial in by_round.values()),
                    "median_paired_delta_ms": statistics.median(trial[name]["ns"] - trial[reference]["ns"] for trial in by_round.values()) / 1e6,
                    "after_faster_pairs": sum(trial[name]["ns"] < trial[reference]["ns"] for trial in by_round.values()),
                }
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path, help="local checkout containing the pinned Helix commit")
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("work", type=Path, help="a new directory for worktrees and cache state")
    parser.add_argument("output", type=Path, help="JSON output written after a successful run")
    parser.add_argument("--runs", type=int, default=24)
    parser.add_argument("--managed-before", action="store_true", help="enable 2 GiB of managed local execution state in the before checkout")
    parser.add_argument("--managed-after", action="store_true", help="enable 2 GiB of managed local execution state in the after checkout")
    args = parser.parse_args()
    if args.runs <= 0 or args.runs % 6:
        parser.error("--runs must be a positive multiple of six")
    args.checkout = args.checkout.resolve()
    args.work = args.work.resolve()
    try:
        env = isolated_environment(args.work)
    except ValueError as error:
        parser.error(str(error))
    variants = []
    measurements = []
    seed_hash = None
    tools = {}
    for name, binary in [("before", args.before), ("after", args.after), ("cargo", None)]:
        root = args.work / name
        run(["git", "worktree", "add", "--detach", str(root), HELIX], cwd=args.checkout)
        prepare(root)
        if (name == "before" and args.managed_before) or (name == "after" and args.managed_after):
            with (root / "struo.star").open("x") as manifest:
                manifest.write('local_execution_state(enabled = True, max_size = "2GiB")\n')
        original = (root / LEAF).read_bytes()
        if original.count(VERSION) != 1:
            raise ValueError(f"unexpected argument parser in {root}")
        variant_env = env | {
            "XDG_CACHE_HOME": str(args.work / f"{name}-cache"),
            "XDG_CONFIG_HOME": str(args.work / f"{name}-config"),
            "XDG_STATE_HOME": str(args.work / f"{name}-state"),
        }
        tools[name] = [run(command, cwd=root, env=variant_env).decode().strip() for command in [["rustc", "-Vv"], ["cargo", "-V"]]]
        if not tools[name][0].startswith(f"rustc {RUST} ") or not tools[name][1].startswith(f"cargo {RUST} ") or tools[name] != tools["before"]:
            raise ValueError(f"unexpected toolchain in {root}: {tools[name]}")
        if binary is None:
            command = ["cargo", "build", "--locked", "--quiet", "-p", "helix-term", "--bin", "hx"]
            executable = root / "target/debug/hx"
        else:
            command = [str(binary.resolve()), "-C", str(root), "build", TARGET, "--quiet"]
            executable = root / ".struo/out" / TARGET / "hx"
        elapsed = timed(command, root, variant_env)
        verify = run([executable, "--version"], cwd=root, env=variant_env).decode().strip()
        if verify != "helix 25.07.1 (1a3fdfda)":
            raise ValueError(f"{name} seed: {verify}")
        source_hash = sha(root / LEAF)
        if seed_hash is not None and source_hash != seed_hash:
            raise ValueError(f"different source for {name}")
        seed_hash = source_hash
        measurements.append({"variant": name, "case": "seed", "ns": elapsed, "version": verify})
        variants.append((name, root, variant_env, command, executable, original))

    for index in range(args.runs):
        alias = f"--version-bench-{index + 1:03d}"
        prev = f"--version-bench-{index:03d}" if index else "--version"
        offsets = range(len(variants)) if index % 2 == 0 else reversed(range(len(variants)))
        for offset in offsets:
            name, root, variant_env, command, executable, original = variants[(index + offset) % len(variants)]
            for case, current_alias in [("no-op", prev), ("leaf", alias)]:
                if case == "leaf":
                    edit = VERSION.replace(b'"--version"', json.dumps(alias).encode())
                    (root / LEAF).write_bytes(original.replace(VERSION, edit))
                elapsed = timed(command, root, variant_env)
                verify = run([executable, current_alias], cwd=root, env=variant_env).decode().strip()
                if verify != "helix 25.07.1 (1a3fdfda)":
                    raise ValueError(f"{name} round {index + 1} {case}: {verify}")
                measurements.append({
                    "variant": name, "round": index + 1, "case": case, "ns": elapsed,
                    "source_sha256": sha(root / LEAF), "version": verify,
                })
    summary = summarize(measurements)
    result = {
        "helix": HELIX, "tools": tools, "host": platform.platform(),
        "cpu_count": os.cpu_count(), "runs": args.runs,
        "managed_before": args.managed_before, "managed_after": args.managed_after,
        "before_sha256": sha(args.before), "after_sha256": sha(args.after),
        "samples": measurements, "summary": summary,
    }
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
