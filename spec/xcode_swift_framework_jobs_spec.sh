#shellcheck shell=bash

Describe 'Native Xcode Swift framework jobs'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find swiftc >/dev/null 2>&1
  }

  build_frameworks() {
    local jobs=$1 framework
    shift
    "$SPEC_PYTHON3" "$REPO_ROOT/fixtures/xcode_swift_framework_jobs/generate.py" "$WORKSPACE" spec --platform macos "$@" || return
    STRUO_CHANGE_TRACKER=0 STRUO_LOG=struo_core::resources::pool=debug \
      struo --cpu-limit "$jobs" --memory-limit 16GiB -vv build Sample > "$SPEC_ROOT/build.out" 2> "$SPEC_ROOT/build.err" || {
        cat "$SPEC_ROOT/build.out" "$SPEC_ROOT/build.err" >&2
        return 1
      }
    DYLD_FRAMEWORK_PATH="$WORKSPACE/.struo/out/Catalog:$WORKSPACE/.struo/out/Metrics" \
      "$WORKSPACE/.struo/out/Sample/Sample" || return

    for framework in Catalog Metrics; do
      struo --format json query target "$framework" > "$SPEC_ROOT/$framework.json" || return
    done
    "$SPEC_PYTHON3" - "$SPEC_ROOT" "$WORKSPACE/.struo/out" "$jobs" "$(struo_log_dir)"/*.log <<'PY'
import json
from pathlib import Path
import sys

spec, output = map(Path, sys.argv[1:3])
catalog_jobs = int(sys.argv[3])
for module, jobs, count in [('Catalog', catalog_jobs, 33), ('Metrics', 1, 2)]:
    flags = json.loads((spec / f'{module}.json').read_text())['attrs']['swift_flags']
    assert [flag for flag in flags if flag.startswith('-j')] == [f'-j{jobs}'], (module, flags)
    objects = list((output / module / 'Objects/Swift').glob('*.o'))
    assert len(objects) == count, (module, objects)
    bundle = output / module / f'{module}.framework'
    assert (bundle / module).is_file()
    assert (bundle / 'Headers' / f'{module}-Swift.h').is_file()
    swiftmodules = list((bundle / 'Modules' / f'{module}.swiftmodule').glob('*.swiftmodule'))
    assert len(swiftmodules) == 1
    assert swiftmodules[0].with_suffix('.swiftdoc').is_file()

reservations = []
for path in sys.argv[4:]:
    for line in Path(path).read_text().splitlines():
        fields = json.loads(line)['fields']
        if fields.get('message') == 'resource request acquired' and fields['request_memory_bytes'] == 4 * 1024**3:
            reservations.append(fields['request_cpu_slots'])
assert sorted(reservations) == [1, 1, 1, catalog_jobs], reservations
PY
  }

  build_chain() {
    "$SPEC_PYTHON3" "$REPO_ROOT/fixtures/xcode_swift_framework_jobs/generate.py" "$WORKSPACE" chain-spec --platform macos || return
    STRUO_CHANGE_TRACKER=0 struo --cpu-limit 5 --memory-limit 16GiB build Sample > "$SPEC_ROOT/chain.log" 2>&1 || {
      cat "$SPEC_ROOT/chain.log" >&2
      return 1
    }
    DYLD_FRAMEWORK_PATH="$WORKSPACE/.struo/out/Catalog:$WORKSPACE/.struo/out/Metrics" \
      "$WORKSPACE/.struo/out/Sample/Sample" || return
    "$SPEC_PYTHON3" - "$WORKSPACE/Catalog/Model0000.swift" <<'PY'
from pathlib import Path
import sys

source = Path(sys.argv[1])
source.write_text(source.read_text().replace('Model32.weight + Model1.weight', 'Model32.weight + Model1.weight + 1'))
PY
    STRUO_CHANGE_TRACKER=0 struo --cpu-limit 5 --memory-limit 16GiB build Sample > "$SPEC_ROOT/chain.log" 2>&1 || {
      cat "$SPEC_ROOT/chain.log" >&2
      return 1
    }
    DYLD_FRAMEWORK_PATH="$WORKSPACE/.struo/out/Catalog:$WORKSPACE/.struo/out/Metrics" \
      "$WORKSPACE/.struo/out/Sample/Sample"
  }

  build_covered_frameworks() {
    local mode=$1
    "$SPEC_PYTHON3" "$REPO_ROOT/fixtures/xcode_swift_framework_jobs/generate.py" "$WORKSPACE" spec --platform macos || return
    "$SPEC_PYTHON3" - "$WORKSPACE" "$mode" <<'PY'
from pathlib import Path
import sys

root = Path(sys.argv[1])
flags = '-profile-generate -profile-coverage-mapping'
if sys.argv[2] == 'response':
    (root / 'Outer.rsp').write_text('@Inner.rsp\n')
    (root / 'Inner.rsp').write_text(flags + '\n')
    flags = '@Outer.rsp'
project = root / 'Sample.xcodeproj/project.pbxproj'
project.write_text(project.read_text().replace('PRODUCT_NAME = Catalog;', f'PRODUCT_NAME = Catalog; OTHER_LDFLAGS = "{flags}";'))
PY
    STRUO_CHANGE_TRACKER=0 struo --cpu-limit 5 --memory-limit 16GiB build Sample > "$SPEC_ROOT/coverage.log" 2>&1 || {
      cat "$SPEC_ROOT/coverage.log" >&2
      return 1
    }
    LLVM_PROFILE_FILE="$SPEC_ROOT/coverage-%m.profraw" \
      DYLD_FRAMEWORK_PATH="$WORKSPACE/.struo/out/Catalog:$WORKSPACE/.struo/out/Metrics" \
      "$WORKSPACE/.struo/out/Sample/Sample" || return
    xcrun llvm-profdata merge -sparse "$SPEC_ROOT"/*.profraw -o "$SPEC_ROOT/coverage.profdata" || return
    xcrun llvm-cov export "$WORKSPACE/.struo/out/Catalog/Catalog.framework/Catalog" \
      -instr-profile="$SPEC_ROOT/coverage.profdata" > "$SPEC_ROOT/coverage.json" || return
    "$SPEC_PYTHON3" - "$SPEC_ROOT/coverage.json" <<'PY'
import json
from pathlib import Path
import sys

data = json.loads(Path(sys.argv[1]).read_text())['data']
files = [file for unit in data for file in unit['files'] if Path(file['filename']).parts[-2:] == ('Catalog', 'Model0000.swift')]
assert len(files) == 1, [file['filename'] for unit in data for file in unit['files']]
assert files[0]['summary']['functions']['covered'] > 0, files
assert files[0]['summary']['lines']['covered'] > 0, files
PY
  }

  incremental_framework() {
    "$SPEC_PYTHON3" "$REPO_ROOT/fixtures/xcode_swift_framework_jobs/generate.py" "$WORKSPACE" spec --platform macos || return
    echo 'local_execution_state(enabled = True, max_size = "2GiB")' > "$WORKSPACE/struo.star"
    "$SPEC_PYTHON3" - "$STRUO_BIN" "$WORKSPACE" <<'PY'
import os
from pathlib import Path
import shutil
import subprocess
import sys

binary, workspace = sys.argv[1:]
os.chdir(workspace)
out = Path('.struo/out')
source = Path('Catalog/Model0000.swift')
original = source.read_text()
expression = 'Model32.weight + Model1.weight'

def build(delta, second, attribute='', body=None):
    text = original.replace(expression, body or f'{expression} + {delta}')
    source.write_text(text.replace('public static func adjacentWeight', attribute + 'public static func adjacentWeight'))
    os.utime(source, (second, second))
    result = subprocess.run([binary, 'build', 'Sample'], capture_output=True, text=True)
    assert result.returncode == 0, result.stdout + result.stderr
    env = dict(os.environ, DYLD_FRAMEWORK_PATH=f'{out}/Catalog:{out}/Metrics')
    actual = subprocess.check_output([out / 'Sample/Sample'], env=env, text=True)
    assert int(actual) == 39 + delta, actual
    subprocess.run(['codesign', '--verify', out / 'Catalog/Catalog.framework'], check=True)

def interface():
    bundle = out / 'Catalog/Catalog.framework'
    return {p.relative_to(bundle): p.read_bytes() for sub in ['Headers', 'Modules']
            for p in (bundle / sub).rglob('*') if p.is_file()}

build(0, 100)
state = Path('.struo/local-execution-state/data')
family, = state.glob('*/0.o')
other = family.with_name('1.o')
before = other.stat().st_mtime_ns
snapshot, = state.glob('*/module.json')
stamp = snapshot.stat().st_mtime_ns
initial = interface()
build(1, 101)
assert other.stat().st_mtime_ns == before
assert snapshot.stat().st_mtime_ns == stamp and interface() == initial
build(2, 101)
assert other.stat().st_mtime_ns != before
shutil.rmtree(out)
build(1, 101)
build(30, 102, body=f'let sum = {expression}\n        return sum + 30')
assert snapshot.stat().st_mtime_ns == stamp and interface() == initial
product = snapshot.with_name('product-0')
product.rename(snapshot.with_name('saved'))
product.symlink_to('saved')
build(4, 103)
assert not product.is_symlink() and snapshot.stat().st_mtime_ns != stamp
assert interface() == initial
product.write_bytes(b'broken')
build(5, 104)
assert interface() == initial
build(6, 105, '@_alwaysEmitIntoClient ')
serialized = interface()
assert serialized != initial
build(7, 106, '@_alwaysEmitIntoClient ')
assert interface() != serialized
build(8, 107)
assert interface() == initial
build(1000000000000000000, 108)
source.write_text(source.read_text().replace('1000000000000000000', '9223372036854775808'))
os.utime(source, (109, 109))
failed = subprocess.run([binary, 'build', 'Sample'], capture_output=True, text=True)
assert failed.returncode != 0 and 'overflow' in (failed.stdout + failed.stderr).lower(), failed
build(1000000000000000001, 110)
assert interface() == initial
stamp = snapshot.stat().st_mtime_ns
build(9, 111, body=f'struct Local {{ static let delta = 9 }}\n        return {expression} + Local.delta')
assert snapshot.stat().st_mtime_ns != stamp
Path('struo.star').write_text('')
shutil.rmtree(out)
build(1000000000000000001, 110)
assert interface() == initial
PY
  }

  It 'reuses unchanged Swift objects and signs the latest framework after a timestamp collision and cache replay'
    Skip if 'requires Xcode' xcode_unavailable
    When call incremental_framework
    The status should be success
    The stderr should equal ''
  End

  It 'preserves framework profile counters and coverage mappings from direct linker settings'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_covered_frameworks inline
    The status should be success
    The output should equal '39'
    The stderr should equal ''
  End

  It 'preserves framework profile counters and coverage mappings from nested linker response files'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_covered_frameworks response
    The status should be success
    The output should equal '39'
    The stderr should equal ''
  End

  It 'builds the same framework-backed program while budgeting the larger target for two jobs'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_frameworks 2
    The status should be success
    The output should equal '39'
    The stderr should equal ''
  End

  It 'honors a job count authored in Other Swift Flags'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_frameworks 3 --catalog-jobs 3
    The status should be success
    The output should equal '39'
    The stderr should equal ''
  End

  It 'links a Swift framework chain and reflects an implementation edit in the dependent program'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_chain
    The status should be success
    The line 1 of output should equal '98'
    The line 2 of output should equal '100'
    The stderr should equal ''
  End
End
