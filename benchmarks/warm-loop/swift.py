#!/usr/bin/env python3
import argparse
import hashlib
import json
import math
import os
import platform
import re
import shutil
import statistics
import subprocess
import time
from pathlib import Path


def output(*argv):
    return subprocess.check_output(argv, text=True).strip()


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main():
    parser = argparse.ArgumentParser(description="Paired direct Swift build benchmark")
    parser.add_argument("--fixture", type=Path, required=True)
    parser.add_argument("--result", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--android", action="store_true")
    parser.add_argument("--implicit", action="store_true")
    parser.add_argument("--native", action="store_true", help="include a native SwiftPM control")
    parser.add_argument("binaries", type=Path, nargs="+")
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    if args.android and (args.implicit or platform.system() != "Linux"):
        parser.error("--android is a Linux cross-build and does not use --implicit")
    result = args.result.resolve()
    result.mkdir()
    binaries = [binary.resolve(strict=True) for binary in args.binaries]
    fixture = args.fixture.resolve(strict=True)
    metadata = {
        "host": platform.platform(),
        "swift": output("swiftc", "--version"),
        "xcode": output("xcodebuild", "-version") if platform.system() == "Darwin" else None,
        "binaries": [{"path": str(binary), "sha256": sha256(binary)} for binary in binaries],
        "fixture_files": {str(path.relative_to(fixture)): sha256(path)
                          for path in sorted(fixture.rglob("*")) if path.is_file()},
        "rounds": args.rounds,
        "tracker": 0,
        "implicit": args.implicit,
        "android": args.android,
        "native": args.native,
        "minimum_android_edit_spacing_seconds": 1.05 if args.android else None,
    }
    if args.android:
        ndk = Path(os.environ["ANDROID_NDK_HOME"])
        metadata["ndk"] = (ndk / "source.properties").read_text()
        metadata["swift_sdks"] = output("swift", "sdk", "list")
        llvm_bin = next(ndk.glob("toolchains/llvm/prebuilt/*/bin"))
        android_sdk = "swift-6.3.2-RELEASE_android"
        if next((line.strip() for line in metadata["swift_sdks"].splitlines() if "android" in line), None) != android_sdk:
            parser.error(f"the first installed Android Swift SDK must be {android_sdk}")
        android_triple = "aarch64-unknown-linux-android28"
        sdk_config = output("swift", "sdk", "configure", android_sdk, android_triple, "--show-configuration")
        static_resources = re.search(r"^swiftStaticResourcesPath: (.+)$", sdk_config, re.M)[1]
        metadata["android_sdk_configuration"] = sdk_config
    (result / "meta.json").write_text(json.dumps(metadata, indent=2) + "\n")

    def build(index, phase, round_number):
        native = index == len(binaries)
        root = result / f"mode-{index}"
        work = root / "work"
        evidence = root / "evidence" / f"{round_number:02d}-{phase}"
        evidence.mkdir(parents=True)
        env = dict(os.environ, STRUO_CHANGE_TRACKER="0", STRUO_CACHE_PROVIDER="local",
                   RUST_LOG="off", STRUO_LOG="debug", XDG_CACHE_HOME=str(root / "cache"),
                   XDG_STATE_HOME=str(root / "state"))
        if not args.android:
            env["HOME"] = str(root / "home")
            env["XDG_CONFIG_HOME"] = str(root / "config")
            log_dir = root / "home/Library/Logs/Struo"
        else:
            log_dir = root / "state/struo/logs"
        before = set(log_dir.glob("*.log"))
        target = "shared/swift/SharedSwift" if args.android else "Main"
        if not native:
            argv = [binaries[index], "build", target, "--format", "json"]
        elif args.android:
            argv = ["swift", "build", "--product", "SharedSwift", "--swift-sdk", android_sdk,
                    "--triple", android_triple, "--jobs", "4", "-Xswiftc", "-resource-dir",
                    "-Xswiftc", static_resources, "-Xswiftc", "-static-stdlib",
                    "-Xlinker", "-z", "-Xlinker", "max-page-size=16384"]
        else:
            argv = ["swift", "build", "--product", "NativeMain"]
        start = time.monotonic_ns()
        run = subprocess.run(argv, cwd=work, env=env, capture_output=True)
        elapsed = time.monotonic_ns() - start
        (evidence / "stdout.txt").write_bytes(run.stdout)
        (evidence / "stderr.txt").write_bytes(run.stderr)
        run.check_returncode()
        if not native:
            logs = set(log_dir.glob("*.log")) - before
            if len(logs) != 1:
                raise RuntimeError(f"expected one new session log: {logs}")
            shutil.move(logs.pop(), evidence / "session.jsonl")
            build_result = json.loads(run.stdout)
            expected_cache = "hit" if phase == "no-op" else "miss"
            if build_result["cache"] != expected_cache:
                raise RuntimeError(f"expected {expected_cache}, got: {build_result}")
        value = 17 + round_number
        if args.android:
            library = work / (f".build/{android_triple}/debug/libSharedSwift.so" if native else
                              ".struo/out/shared/swift/SharedSwift/libSharedSwift.so")
            body = "$s11SharedSwift05struoA14GreetingLengths5Int32VyF"
            observed = output(llvm_bin / "llvm-objdump", f"--disassemble-symbols=struo_shared_greeting_length,{body}", library)
            wrapper, native_body = observed.split(f"<{body}>:", maxsplit=1)
            if ("<struo_shared_greeting_length>:" not in wrapper
                    or not re.search(rf"\bbl\s+0x[0-9a-f]+ <{re.escape(body)}>", wrapper)
                    or not re.fullmatch(rf"\s*[0-9a-f]+:\s+[0-9a-f]+\s+mov\s+w0, #0x{value:x}[^\n]*\n"
                                        r"\s*[0-9a-f]+:\s+[0-9a-f]+\s+ret\s*", native_body)):
                raise RuntimeError(f"expected AArch64 return value {value}: {observed}")
            needed = output(llvm_bin / "llvm-readelf", "-d", library)
            if re.search(r"NEEDED.*\[libswift", needed):
                raise RuntimeError(f"expected static Swift runtime linkage: {needed}")
            observed += "\n" + needed
        else:
            observed = output(work / (".build/debug/NativeMain" if native else ".struo/out/Main/Main"))
            expected = str(14 + round_number * 3)
        (evidence / "checked-output.txt").write_text(observed + "\n")
        if not args.android and observed != expected:
            raise RuntimeError(f"expected {expected}: {observed}")
        sample = {"mode": index, "phase": phase, "round": round_number, "ns": elapsed}
        with (result / "samples.jsonl").open("a") as rows:
            rows.write(json.dumps(sample) + "\n")
        print(json.dumps(sample), flush=True)
        return sample

    last_edit = {}

    def edit(index, number):
        work = result / f"mode-{index}" / "work"
        if args.android:
            # Swift's native incremental driver can skip same-second edits.
            if index in last_edit:
                time.sleep(max(0, last_edit[index] + 1.05 - time.monotonic()))
            (work / "shared/swift/Sources/Greeting.swift").write_text(
                f'@_cdecl("struo_shared_greeting_length")\n'
                f'public func struoSharedGreetingLength() -> Int32 {{ {17 + number} }}\n'
            )
            last_edit[index] = time.monotonic()
        else:
            (work / "Sources/Main/main.swift").write_text(
                f"import Foundation\nimport Left\nimport Right\n\nprint(left() + right() + {number})\n"
            )
            (work / "Sources/Left/Left.swift").write_text(
                f"import NativeValue\n\npublic func left() -> Int32 {{ NATIVE_VALUE + {2 * number} }}\n"
            )

    samples = []
    mode_count = len(binaries) + int(args.native)
    for index in range(mode_count):
        work = result / f"mode-{index}" / "work"
        shutil.copytree(fixture, work)
        subprocess.run(["git", "init", "-q", work], check=True)
        if args.android and index == len(binaries):
            (work / "Package.swift").write_text('''// swift-tools-version: 6.0
import PackageDescription
let package = Package(
    name: "AndroidNative",
    products: [.library(name: "SharedSwift", type: .dynamic, targets: ["SharedSwift"])],
    targets: [.target(name: "SharedSwift", path: "shared/swift/Sources")]
)
''')
        if args.implicit:
            manifest = work / "struo.star"
            manifest.write_text("\n".join(line for line in manifest.read_text().splitlines()
                                           if not line.lstrip().startswith(("explicit_modules =", "dependency_check ="))) + "\n")
        edit(index, 0)
        build(index, "seed", 0)
    for number in range(1, args.rounds + 1):
        order = list(range(mode_count))
        offset = (number - 1) % mode_count
        order = order[offset:] + order[:offset]
        for index in order:
            edit(index, number)
            samples.append(build(index, "edit", number))
            samples.append(build(index, "no-op", number))

    summary = {}
    for index in range(mode_count):
        summary[str(index)] = {}
        for phase in ("edit", "no-op"):
            values = sorted(row["ns"] / 1e9 for row in samples if row["mode"] == index and row["phase"] == phase)
            summary[str(index)][phase] = dict(median=statistics.median(values),
                                              p95=values[math.ceil(len(values) * .95) - 1], max=max(values))
    (result / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")


if __name__ == "__main__":
    main()
