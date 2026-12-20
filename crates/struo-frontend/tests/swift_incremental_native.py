"""Exercise Swift managed-state lowering through the real CLI on Linux.

This fixture uses native Linux Swift, not the Apple SDK resolver. It checks
retained objects, executable behavior, timestamp ambiguity and dirty recovery.
"""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--struo", type=Path, required=True)
parser.add_argument("--swiftc", type=Path, required=True)
args = parser.parse_args()
temporary = tempfile.TemporaryDirectory(prefix="struo-swift-managed-")
root = Path(temporary.name)
swiftc = args.swiftc.absolute()
struo = args.struo.absolute()
prelude = Path(__file__).parents[1] / "prelude"
module = (prelude / "common.star").read_text()
module += (prelude / "apple_incremental.star").read_text()
module += '''
def _apple_module_toolchain_identity(swiftc):
    return "native-probe-toolchain"
def _impl(ctx):
    sources = json_decode(host_file_read("sources.json"))
    flags = json_decode(host_file_read("flags.json"))
    out = ctx["build_dir"]
    outputs = [out + "/Demo.swiftmodule", out + "/Demo.swiftdoc", out + "/Demo-Swift.h"] + [out + "/" + src + ".o" for src in sources]
    filemap = out + "/map.json"
    write_path(filemap, _json_encode({src: {"object": out + "/" + src + ".o"} for src in sources}))
    action = _apple_incremental_action(ctx, {}, {}, {
        "argv": [SWIFTC, "-parse-as-library", "-module-name", "Demo", "-c", "-emit-module", "-emit-module-path", outputs[0], "-emit-objc-header", "-emit-objc-header-path", outputs[2], "-output-file-map", filemap, "-driver-show-incremental", "-j", "1"] + flags + sources,
        "inputs": sources + [filemap, "sources.json", "flags.json"], "outputs": outputs,
        "source_files": _action_source_files(sources), "identifier": "swift_module_compile_Demo",
        "create_dirs": [out], "sandbox": "off",
    })
    run_action(**action)
    return {}
native_swift_fixture = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
'''.replace("SWIFTC", json.dumps(str(swiftc)))
(root / "fixture.star").write_text(module)
(root / "struo.toml").write_text("[modules]\npaths = ['fixture.star']\n[local_execution_state]\nenabled = true\nmax_size = '512MiB'\n[[target]]\nname = 'app'\nkind = 'native_swift_fixture'\n")
(root / "sources.json").write_text('["Answer.swift", "Independent.swift"]')
(root / "flags.json").write_text('[]')
(root / "Answer.swift").write_text("public func answer() -> Int { 1 }\n")
(root / "Independent.swift").write_text("public func independent() -> Int { 100 }\n")
env = dict(os.environ, STRUO_CHANGE_TRACKER="0", HOME=str(root / "home"), XDG_CACHE_HOME=str(root / "home/cache"), XDG_CONFIG_HOME=str(root / "home/config"), XDG_STATE_HOME=str(root / "home/state"))
results = []

def build(name, fail=False):
    start = time.perf_counter()
    result = subprocess.run([str(struo), "--format", "json", "build", "app"], cwd=root, env=env, capture_output=True, text=True)
    (root / f"{name}.log").write_text(result.stdout + result.stderr)
    assert (result.returncode != 0) == fail, result.stdout + result.stderr
    results.append({"case": name, "seconds": time.perf_counter() - start, "exit": result.returncode})
    print(name, results[-1], flush=True)

def private(name):
    return next((root / ".struo/local-execution-state/data").glob("*/" + name))

def mtime(name):
    return private(name).stat().st_mtime_ns

def value(expected):
    out = root / ".struo/out/app"
    (root / "main.swift").write_text("import Demo\nprint(answer())\n")
    subprocess.run([str(swiftc), "-I", str(out), str(root / "main.swift"), str(out / "Answer.swift.o"), "-o", str(root / "app")], check=True, capture_output=True)
    assert subprocess.check_output([str(root / "app")], text=True).strip() == str(expected)

build("initial")
unchanged = mtime("Independent.swift.o")
time.sleep(1.1)
(root / "Answer.swift").write_text("public func answer() -> Int { 2 }\n")
build("body-edit")
assert mtime("Independent.swift.o") == unchanged
value(2)
old_time = (root / "Answer.swift").stat().st_mtime_ns
(root / "Answer.swift").write_text("public func answer() -> Int { 3 }\n")
os.utime(root / "Answer.swift", ns=(old_time, old_time))
build("preserved-mtime")
assert mtime("Independent.swift.o") != unchanged
value(3)
unchanged = mtime("Independent.swift.o")
same_tick = old_time // 1_000_000_000 * 1_000_000_000 + 999_999_999
(root / "Answer.swift").write_text("public func answer() -> Int { 4 }\n")
os.utime(root / "Answer.swift", ns=(same_tick, same_tick))
build("same-second")
assert mtime("Independent.swift.o") != unchanged
value(4)
(root / ".struo/out/app/Answer.swift.o").write_text("tampered")
time.sleep(1.1)
(root / "Answer.swift").write_text("public func answer() -> Int { 5 }\n")
build("public-tampering")
value(5)
(root / "Answer.swift").write_text("this is not Swift")
build("failure", fail=True)
(root / "Answer.swift").write_text("public func answer() -> Int { 6 }\n")
build("recovery")
value(6)
unchanged = mtime("Independent.swift.o")
(root / "flags.json").write_text('["-DCHANGED"]')
build("configuration-change")
assert mtime("Independent.swift.o") != unchanged
(root / "sources.json").write_text('["Answer.swift"]')
build("source-removal")
assert not (private("Answer.swift.o").parent / "Independent.swift.o").exists()
value(6)
print("PASS: real CLI Swift body edits reuse unrelated objects; timestamp ambiguity, tampering, failure, configuration and removal stay correct")
print(json.dumps({"root": str(root), "cases": results}, indent=2))
