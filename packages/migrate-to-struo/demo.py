"""Migrates a Bazel workspace to Struo and compares both builds.

    mise exec -- python3 packages/migrate-to-struo/demo.py [WORKSPACE] [--struo PATH]

Builds and tests WORKSPACE (default: the wordstats fixture) with Bazel,
migrates a copy with migrate-to-struo, builds and tests the copy with
Struo, then compares the binary's output on the same input, the file a
genrule writes by running the binary, and the test cases each tool ran.
Exits non-zero when anything differs. The workspace
itself is never written to.
"""

import argparse
import hashlib
import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from migrate_to_struo.workspace import migrate  # noqa: E402

FIXTURE = HERE.parents[1] / "fixtures" / "bazel_to_struo"
BINARY, BINARY_INPUT = "app/wordstats", "app/sample.txt"
# A genrule that runs the binary as a tool, and the file it writes.
GENRULE, GENRULE_OUTPUT = "app/sample_report", "sample_report.txt"
# Bazel --config name and the Struo select token MIGRATION.md maps it to.
CONFIGS = [(None, None), ("loud", "loud")]


def step(title):
    print(f"\n\033[1m==> {title}\033[0m", flush=True)


def run(argv, cwd, capture=False):
    print(f"$ {' '.join(argv)}", flush=True)
    result = subprocess.run(argv, cwd=cwd, text=True, capture_output=capture)
    if result.returncode != 0:
        if capture:
            print(result.stdout + result.stderr)
        sys.exit(f"command failed with exit {result.returncode}: {' '.join(argv)}")
    return result.stdout if capture else None


def tree_digest(root):
    digest = hashlib.sha256()
    for path in sorted(p for p in root.rglob("*") if p.is_file() and not p.is_symlink()):
        digest.update(path.relative_to(root).as_posix().encode() + b"\0" + path.read_bytes())
    return digest.hexdigest()


def bazel_cases(workspace):
    cases = {}
    for log in sorted((workspace / "bazel-testlogs").rglob("test.log")):
        target = log.parent.relative_to(workspace / "bazel-testlogs").as_posix()
        for name, status in re.findall(r"^test (\S+) \.\.\. (\w+)$", log.read_text(), re.M):
            cases[(target, name)] = "passed" if status == "ok" else status
    return cases


def struo_cases(workspace, targets):
    cases = {}
    for target in targets:
        results = json.loads((workspace / ".struo/out" / target / "test/test_results.json").read_text())
        for case in results["cases"]:
            cases[(target, case["name"])] = case["status"]
    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("workspace", nargs="?", type=Path, default=FIXTURE)
    parser.add_argument("--struo", default="struo", help="struo executable (default: on PATH)")
    parser.add_argument("--keep", action="store_true", help="keep the scratch directory")
    args = parser.parse_args()
    source = args.workspace.resolve()
    struo = shutil.which(args.struo) or sys.exit(f"{args.struo} not found; pass --struo")
    struo = str(Path(struo).absolute())
    before = tree_digest(source)
    scratch = Path(tempfile.mkdtemp(prefix="migrate-to-struo-"))
    bazel_dir, struo_dir = scratch / "bazel", scratch / "struo"
    bazelisk = ["bazelisk", f"--output_user_root={scratch / 'bazel-output'}"]
    shutil.copytree(source, bazel_dir, ignore=shutil.ignore_patterns("bazel-*"))

    step("Before: build and test with Bazel")
    package, name = BINARY.rsplit("/", 1)
    bazel_outputs = {}
    for config, _ in CONFIGS:
        run([*bazelisk, "build", f"//{package}:{name}"] + ([f"--config={config}"] if config else []), bazel_dir)
        bazel_outputs[config] = run([str(bazel_dir / "bazel-bin" / BINARY), BINARY_INPUT], bazel_dir, capture=True)
    run([*bazelisk, "test", "//crates/textstats:quick"], bazel_dir)
    bazel_quick = bazel_cases(bazel_dir)
    run([*bazelisk, "test", "//..."], bazel_dir)
    package, name = GENRULE.rsplit("/", 1)
    run([*bazelisk, "build", f"//{package}:{name}"], bazel_dir)
    bazel_report = (bazel_dir / "bazel-bin" / package / GENRULE_OUTPUT).read_text()
    bazel_formats = {}
    for platform in ("base", "short"):
        run([*bazelisk, "build", "//formats:format_name", f"--platforms=//formats:{platform}"], bazel_dir)
        bazel_formats[platform] = (bazel_dir / "bazel-bin/formats/format.txt").read_text().strip()

    step("Migrate a copy to Struo")
    print(f"$ python3 -m migrate_to_struo {source} --out {struo_dir}", flush=True)
    result = subprocess.run([sys.executable, "-m", "migrate_to_struo", str(source), "--out", str(struo_dir)], cwd=HERE, text=True)
    if result.returncode != 0:
        sys.exit("migration failed")
    for build in sorted(struo_dir.rglob("BUILD.bazel")):
        build.unlink()
    (struo_dir / "MODULE.bazel").unlink()
    for name in (".bazelversion", ".bazelrc"):
        (struo_dir / name).unlink(missing_ok=True)
    print("Removed the Bazel files from the migrated copy, so only struo.star describes the build.")

    step("After: build and test with Struo")
    validation = json.loads(run([struo, "query", "validate-workspace", "--format", "json"], struo_dir, capture=True))
    if not validation["valid"]:
        sys.exit(f"invalid migration: {validation['diagnostics']}")
    struo_outputs = {}
    for config, token in CONFIGS:
        built = run([struo, "build", BINARY] + (["--config", f"token={token}"] if token else []), struo_dir, capture=True)
        print(built, end="")
        binary = next(line.strip() for line in built.splitlines() if line.strip().endswith("/" + Path(BINARY).name))
        struo_outputs[config] = run([str(struo_dir / binary), BINARY_INPUT], struo_dir, capture=True)
    tests = [
        f"{p.path}/{name}" if p.path else name
        for p in migrate(source).packages
        for name, target in p.targets
        if target.kind == "rust_test"
    ]
    run([struo, "test", "crates/textstats/quick"], struo_dir)
    quick = [t for t in tests if (struo_dir / ".struo/out" / t / "test/test_results.json").exists()]
    struo_quick = struo_cases(struo_dir, quick)
    for target in tests:
        run([struo, "test", target], struo_dir)
    run([struo, "build", GENRULE], struo_dir)
    struo_report = (struo_dir / ".struo/out" / GENRULE / GENRULE_OUTPUT).read_text()
    struo_formats = {}
    for platform in bazel_formats:
        built = run([struo, "build", "formats/format_name", "--config", f"platform={platform}"], struo_dir, capture=True)
        output = next(line.strip() for line in built.splitlines() if line.strip().endswith("/format.txt"))
        struo_formats[platform] = (struo_dir / output).read_text().strip()

    step("Compare")
    failures = []
    if bazel_formats != struo_formats or bazel_formats["base"] == bazel_formats["short"]:
        failures.append(f"platform selection: Bazel {bazel_formats}, Struo {struo_formats}")
    else:
        print(f"platform selection: {struo_formats}")
    if not bazel_quick or bazel_quick != struo_quick:
        failures.append(f"quick suite: Bazel {bazel_quick}, Struo {struo_quick}")
    else:
        print(f"quick suite: {len(bazel_quick)} identical test cases")
    for config, token in CONFIGS:
        bazel_output, struo_output = bazel_outputs[config], struo_outputs[config]
        flags = f" (bazel --config={config}, struo --config token={token})" if config else ""
        print(f"{BINARY} {BINARY_INPUT}{flags}:")
        print("".join(f"    {line}\n" for line in struo_output.splitlines()), end="")
        if bazel_output == struo_output:
            print("  output: identical\n")
        else:
            failures.append(f"binary output differs{flags}")
            print(f"  output differs\n--- bazel\n{bazel_output}--- struo\n{struo_output}")
    print(f"{GENRULE} ({GENRULE_OUTPUT}, a genrule running {BINARY} as a tool):")
    print("".join(f"    {line}\n" for line in struo_report.splitlines()), end="")
    if bazel_report == struo_report:
        print("  output: identical\n")
    else:
        failures.append(f"{GENRULE} output differs")
        print(f"  output differs\n--- bazel\n{bazel_report}--- struo\n{struo_report}")
    bazel, migrated = bazel_cases(bazel_dir), struo_cases(struo_dir, tests)
    print(f"\n{'test case':<70} {'bazel':<8} struo")
    for key in sorted(set(bazel) | set(migrated)):
        b, s = bazel.get(key, "missing"), migrated.get(key, "missing")
        print(f"{key[0] + '::' + key[1]:<70} {b:<8} {s}")
        if b != s:
            failures.append(f"{key[0]} {key[1]}: bazel {b}, struo {s}")
    print(f"\n{len(bazel)} Bazel cases, {len(migrated)} Struo cases.")
    if tree_digest(source) != before:
        failures.append(f"{source} changed during the demo")
    else:
        print(f"{source} is unchanged.")

    if args.keep:
        print(f"Kept {scratch}")
    else:
        subprocess.run([*bazelisk, "shutdown"], cwd=bazel_dir, capture_output=True)
        shutil.rmtree(scratch, ignore_errors=True)
    if failures:
        sys.exit("FAILED:\n  " + "\n  ".join(failures))
    print("\033[1mBazel and Struo agree.\033[0m")


if __name__ == "__main__":
    main()
