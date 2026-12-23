"""Pair optimized Struo binaries with Cargo on a synthetic ELF-producing leaf."""

import argparse
import json
from pathlib import Path
import platform

from helix import isolated_environment, run, sha, summarize, timed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("work", type=Path)
    parser.add_argument("--rounds", type=int, default=24)
    parser.add_argument("--slots", type=int, default=4)
    parser.add_argument("--raw-trial", action="store_true",
                        help="also run after with the experimental local raw-storage patch")
    args = parser.parse_args()
    if args.rounds <= 0 or args.rounds % 6 or args.slots < 1:
        parser.error("use a positive multiple of six rounds and at least one slot")
    work = args.work.resolve()
    env = isolated_environment(work)
    tools = [run(command, cwd=work, env=env).decode().strip()
             for command in (["rustc", "-Vv"], ["cargo", "-V"])]
    variants = []
    entries = [("before", args.before), ("after", args.after), ("cargo", None)]
    if args.raw_trial:
        entries.insert(2, ("raw", args.after))
    for name, binary in entries:
        root = work / name
        root.mkdir()
        (root / "src").mkdir()
        (root / "src/main.rs").write_text("fn main() {}\n")
        (root / "Cargo.toml").write_text('[package]\nname = "cas-leaf"\nversion = "0.1.0"\nedition = "2024"\n[profile.dev]\ndebug = 0\n')
        variant_env = env | {f"XDG_{directory.upper()}_HOME": str(work / f"{name}-{directory}")
                             for directory in ("cache", "config", "state")}
        variant_env.pop("STRUO_BENCH_RAW_CAS", None)
        if name == "raw":
            variant_env["STRUO_BENCH_RAW_CAS"] = "1"
        run(["cargo", "generate-lockfile", "--offline"], cwd=root, env=variant_env)
        # Pin a representative mixed-content payload, not an all-zero blob.
        (root / "src/payload").hardlink_to(args.before.resolve())
        if binary is None:
            cmd = ["cargo", "build", "--locked", "--quiet", "--jobs", str(args.slots)]
            executable = root / "target/debug/cas-leaf"
        else:
            (root / "struo.star").write_text('local_execution_state(enabled = True, max_size = "2GiB")\n')
            target = "cargo_cas_leaf_bin_cas_leaf"
            cmd = [binary.resolve(), "--cpu-limit", str(args.slots), "--memory-limit", "4GiB", "build", target, "--quiet"]
            executable = root / ".struo/out" / target / "cas-leaf"
        variants.append((name, root, variant_env, cmd, executable))

    samples = []
    def sample(variant, index, case):
        name, root, env, command, executable = variant
        src = root / "src/main.rs"
        alias = index - (case == "no-op")
        if case != "no-op":
            src.write_text(f'''fn main() {{
    let data = std::hint::black_box(include_bytes!("payload"));
    let index: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    println!("{{}}:{{}}", {alias}, data[index]);
}}
''')
        elapsed = timed(command, root, env)
        output = run([executable, "0"], cwd=root, env=env).decode().strip()
        with (root / "src/payload").open("rb") as payload:
            assert output == f"{alias}:{payload.read(1)[0]}", (name, case, output)
        samples.append(dict(variant=name, round=index, case=case, ns=elapsed,
                            source_sha256=sha(src), output=output,
                            executable_bytes=executable.stat().st_size))

    for variant in variants:
        sample(variant, 0, "seed")
    for index in range(1, args.rounds + 1):
        order = range(len(variants)) if index % 2 else reversed(range(len(variants)))
        shift = (index - 1) // 2 if args.raw_trial else index - 1
        for offset in order:
            variant = variants[(shift + offset) % len(variants)]
            sample(variant, index, "no-op")
            sample(variant, index, "leaf")
        print(f"completed pair {index}", flush=True)
    results = dict(platform=platform.platform(), tools=tools, rounds=args.rounds,
                   slots=args.slots, before_sha256=sha(args.before), after_sha256=sha(args.after),
                   samples=samples, summary=summarize(samples, tuple(name for name, _ in entries)))
    if args.raw_trial:
        results["cas_disk"] = {}
        for name, binary in entries:
            if binary is not None:
                cas = work / f"{name}-cache" / "struo" / "cas" / "cas"
                blobs = [path.stat() for path in cas.glob("*/*") if path.is_file()]
                assert blobs, ("no CAS blobs found", cas)
                results["cas_disk"][name] = dict(
                    blobs=len(blobs), bytes=sum(blob.st_size for blob in blobs),
                    allocated_bytes=sum(blob.st_blocks * 512 for blob in blobs),
                )
    (work / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(results["summary"], indent=2))


if __name__ == "__main__":
    main()
