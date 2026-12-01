#!/usr/bin/env python3
"""Compare dependency records from a selected Go probe with a standalone probe."""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "query-phase-profile"))
from check_package_lists import FIELDS

MODULE = "example.test/narrow"
LIB = MODULE + "/lib"
MISSING = "example.invalid/missing"
LEGACY_FIELDS = {"Standard", "ForTest", "IgnoredOtherFiles"}
FIXTURE = {
    "go.mod": f"module {MODULE}\n\ngo 1.24\n",
    "vendor/modules.txt": "",
    "main.go": f'package main\nimport _ "{LIB}"\nfunc main() {{}}\n',
    "main_test.go": 'package main\nimport "testing"\nfunc TestMainPackage(t *testing.T) {}\n',
    "lib/lib.go": "package lib\nconst Value = 1\n",
    "lib/extra.go": "//go:build extra\n\npackage lib\nconst Extra = 2\n",
    "lib/platform_windows.go": "package lib\nconst Windows = 3\n",
    "lib/arch_arm64.go": "package lib\nconst Arm64 = 4\n",
    "lib/cgo.go": 'package lib\nimport "C"\n',
    "lib/generated.go": "// Code generated for the fixture. DO NOT EDIT.\npackage lib\nconst Generated = 5\n",
    "lib/embedded.txt": "fixture data\n",
    "lib/embed.go": 'package lib\nimport _ "embed"\n//go:embed embedded.txt\nvar data string\n',
    "lib/internal_test.go": 'package lib\nimport "testing"\nfunc TestInternal(t *testing.T) {}\n',
    "lib/external_test.go": 'package lib_test\nimport "testing"\nfunc TestExternal(t *testing.T) {}\n',
}


def records(stream):
    decode = json.JSONDecoder().raw_decode
    result = {}
    while stream := stream.lstrip():
        record, end = decode(stream)
        path = record["ImportPath"]
        assert path not in result, path
        result[path] = record
        stream = stream[end:]
    return result


def compare(caller, standalone):
    pending = [LIB]
    closure = set()
    while pending:
        path = pending.pop()
        if path not in closure and path in caller:
            closure.add(path)
            pending.extend(caller[path].get("Imports", []))
    projected = {path: record for path, record in caller.items() if path in closure}
    shared = projected.keys() & standalone.keys()
    differences = {
        path: sorted(
            key
            for key in projected[path].keys() | standalone[path].keys()
            if projected[path].get(key) != standalone[path].get(key)
        )
        for path in sorted(shared)
        if projected[path] != standalone[path]
    }
    return {
        "caller_records": len(caller),
        "projected_records": len(projected),
        "standalone_records": len(standalone),
        "same_order": list(projected) == list(standalone),
        "only_projected": sorted(projected.keys() - standalone.keys()),
        "only_standalone": sorted(standalone.keys() - projected.keys()),
        "differing_fields": differences,
    }


def main(output, workspace):
    go = str(Path(shutil.which("go")).resolve())
    env = {key: os.environ[key] for key in ("HOME", "PATH")}
    env.update(GOENV="off", GOWORK="off", GOFLAGS="", GOTOOLCHAIN="local",
               CGO_ENABLED="0", GOPROXY="off", GOSUMDB="off", GOOS="linux", GOARCH="amd64")
    version = subprocess.check_output([go, "version"], cwd=workspace, env=env, text=True).strip()
    assert version.split()[2] == "go1.27.3", version
    for name, text in FIXTURE.items():
        path = workspace / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    cases = [
        ("plain", [], {}),
        ("tag", ["-tags=extra"], {}),
        ("env_tag", [], {"GOFLAGS": "-tags=extra"}),
        ("windows", [], {"GOOS": "windows"}),
        ("arm64", [], {"GOARCH": "arm64"}),
        ("cgo", [], {"CGO_ENABLED": "1"}),
        ("tests", ["-test"], {}),
        ("pgo", [], {}),
        ("missing", [], {}),
    ]
    report = {"go": version, "cases": {}}
    for name, flags, overrides in cases:
        if name == "pgo":
            (workspace / "default.pgo").touch()
        if name == "missing":
            (workspace / "lib/lib.go").write_text(f'package lib\nimport _ "{MISSING}"\n')
        report["cases"][name] = {"env": overrides, "commands": {}}
        result = []
        for mode, pattern in [("caller", "."), ("standalone", "./lib")]:
            argv = [go, "list", "-mod=vendor", "-e", "-json=" + FIELDS, "-deps", *flags, pattern]
            process = subprocess.run(argv, cwd=workspace, env=env | overrides, text=True,
                                     capture_output=True, check=True)
            (output / f"{name}-{mode}.json").write_text(process.stdout)
            (output / f"{name}-{mode}.stderr").write_text(process.stderr)
            report["cases"][name]["commands"][mode] = argv
            result.append(records(process.stdout))
            projected = argv.copy()
            projected[4] = "-json=" + ",".join(field for field in FIELDS.split(",") if field not in LEGACY_FIELDS)
            smaller = subprocess.run(projected, cwd=workspace, env=env | overrides, text=True,
                                     capture_output=True, check=True)
            (output / f"{name}-{mode}-smaller.json").write_text(smaller.stdout)
            (output / f"{name}-{mode}-smaller.stderr").write_text(smaller.stderr)
            observed = records(smaller.stdout)
            assert list(observed) == list(result[-1]), (name, mode, "order")
            assert observed == {
                key: {field: value for field, value in record.items() if field not in LEGACY_FIELDS}
                for key, record in result[-1].items()
            }, (name, mode, "consumed fields")
            assert smaller.stderr == process.stderr, (name, mode, "stderr")
            report["cases"][name]["commands"][mode + "-smaller"] = projected
        report["cases"][name].update(compare(*result))
        if name == "pgo":
            (workspace / "default.pgo").unlink()
        if name == "missing":
            report["cases"][name]["missing_diagnostics"] = [r[MISSING]["Error"] for r in result]
    (output / "summary.json").write_text(json.dumps(report, indent=2) + "\n")
    for path in sorted(output.iterdir()):
        with (output / "SHA256SUMS").open("a") as checksums:
            print(hashlib.sha256(path.read_bytes()).hexdigest(), path.name, file=checksums)


if __name__ == "__main__":
    output = Path(sys.argv[1]).resolve()
    output.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as temp:
        main(output, Path(temp))
