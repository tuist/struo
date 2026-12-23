#!/usr/bin/env python3
import argparse
import hashlib
import json
import math
import os
import platform
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


def sha(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def setup(root, shellspec, workload):
    root.mkdir(parents=True)
    if workload == "shellspec":
        (root / "spec").mkdir()
        (root / ".shellspec").write_text("--format documentation\n")
        (root / "struo.star").write_text(f'''shellspec_test(
    name = "checks",
    srcs = ["spec/*_spec.sh"],
    shellspec = {json.dumps(str(shellspec))},
)
''')
    else:
        (root / "input").mkdir()
        for index in range(900):
            (root / f"input/{index:04}.txt").write_text(f"{index}\n")
        (root / "check.sh").write_text(
            '#!/bin/sh\n# struo input "input/*.txt"\ncat input/0000.txt\n'
        )


def edit(root, workload, value):
    if workload == "shellspec":
        (root / "spec/value_spec.sh").write_text(f"""Describe 'Orchestration benchmark'
  It 'returns value {value}'
    When call printf '%s' {value}
    The output should equal {value}
  End
End
""")
    else:
        (root / "input/0000.txt").write_text(f"{value}\n")


def invoke(binary, shellspec, root, workload, value, trace=None):
    if binary is None:
        command = ([str(shellspec), "spec/value_spec.sh"] if workload == "shellspec"
                   else ["/bin/sh", "check.sh"])
    else:
        command = [str(binary), "-C", str(root)]
        if workload == "shellspec":
            command += ["--format", "json", "test", "checks"]
        else:
            command += ["exec", "--", "/bin/sh", "check.sh"]
    if trace:
        command = ["strace", "-f", "-c", "-e", "trace=readlink,readlinkat",
                   "-o", str(trace), *command]
    home = root.parent / "home"
    home.mkdir(exist_ok=True)
    env = {"HOME": str(home), "PATH": "/usr/bin:/bin", "LC_ALL": "C",
           "STRUO_CACHE_PROVIDER": "local", "STRUO_CHANGE_TRACKER": "0"}
    start = time.perf_counter_ns()
    result = subprocess.run(command, env=env, cwd=root, text=True, capture_output=True)
    row = {"ns": time.perf_counter_ns() - start, "stdout": result.stdout,
           "stderr": result.stderr, "exit": result.returncode}
    assert row["exit"] == 0, row
    if workload == "shellspec" and binary is not None:
        output = root / ".struo/out/checks/test"
        row["report"] = json.loads((output / "test_results.json").read_text())
        log = (output / "shellspec.log").read_text()
        assert log == (output / "native_results.txt").read_text(), row
        assert f"returns value {value}" in log, row
        assert row["report"]["status"] == "passed", row
        assert [case["name"] for case in row["report"]["cases"]] == [f"returns value {value}"], row
    elif workload == "shellspec":
        assert f"returns value {value}" in row["stdout"], row
    else:
        assert row["stdout"] == f"{value}\n", row
    return row


def run(args, work):
    bins = {"before": args.before.resolve(), "after": args.after.resolve()}
    meta = {"platform": platform.platform(), "samples_per_cell": args.rounds,
            "before_rev": args.before_rev, "after_rev": args.after_rev,
            "cpu_count": os.cpu_count(), "binaries_sha256": {k: sha(v) for k, v in bins.items()},
            "shellspec_sha256": sha(args.shellspec), "shellspec_version": subprocess.check_output(
                [str(args.shellspec), "--version"], text=True).strip()}
    (args.output / "meta.json").write_text(json.dumps(meta, indent=2) + "\n")
    summary = {}
    modes = (*bins, "native")
    with (args.output / "samples.jsonl").open("w") as raw:
        for workload in ("shellspec", "script"):
            roots = {mode: work / workload / mode / "workspace" for mode in modes}
            rows = {}

            def sample(mode, scenario, value, round_number=None, trace=None):
                row = invoke(bins.get(mode), args.shellspec, roots[mode], workload, value, trace)
                print(json.dumps(dict(row, workload=workload, mode=mode, scenario=scenario,
                                      value=value, round=round_number)), file=raw, flush=True)
                if workload == "script" and mode in bins and scenario in ("noop", "edit"):
                    cache = "hit" if scenario == "noop" else "miss"
                    assert f"struo: cache {cache} " in row["stderr"], row
                if scenario in ("noop", "edit"):
                    rows.setdefault((scenario, mode), []).append(row["ns"] / 1e6)

            for mode, root in roots.items():
                setup(root, args.shellspec, workload)
                edit(root, workload, 0)
                sample(mode, "seed", 0)
            for scenario in ("noop", "edit"):
                for index in range(args.rounds):
                    order = tuple(bins) if index % 2 == 0 else tuple(reversed(bins))
                    value = index + 1 if scenario == "edit" else 0
                    order = (*order, "native") if index % 4 < 2 else ("native", *order)
                    for mode in order:
                        if scenario == "edit":
                            edit(roots[mode], workload, value)
                        sample(mode, scenario, value, index)
            for (scenario, mode), samples in rows.items():
                summary[f"{workload}/{scenario}/{mode}"] = {
                    "median_ms": statistics.median(samples),
                    "p95_ms": sorted(samples)[math.ceil(0.95 * len(samples)) - 1],
                }
            if args.trace:
                for mode in bins:
                    sample(mode, "trace", args.rounds,
                           trace=args.output / f"{workload}-{mode}.strace")
    (args.output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description="Paired local Struo shell orchestration benchmark")
    for name in ("before", "after", "shellspec", "output"):
        parser.add_argument(f"--{name}", required=True, type=Path)
    for name in ("before-rev", "after-rev"):
        parser.add_argument(f"--{name}", required=True)
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--trace", action="store_true")
    args = parser.parse_args()
    args.output = args.output.resolve()
    args.shellspec = args.shellspec.resolve()
    args.output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="struo-shell-bench-") as scratch:
        run(args, Path(scratch))


if __name__ == "__main__":
    main()
