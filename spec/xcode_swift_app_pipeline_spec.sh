#shellcheck shell=bash

Describe 'Native Xcode mixed Swift app pipeline'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --find swiftc >/dev/null 2>&1
  }

  build_sample() {
    (close_shellspec_fds
      STRUO_CHANGE_TRACKER=0 STRUO_LOG=struo=debug,struo_cli=debug \
        struo --cpu-limit 2 --memory-limit 16GiB --format json build Sample
    ) > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || {
      cat "$SPEC_ROOT/build.err" "$SPEC_ROOT/build.json" >&2
      return 1
    }
  }

  check_app() {
    local app="$WORKSPACE/.struo/out/Sample/Sample.app" platform
    platform=$(xcrun vtool -show-build "$app/Sample") || return
    [[ "$platform" == *IOSSIMULATOR* ]] || { printf '%s\n' "$platform" >&2; return 1; }
    [ "$(plutil -extract CFBundleExecutable raw -o - "$app/Info.plist")" = Sample ] || return
    codesign --verify --strict "$app" || return
  }

  check_mixed_symbols() {
    local retained=$1 dropped=$2 app="$WORKSPACE/.struo/out/Sample/Sample.app" symbol
    local symbols=('_OBJC_CLASS_$_SampleSwiftAPI' _sample_objc_roundtrip _sample_objc_step_0003 "$retained")
    xcrun nm -U -j "$app/Sample" > "$SPEC_ROOT/symbols" || return
    for symbol in "${symbols[@]}"; do
      grep -Fxq "$symbol" "$SPEC_ROOT/symbols" || { printf 'Missing symbol: %s\n' "$symbol" >&2; return 1; }
    done
    if grep -Fxq "$dropped" "$SPEC_ROOT/symbols"; then
      printf 'Unexpected retained symbol: %s\n' "$dropped" >&2
      return 1
    fi
  }

  check_swift_runpath() {
    local retained=$1 dropped=$2 app="$WORKSPACE/.struo/out/Sample/Sample.app"
    xcrun otool -l "$app/Sample" > "$SPEC_ROOT/load-commands" || return
    grep -Fq "path @loader_path/$retained (offset" "$SPEC_ROOT/load-commands" || return
    ! grep -Fq "path @loader_path/$dropped (offset" "$SPEC_ROOT/load-commands"
  }

  check_pipeline() {
    struo --format json query evidence Sample:build --limit 100 > "$SPEC_ROOT/evidence.json" || return
    "$SPEC_PYTHON3" - "$(struo_log_dir)" "$SPEC_ROOT/evidence.json" "$1" "$2" <<'PY'
import json
from pathlib import Path
import sys

logs, evidence_path = map(Path, sys.argv[1:3])
mixed = sys.argv[3] == 'mixed'
module, compile, link = (f'apple_application_{phase}_Sample' for phase in ('module', 'compile', 'link'))
phases = {compile, link}
if sys.argv[4] == 'batch':
    phases.add(module)
sessions = []
for log in sorted(logs.glob('*.log')):
    actions = {}
    with log.open() as stream:
        for line in stream:
            fields = json.loads(line)['fields']
            action = fields.get('identifier')
            if fields.get('message') == 'completed cacheable declared graph action' and action in phases:
                assert action not in actions, (log, action)
                actions[action] = fields
    if actions:
        assert actions.keys() == phases, (log, actions.keys())
        sessions.append(actions)

assert len(sessions) == 2, sessions
cold, edited = sessions
records = {record['action_digest']: record for record in json.loads(evidence_path.read_text())
           if record.get('input_fingerprint')}
for phase in phases:
    digest = cold[phase]['action_digest']
    record = records[digest]
    sources = {c['label'] for c in record['input_fingerprint']['components'] if c['category'] == 'source'}
    swift_count = sum(path.endswith('.swift') for path in sources)
    responses = {Path(path).name for path in sources if path.endswith('.rsp')}
    assert cold[phase]['cache'] == 'miss', cold[phase]
    if phase == link:
        assert swift_count == 0 and responses == {'Linker.rsp', 'LinkerFlags.rsp'}, sources
        assert edited[phase]['cache'] == 'miss' and edited[phase]['action_digest'] != digest, edited[phase]
    else:
        assert swift_count == 33 and not responses, (phase, sources)
        assert edited[phase]['cache'] == 'hit' and edited[phase]['action_digest'] == digest, edited[phase]
    if phase == module:
        assert any(Path(path).name == 'Sample-Swift.h' for path in record['outputs']) == mixed, record['outputs']
PY
  }

  build_app() {
    local mixed=$1 mode=$2
    shift 2
    "$SPEC_PYTHON3" "$REPO_ROOT/fixtures/xcode_swift_app_pipeline/generate.py" "$WORKSPACE" --small "$@" || return
    mv "$WORKSPACE/Linker.rsp" "$WORKSPACE/LinkerFlags.rsp" || return
    printf '%s\n' '@LinkerFlags.rsp' > "$WORKSPACE/Linker.rsp"
    local profile_flags='-profile-generate -profile-coverage-mapping'
    if [ "$mixed" = mixed ]; then
      printf '%s\n' "$profile_flags" >> "$WORKSPACE/LinkerFlags.rsp"
    fi
    struo --format json query target Sample > "$SPEC_ROOT/target.json" || return
    if [ "$mode" = batch ]; then
      jq -e '.attrs.swift_flags | map(select(startswith("-j"))) == ["-j2"]' "$SPEC_ROOT/target.json" >/dev/null || return
      if [ "$mixed" != mixed ]; then
        jq -e '.attrs.swift_flags | index(["-wmo", "-no-whole-module-optimization"]) != null' "$SPEC_ROOT/target.json" >/dev/null || return
      fi
    else
      jq -e '.attrs.swift_flags | index("-whole-module-optimization") != null' "$SPEC_ROOT/target.json" >/dev/null || return
    fi
    build_sample || return
    check_app || return
    if [ "$mixed" = mixed ]; then
      check_mixed_symbols _sample_response_marker_a _sample_response_marker_b || return
      printf '%s\n' '-Xlinker -u -Xlinker _sample_response_marker_b' "$profile_flags" > "$WORKSPACE/LinkerFlags.rsp"
    else
      check_swift_runpath Before After || return
      printf '%s\n' '-Xlinker -rpath -Xlinker @loader_path/After' > "$WORKSPACE/LinkerFlags.rsp"
    fi

    build_sample || return
    check_app || return
    if [ "$mixed" = mixed ]; then
      check_mixed_symbols _sample_response_marker_b _sample_response_marker_a || return
      local executable="$WORKSPACE/.struo/out/Sample/Sample.app/Sample"
      xcrun otool -l "$executable" > "$SPEC_ROOT/load-commands" || return
      grep -Eq 'sectname __llvm_prf_cnts$' "$SPEC_ROOT/load-commands" || return
      grep -Eq 'sectname __llvm_covmap$' "$SPEC_ROOT/load-commands" || return
    else
      check_swift_runpath After Before || return
    fi
    check_pipeline "$mixed" "$mode"
  }

  rebuild_sanitizer_response() {
    "$SPEC_PYTHON3" "$REPO_ROOT/fixtures/xcode_swift_app_pipeline/generate.py" "$WORKSPACE" --small --swift-only || return
    printf '%s\n' '@_cdecl("sample_sanitizer_read")' 'public func sampleSanitizerRead(_ pointer: UnsafePointer<Int32>) -> Int32 { pointer.pointee }' >> "$WORKSPACE/Sources/App.swift"
    printf '%s\n' '-sanitize=address -Xlinker -u -Xlinker _sample_sanitizer_read' > "$WORKSPACE/Linker.rsp"
    build_sample || return
    xcrun nm -u "$WORKSPACE/.struo/out/Sample/Sample.app/Sample" > "$SPEC_ROOT/instrumented-symbols" || return
    grep -q '___asan_report_' "$SPEC_ROOT/instrumented-symbols" || { cat "$SPEC_ROOT/instrumented-symbols" >&2; return 1; }
    printf '%s\n' instrumented
    printf '%s\n' '-Xlinker -u -Xlinker _sample_sanitizer_read' > "$WORKSPACE/Linker.rsp"
    build_sample || return
    xcrun nm -u "$WORKSPACE/.struo/out/Sample/Sample.app/Sample" > "$SPEC_ROOT/plain-symbols" || return
    ! grep -q '___asan_report_' "$SPEC_ROOT/plain-symbols" || return
    printf '%s\n' plain
  }

  build_with_instrumentation() {
    local mode=$1 product="$WORKSPACE/.struo/out/Sample" swift_object binary
    "$SPEC_PYTHON3" "$REPO_ROOT/fixtures/xcode_swift_app_pipeline/generate.py" \
      "$WORKSPACE" --small --resources --instrumentation "$mode" || return
    build_sample || return
    check_app || return
    check_mixed_symbols _sample_response_marker_a _sample_response_marker_b || return
    cmp "$WORKSPACE/Greeting.txt" "$product/Sample.app/Greeting.txt" || return
    [ -s "$product/Sample.app/Panel.nib" ] || return
    swift_object=$(jq -er '
      to_entries[] | select(.key | endswith("Sources/App.swift")) | .value.object
    ' "$product/Objects/output-file-map.json") || return
    for binary in "$product/Objects/Swift/${swift_object##*/}" \
        "$product/Objects/Sources_Step0000.m.o" "$product/Sample.app/Sample"; do
      if [ "$mode" = coverage ]; then
        xcrun otool -l "$binary" > "$SPEC_ROOT/load-commands" || return
        grep -Eq 'sectname __llvm_prf_cnts$' "$SPEC_ROOT/load-commands" || return
        grep -Eq 'sectname __llvm_covmap$' "$SPEC_ROOT/load-commands" || return
      else
        xcrun nm -u "$binary" > "$SPEC_ROOT/undefined-symbols" || return
        grep -q '___asan_report_' "$SPEC_ROOT/undefined-symbols" || return
      fi
    done
    if [ "$mode" = sanitizer ]; then
      xcrun otool -L "$product/Sample.app/Sample" > "$SPEC_ROOT/dylibs" || return
      grep -q 'libclang_rt.asan_iossim_dynamic.dylib' "$SPEC_ROOT/dylibs" || return
    fi
  }

  It 'links a covered Swift and Objective-C app with its XIB and signed resources'
    Skip if 'requires the Xcode iOS Simulator SDK' xcode_unavailable
    When call build_with_instrumentation coverage
    The status should be success
    The stderr should equal ''
  End

  It 'links the address sanitizer into a mixed app with both languages instrumented'
    Skip if 'requires the Xcode iOS Simulator SDK' xcode_unavailable
    When call build_with_instrumentation sanitizer
    The status should be success
    The stderr should equal ''
  End

  It 'instruments Swift objects from a response setting and recompiles when that setting is removed'
    Skip if 'requires the Xcode iOS Simulator SDK' xcode_unavailable
    When call rebuild_sanitizer_response
    The status should be success
    The line 1 of stdout should equal instrumented
    The line 2 of stdout should equal plain
    The stderr should equal ''
  End

  It 'instruments a signed mixed-language Simulator app and reuses Swift compilation after a linker-only edit'
    Skip if 'requires the Xcode iOS Simulator SDK' xcode_unavailable
    When call build_app mixed batch
    The status should be success
  End

  It 'relinks a Swift-only Simulator app without recompiling when later flags cancel WMO'
    Skip if 'requires the Xcode iOS Simulator SDK' xcode_unavailable
    When call build_app swift-only batch --swift-only
    The status should be success
  End

  It 'reuses a Swift-only whole-module compile when a nested response file changes'
    Skip if 'requires the Xcode iOS Simulator SDK' xcode_unavailable
    When call build_app swift-only whole-module --swift-only --whole-module
    The status should be success
  End
End
