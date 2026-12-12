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
        struo --cpu-limit "${2:-2}" --memory-limit 16GiB --format json build "${1:-Sample}"
    ) > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || {
      cat "$SPEC_ROOT/build.err" "$SPEC_ROOT/build.json" >&2
      return 1
    }
  }

  check_app() {
    local product="${1:-Sample}" app platform
    app="$WORKSPACE/.struo/out/$product/$product.app"
    platform=$(xcrun vtool -show-build "$app/$product") || return
    [[ "$platform" == *IOSSIMULATOR* ]] || { printf '%s\n' "$platform" >&2; return 1; }
    [ "$(plutil -extract CFBundleExecutable raw -o - "$app/Info.plist")" = "$product" ] || return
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

  check_swift_coverage() {
    xcrun otool -l "$1" > "$SPEC_ROOT/load-commands" || return
    if [ "${2:-covered}" = plain ]; then
      ! grep -Eq 'sectname __llvm_(prf_cnts|covmap)$' "$SPEC_ROOT/load-commands"
    else
      grep -Eq 'sectname __llvm_prf_cnts$' "$SPEC_ROOT/load-commands" || return
      grep -Eq 'sectname __llvm_covmap$' "$SPEC_ROOT/load-commands"
    fi
  }

  check_swift_asan() {
    xcrun nm -u "$1" > "$SPEC_ROOT/instrumented-symbols" || return
    grep -q '___asan_report_' "$SPEC_ROOT/instrumented-symbols" || { cat "$SPEC_ROOT/instrumented-symbols" >&2; return 1; }
  }

  add_sanitizer_read() {
    printf '%s\n' '@_cdecl("sample_sanitizer_read")' 'public func sampleSanitizerRead(_ pointer: UnsafePointer<Int32>) -> Int32 { pointer.pointee }' >> "$WORKSPACE/Sources/App.swift"
  }

  check_pipeline() {
    struo --format json query evidence Sample:build --limit 100 > "$SPEC_ROOT/evidence.json" || return
    "$SPEC_PYTHON3" - "$(struo_log_dir)" "$SPEC_ROOT/evidence.json" "$1" "$2" "$WORKSPACE" <<'PY'
import json
from pathlib import Path
import sys

logs, evidence_path = map(Path, sys.argv[1:3])
mixed = sys.argv[3] == 'mixed'
fixture_swift = {path.name for path in (Path(sys.argv[5]) / 'Sources').glob('*.swift')}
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
    swift = {Path(path).name for path in sources if path.endswith('.swift')}
    responses = {Path(path).name for path in sources if path.endswith('.rsp')}
    assert cold[phase]['cache'] == 'miss', cold[phase]
    if phase == link:
        assert not swift and responses == {'Linker.rsp', 'LinkerFlags.rsp'}, sources
        assert edited[phase]['cache'] == 'miss' and edited[phase]['action_digest'] != digest, edited[phase]
    else:
        assert swift == fixture_swift and not responses, (phase, sources)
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
      check_swift_coverage "$WORKSPACE/.struo/out/Sample/Sample.app/Sample" || return
    else
      check_swift_runpath After Before || return
    fi
    check_pipeline "$mixed" "$mode"
  }

  rebuild_sanitizer_response() {
    "$SPEC_PYTHON3" "$REPO_ROOT/fixtures/xcode_swift_app_pipeline/generate.py" "$WORKSPACE" --small --swift-only || return
    add_sanitizer_read || return
    printf '%s\n' '-sanitize=address -Xlinker -u -Xlinker _sample_sanitizer_read' > "$WORKSPACE/Linker.rsp"
    build_sample || return
    check_swift_asan "$WORKSPACE/.struo/out/Sample/Sample.app/Sample" || return
    printf '%s\n' instrumented
    printf '%s\n' '-Xlinker -u -Xlinker _sample_sanitizer_read' > "$WORKSPACE/Linker.rsp"
    build_sample || return
    xcrun nm -u "$WORKSPACE/.struo/out/Sample/Sample.app/Sample" > "$SPEC_ROOT/plain-symbols" || return
    ! grep -q '___asan_report_' "$SPEC_ROOT/plain-symbols" || return
    printf '%s\n' plain
  }

  check_attached_library_app() {
    local product=$1 executable="$WORKSPACE/.struo/out/$1/$1.app/$1"
    check_app "$product" || return
    xcrun otool -L "$executable" > "$SPEC_ROOT/dylibs" || return
    if [ "$product" = Sample ]; then
      grep -Fq '/usr/lib/libc++.1.dylib' "$SPEC_ROOT/dylibs" || return
      xcrun nm -U -j "$executable" > "$SPEC_ROOT/symbols" || return
      grep -Fxq '_sample_objcxx_value' "$SPEC_ROOT/symbols" || return
    else
      ! grep -Fq '/usr/lib/libc++.1.dylib' "$SPEC_ROOT/dylibs" || return
    fi
  }

  attached_library_pipeline() {
    local product=$1
    struo --format json query evidence "$product:build" --limit 100 > "$SPEC_ROOT/evidence.json" || return
    jq -er --arg executable "/$product.app/$product" '
      def inputs: [.input_fingerprint.components[]?.label];
      def outputs: (.outputs // {} | keys[]);
      def clang_object: endswith(".m.o") or endswith(".mm.o");
      map(select(any(.input_fingerprint.components[]?; .category == "action" and .label == "identifier"))) as $records
      | [$records[] | select(any(outputs; endswith($executable))) | inputs | select(any(.[]; clang_object))]
      | if any(.[]; any(.[]; endswith(".swift"))) then "combined compile and link"
        elif any(.[]; any(.[]; endswith("/Objects/Swift"))) and any($records[];
          any(outputs; endswith("/Objects/Swift")) and
          (inputs | any(.[]; endswith(".swift")) and all(.[]; clang_object | not))
        ) then "separate compile and link"
        else error("missing Swift object or mixed-language link action") end
    ' "$SPEC_ROOT/evidence.json"
  }

  generate_attached_library_app() {
    "$SPEC_PYTHON3" "$REPO_ROOT/fixtures/xcode_swift_app_pipeline/generate.py" "$WORKSPACE" --small --objcxx "$@"
  }

  build_attached_library_app() {
    local product=$1 mode="${2:-}" flags=()
    if [ "$mode" = asan ]; then
      flags=(--linker-response="-sanitize=address -Xlinker -u -Xlinker _sample_sanitizer_read")
    fi
    generate_attached_library_app "${flags[@]}" || return
    if [ "$mode" = asan ]; then
      add_sanitizer_read || return
    fi
    build_sample "$product" || return
    check_attached_library_app "$product" || return
    if [ "$mode" = asan ]; then
      check_swift_asan "$WORKSPACE/.struo/out/$product/$product.app/$product" || return
    fi
    attached_library_pipeline "$product"
  }

  last_swift_compile_miss() {
    jq -ser '
      map(.fields | select(.message == "completed cacheable declared graph action" and .identifier == "apple_application_compile_Sample"))
      | last | select(.cache == "miss") | .action_digest
    ' "$(struo_log_dir)"/*.log
  }

  rebuild_attached_library_coverage() {
    local executable="$WORKSPACE/.struo/out/Sample/Sample.app/Sample" plain covered restored
    generate_attached_library_app --linker-response='' || return
    build_sample || return
    check_swift_coverage "$executable" plain || return
    plain=$(last_swift_compile_miss) || return

    printf '%s\n' '-profile-generate -profile-coverage-mapping' > "$WORKSPACE/Linker.rsp"
    build_sample || return
    check_attached_library_app Sample || return
    check_swift_coverage "$executable" || return
    covered=$(last_swift_compile_miss) || return
    [ "$covered" != "$plain" ] || return

    # An exact revert can normally restore the first objects. Evict just that
    # action so this edit exercises compilation without making the build cold.
    struo --format json cache action forget "$plain" | jq -e '.removed' >/dev/null || return
    printf '\n' > "$WORKSPACE/Linker.rsp"
    build_sample || return
    check_swift_coverage "$executable" plain || return
    restored=$(last_swift_compile_miss) || return
    [ "$restored" = "$plain" ] || return
    attached_library_pipeline Sample
  }

  fail_after_swift_compile() {
    local clangxx tools="$SPEC_ROOT/tools" logs
    generate_attached_library_app || return
    clangxx=$(xcrun --sdk iphonesimulator --find clang++) || return
    logs=$(struo_log_dir) || return
    mkdir "$tools" || return
    printf '\n#error injected Objective-C++ compile failure\n' >> "$WORKSPACE/Sources/StepCxx.mm"

    # Wait for the executor to finish the Swift object action, not merely for
    # the compiler to create an object while the action is still running.
    {
      printf '#!/bin/bash\nlogs=%q\n' "$logs"
      cat <<'SH'
deadline=$((SECONDS + 30))
while (( SECONDS < deadline )); do
  for log in "$logs"/*.log; do
    if [ -f "$log" ] && /usr/bin/awk '
      /"message":"completed cacheable declared graph action"/ &&
      /"identifier":"apple_application_compile_Sample"/ { found = 1; exit }
      END { exit !found }
    ' "$log"; then
SH
      printf '      echo "Swift objects finished before Objective-C++ compilation" >&2\n      exec %q "$@"\n' "$clangxx"
      cat <<'SH'
    fi
  done
  /bin/sleep 0.1
done
echo 'timed out waiting for the Swift object action' >&2
exit 1
SH
    } > "$tools/clang++"
    {
      printf '#!/bin/bash\n'
      printf 'if [[ $* == "--sdk iphonesimulator --find clang++" ]]; then\n  printf "%%s\\n" %q\n' "$tools/clang++"
      printf 'else\n  exec /usr/bin/xcrun "$@"\nfi\n'
    } > "$tools/xcrun"
    chmod +x "$tools/clang++" "$tools/xcrun" || return
    PATH="$tools:$PATH" build_sample Sample 4
  }

  It 'links libc++ without making Swift objects wait for Objective-C++ objects'
    Skip if 'requires the Xcode iOS Simulator SDK' xcode_unavailable
    When call build_attached_library_app Sample
    The status should be success
    The stdout should equal 'separate compile and link'
    The stderr should equal ''
  End

  It 'keeps separate Swift objects for the Objective-C-only control'
    Skip if 'requires the Xcode iOS Simulator SDK' xcode_unavailable
    When call build_attached_library_app Control
    The status should be success
    The stdout should equal 'separate compile and link'
    The stderr should equal ''
  End

  It 'keeps Swift profiling and coverage in the split Objective-C++ app'
    Skip if 'requires the Xcode iOS Simulator SDK' xcode_unavailable
    When call rebuild_attached_library_coverage
    The status should be success
    The stdout should equal 'separate compile and link'
    The stderr should equal ''
  End

  It 'keeps the combined driver and address sanitizer in the Objective-C++ app'
    Skip if 'requires the Xcode iOS Simulator SDK' xcode_unavailable
    When call build_attached_library_app Sample asan
    The status should be success
    The stdout should equal 'combined compile and link'
    The stderr should equal ''
  End

  It 'fails the build when Objective-C++ compilation fails after Swift compilation'
    Skip if 'requires the Xcode iOS Simulator SDK' xcode_unavailable
    When call fail_after_swift_compile
    The status should not equal 0
    The stderr should include 'Swift objects finished before Objective-C++ compilation'
    The stderr should include 'injected Objective-C++ compile failure'
    The stderr should not include 'timed out waiting for the Swift object action'
    The path "$WORKSPACE/.struo/out/Sample/Sample.app/Sample" should not be file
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
