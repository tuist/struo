import argparse
import json
from pathlib import Path
import re
import subprocess
import time

from helix import HELIX, LEAF, RUST, TARGET, VERSION, isolated_environment, prepare, run, sha


def cargo_timeline(path):
    text = path.read_text()
    match = re.search(r"(?:const|let|var) UNIT_DATA\s*=\s*", text)
    if not match:
        raise ValueError("Cargo timing report has no unit data")
    units, _ = json.JSONDecoder().raw_decode(text[match.end():])
    return units


def build(command, root, env, executable, alias):
    start = time.perf_counter_ns()
    result = subprocess.run(command, cwd=root, env=env, capture_output=True, text=True)
    wall_ns = time.perf_counter_ns() - start
    if result.returncode:
        raise RuntimeError(result.stdout + result.stderr)
    test = run([executable, alias], cwd=root, env=env).decode().strip()
    assert test == "helix 25.07.1 (1a3fdfda)", test
    return dict(wall_ns=wall_ns, version=test, source_sha256=sha(root / LEAF))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("checkout", type=Path)
    parser.add_argument("struo", type=Path)
    parser.add_argument("work", type=Path)
    parser.add_argument("--rounds", type=int, default=6)
    args = parser.parse_args()
    if args.rounds <= 0:
        parser.error("--rounds must be positive")
    work = args.work.resolve()
    struo = args.struo.resolve()
    results = dict(helix=HELIX, struo_sha256=sha(struo), tools={}, samples=[])
    variants = []
    try:
        env = isolated_environment(work)
    except ValueError as error:
        parser.error(str(error))
    for name in ("struo", "cargo"):
        root = work / name
        run(["git", "worktree", "add", "--detach", root, HELIX], cwd=args.checkout)
        prepare(root)
        state = work / (name + "-state")
        variant_env = env | dict(
            XDG_STATE_HOME=str(state), XDG_CACHE_HOME=str(work / (name + "-cache")),
            XDG_CONFIG_HOME=str(work / (name + "-config")),
        )
        rustc, cargo = (run(command, cwd=root, env=variant_env).decode().strip()
                        for command in (["rustc", "-Vv"], ["cargo", "-V"]))
        if not rustc.startswith(f"rustc {RUST} ") or not cargo.startswith(f"cargo {RUST} "):
            raise ValueError(f"unexpected toolchain in {root}: {rustc}, {cargo}")
        results["tools"][name] = dict(rustc=rustc, cargo=cargo)
        if results["tools"][name] != results["tools"]["struo"]:
            raise ValueError("the variants resolved different toolchains")
        if name == "struo":
            (root / "struo.star").write_text('local_execution_state(enabled = True, max_size = "2GiB")\n')
            command = [struo, "--cpu-limit", "4", "build", TARGET, "--quiet"]
            exe = root / ".struo/out" / TARGET / "hx"
        else:
            command = ["cargo", "build", "--locked", "--quiet", "--jobs", "4", "--timings", "-p", "helix-term", "--bin", "hx"]
            exe = root / "target/debug/hx"
        original = (root / LEAF).read_bytes()
        assert original.count(VERSION) == 1
        print(f"Seeding {name}", flush=True)
        sample = build(command, root, variant_env, exe, "--version")
        results["samples"].append(dict(variant=name, case="seed", **sample))
        variants.append((name, root, state, variant_env, command, exe, original))
    for round_number in range(1, args.rounds + 1):
        paired = []
        for name, root, state, variant_env, command, exe, original in variants[::(-1 if round_number % 2 == 0 else 1)]:
            alias = f"--version-profile-{round_number:03d}"
            (root / LEAF).write_bytes(original.replace(VERSION, VERSION.replace(b'"--version"', json.dumps(alias).encode())))
            logs = state / "struo/logs"
            prior = set(logs.glob("*.log"))
            sample = build(command, root, variant_env, exe, alias)
            if name == "cargo":
                sample["units"] = cargo_timeline(root / "target/cargo-timings/cargo-timing.html")
            else:
                sessions = [path for path in set(logs.glob("*.log")) - prior if '"command":"build"' in path.read_text()]
                assert len(sessions) == 1, sessions
                sample["session"] = str(sessions[0].relative_to(work))
            paired.append(sample["source_sha256"])
            results["samples"].append(dict(variant=name, case="leaf", round=round_number, **sample))
            print(f"{round_number} {name}: {sample['wall_ns'] / 1e6:.1f} ms", flush=True)
        assert len(set(paired)) == 1
        (work / "profile.json").write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()
