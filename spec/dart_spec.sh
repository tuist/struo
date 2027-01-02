# shellcheck shell=bash

Describe 'Dart packages'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  dart_unavailable() { ! command -v dart >/dev/null 2>&1; }
  node_unavailable() { ! command -v node >/dev/null 2>&1; }

  expect_skipped_project() {
    PATH="$SPEC_ROOT" struo query targets > "$SPEC_ROOT/query.log" 2>&1 || { cat "$SPEC_ROOT/query.log" >&2; return 1; }
    grep -q 'Dependencies (javascript_dependencies)' "$SPEC_ROOT/query.log" || return
    grep -q "Skipping Dart project.*$1" "$SPEC_ROOT/query.log" || return
    if grep -q 'dart_package' "$SPEC_ROOT/query.log"; then return 1; fi
    PATH="$SPEC_ROOT" struo build > "$SPEC_ROOT/build.log" 2>&1 || { cat "$SPEC_ROOT/build.log" >&2; return 1; }
    grep -q 'build Dependencies' "$SPEC_ROOT/build.log"
  }

  check_unrelated_build() {
    printf '%s\n' 'javascript_dependencies(name = "Dependencies", resolver_inputs = ["package.json", "package-lock.json"])' > "$WORKSPACE/struo.star"
    printf '{}\n' > "$WORKSPACE/package.json"
    printf '%s\n' '{"lockfileVersion":3,"packages":{"":{}}}' > "$WORKSPACE/package-lock.json"
    printf 'name: unrelated\n' > "$WORKSPACE/pubspec.yaml"
    struo build > "$SPEC_ROOT/unlocked.log" 2>&1 || { cat "$SPEC_ROOT/unlocked.log" >&2; return 1; }
    grep -q 'build Dependencies' "$SPEC_ROOT/unlocked.log" || return
    printf 'packages: {}\n' > "$WORKSPACE/pubspec.lock"
    mkdir -p "$WORKSPACE/test"
    printf 'void main() {}\n' > "$WORKSPACE/test/unrelated_test.dart"
    ln -s "$(command -v node)" "$SPEC_ROOT/node" || return
    PATH="$SPEC_ROOT" struo build > "$SPEC_ROOT/locked.log" 2>&1 || { cat "$SPEC_ROOT/locked.log" >&2; return 1; }
    grep -q 'build Dependencies' "$SPEC_ROOT/locked.log" || return
    mkdir -p "$WORKSPACE/lib" "$WORKSPACE/child"
    ln -s ../package.json "$WORKSPACE/lib/link" || return
    expect_skipped_project 'lib/link' || return
    rm "$WORKSPACE/lib/link"
    printf 'dependency_overrides: [\n' > "$WORKSPACE/pubspec_overrides.yaml"
    expect_skipped_project 'pubspec_overrides.yaml' || return
    rm "$WORKSPACE/pubspec_overrides.yaml"
    printf 'name: bad\377\n' > "$WORKSPACE/pubspec.yaml"
    expect_skipped_project 'YAML' || return
    printf 'name: [\n' > "$WORKSPACE/pubspec.yaml"
    expect_skipped_project 'YAML' || return
    printf 'name: unrelated\nworkspace: [./packages/*]\n' > "$WORKSPACE/pubspec.yaml"
    mkdir -p "$WORKSPACE/packages/ok"
    printf 'name: ok\nresolution: workspace\n' > "$WORKSPACE/packages/ok/pubspec.yaml"
    touch "$WORKSPACE/pubspec_overrides.yaml"
    ln -s ../package.json "$WORKSPACE/packages/metadata.json" || return
    struo query targets > "$SPEC_ROOT/valid.log" 2>&1 || return
    grep -q 'ok.check (dart_package)' "$SPEC_ROOT/valid.log" || return
    ln -s ../child "$WORKSPACE/packages/linked" || return
    expect_skipped_project 'packages/linked' || return
    printf 'name: unrelated\nworkspace: [child]\n' > "$WORKSPACE/pubspec.yaml"
    expect_skipped_project 'No pubspec.yaml' || return
    printf 'name: child\nworkspace: [nested]\n' > "$WORKSPACE/child/pubspec.yaml"
    expect_skipped_project 'Nested pub workspace' || return
    printf 'pub_workspace(name = "pub")\n' >> "$WORKSPACE/struo.star"
    if struo query targets > "$SPEC_ROOT/explicit.log" 2>&1; then return 1; fi
    grep -q 'Nested pub workspace' "$SPEC_ROOT/explicit.log"
  }

  It 'keeps unrelated builds and queries working unless an invalid project is explicitly declared'
    Skip if 'Node.js not installed' node_unavailable
    When call check_unrelated_build
    The status should be success
  End

  check_flutter_error() {
    printf 'name: mobile\nenvironment: {sdk: ^3.6.0}\ndependencies: {flutter: {sdk: flutter}}\n' > "$WORKSPACE/pubspec.yaml"
    if struo build > "$SPEC_ROOT/mobile.log" 2>&1; then return 1; fi
    grep -q 'Struo does not support Flutter projects' "$SPEC_ROOT/mobile.log" || return
    if struo lock > "$SPEC_ROOT/flutter.log" 2>&1; then return 1; fi
    grep -q 'flutter pub get' "$SPEC_ROOT/flutter.log" || return
    test ! -e "$WORKSPACE/struo.lock/pub" || return
    mkdir "$WORKSPACE/vendor" "$WORKSPACE/stub" || return
    mv "$WORKSPACE/pubspec.yaml" "$WORKSPACE/vendor/" || return
    printf 'name: app\nenvironment: {sdk: ^3.6.0}\ndependencies: {mobile: {path: vendor}}\n' > "$WORKSPACE/pubspec.yaml"
    if struo lock > "$SPEC_ROOT/local.log" 2>&1; then return 1; fi
    grep -q 'flutter pub get' "$SPEC_ROOT/local.log" || return
    printf 'name: flutter\nenvironment: {sdk: ^3.6.0}\n' > "$WORKSPACE/stub/pubspec.yaml"
    printf 'dependency_overrides: {flutter: {path: stub}}\n' > "$WORKSPACE/pubspec_overrides.yaml"
    struo lock > "$SPEC_ROOT/overridden.log" 2>&1
  }

  It 'rejects Flutter locking instead of proposing an empty resolution'
    When call check_flutter_error
    The status should be success
  End

  check_workspace_boundary() {
    mkdir -p "$WORKSPACE/pkgs/one" || return
    printf 'name: app\nenvironment: {sdk: ^3.11.0}\nworkspace: ["pkgs/*"]\n' > "$WORKSPACE/pubspec.yaml"
    printf 'name: one\nenvironment: {sdk: ^3.5.0}\nresolution: workspace\n' > "$WORKSPACE/pkgs/one/pubspec.yaml"
    printf 'name: stray\nenvironment: {sdk: ^3.5.0}\n' > "$WORKSPACE/pkgs/pubspec.yaml"
    if struo lock > "$SPEC_ROOT/stray.log" 2>&1; then return 1; fi
    grep -q 'pkgs/pubspec.yaml blocks workspace resolution' "$SPEC_ROOT/stray.log" || return
    rm "$WORKSPACE/pkgs/pubspec.yaml"
    struo lock > "$SPEC_ROOT/valid.log" 2>&1
  }

  It 'rejects an intervening pubspec before staging can hide it'
    When call check_workspace_boundary
    The status should be success
  End

  check_sdk_pin() {
    sdk="$WORKSPACE/struo.lock/pub/dart-sdk.toml"
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\n' > "$WORKSPACE/pubspec.yaml"
    printf '#!/bin/sh\necho "Dart SDK version: 3.8.1 (stable)"\n' > "$SPEC_ROOT/dart"
    chmod +x "$SPEC_ROOT/dart"
    PATH="$SPEC_ROOT" struo lock > "$SPEC_ROOT/first.log" 2>&1 || return
    grep -Fq '["3.8.1"]' "$sdk" || return
    printf '#!/bin/sh\necho "Dart SDK version: 3.9.2 (stable)"\n' > "$SPEC_ROOT/dart"
    PATH="$SPEC_ROOT" struo lock --check > "$SPEC_ROOT/check.log" 2>&1 || return
    if PATH="$SPEC_ROOT" struo build sample.check > "$SPEC_ROOT/mismatch.log" 2>&1; then return 1; fi
    grep -q 'Expected Dart SDK 3.8.1, found 3.9.2' "$SPEC_ROOT/mismatch.log" || return
    printf '["3.7.0"]\n' >> "$sdk"
    if PATH="$SPEC_ROOT" struo lock > "$SPEC_ROOT/conflict.log" 2>&1; then return 1; fi
    grep -q 'struo lock --update dart-sdk' "$SPEC_ROOT/conflict.log" || return
    PATH="$SPEC_ROOT" struo lock --update dart-sdk > "$SPEC_ROOT/update.log" 2>&1 || return
    grep -Fq '["3.9.2"]' "$sdk" || return
    printf 'dependencies: {path: ^1.9.0}\n' >> "$WORKSPACE/pubspec.yaml"
    PATH="$SPEC_ROOT" struo query targets > "$SPEC_ROOT/query.log" 2>&1 || return
    grep -q 'No dependency pins' "$SPEC_ROOT/query.log" || return
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\n' > "$WORKSPACE/pubspec.yaml"
    printf 'pub_workspace(name = "pub", sdk_version = "3.7.1")\n' > "$WORKSPACE/struo.star"
    PATH="$SPEC_ROOT" struo lock --update > "$SPEC_ROOT/declared.log" 2>&1 || return
    grep -Fq '["3.7.1"]' "$sdk"
  }

  It 'reuses the SDK pin across hosts until updated or overridden'
    When call check_sdk_pin
    The status should be success
  End

  check_transitive_pin() {
    pin="$WORKSPACE/struo.lock/pub/file.toml"
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\ndependencies: {package_config: 2.1.0, path: 1.8.2}\n' > "$WORKSPACE/pubspec.yaml"
    PATH="$SPEC_ROOT" struo lock > "$SPEC_ROOT/seed.log" 2>&1 || return
    test -s "$WORKSPACE/struo.lock/pub/dart-sdk.toml" || return
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\ndependencies: {package_config: 2.1.0, file: ">=6.0.0 <8.0.0"}\n' > "$WORKSPACE/pubspec.yaml"
    PATH="$SPEC_ROOT" struo lock > "$SPEC_ROOT/retain.log" 2>&1 || return
    grep -Fq '["1.8.2"]' "$WORKSPACE/struo.lock/pub/path.toml" || return
    grep -Fq '["6.1.4"]' "$pin" || return
    PATH="$SPEC_ROOT" struo lock --update file > "$SPEC_ROOT/named.log" 2>&1 || return
    grep -Fq '["6.1.4"]' "$pin" || return
    PATH="$SPEC_ROOT" struo lock --update file@7.0.1 > "$SPEC_ROOT/exact.log" 2>&1 || return
    grep -Fq '["7.0.1"]' "$pin" || return
    ! grep -Fq '["1.8.2"]' "$WORKSPACE/struo.lock/pub/path.toml"
  }

  It 'keeps a compatible pin when a direct dependency becomes transitive'
    When call check_transitive_pin
    The status should be success
  End

  check_native_resolution() {
    pin="$WORKSPACE/struo.lock/pub/file.toml"
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\ndependencies: {file: ">=6.1.0 <8.0.0", path: 1.8.2, collection: ">=1.15.0-nullsafety.5 <1.15.0"}\n' > "$WORKSPACE/pubspec.yaml"
    PATH="$SPEC_ROOT" struo lock > "$SPEC_ROOT/solve.log" 2>&1 || { cat "$SPEC_ROOT/solve.log" >&2; return 1; }
    grep -Fq '["6.1.4"]' "$pin" || return
    grep -Fq '["1.15.0-nullsafety.5"]' "$WORKSPACE/struo.lock/pub/collection.toml" || return
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\ndependencies: {file: 7.0.1, path: 1.8.2}\n' > "$WORKSPACE/pubspec.yaml"
    if PATH="$SPEC_ROOT" struo lock > "$SPEC_ROOT/conflict.log" 2>&1; then return 1; fi
    grep -q 'No compatible version of path' "$SPEC_ROOT/conflict.log" || return
    grep -Fq '["6.1.4"]' "$pin" || return
    printf 'dependency_overrides: {path: 1.8.2}\n' > "$WORKSPACE/pubspec_overrides.yaml"
    PATH="$SPEC_ROOT" struo lock > "$SPEC_ROOT/override.log" 2>&1 || return
    grep -Fq '["7.0.1"]' "$pin" || return
    test ! -e "$WORKSPACE/pubspec.lock" && test ! -e "$WORKSPACE/.dart_tool"
  }

  It 'backtracks and checks transitive constraints without a Dart installation'
    When call check_native_resolution
    The status should be success
  End

  check_constrained_suite() {
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\ndependencies: {meta: 1.16.0}\ndev_dependencies: {test: ">=1.30.0 <=1.34.0"}\n' > "$WORKSPACE/pubspec.yaml"
    PATH="$SPEC_ROOT" struo lock > "$SPEC_ROOT/resolve.log" 2>&1 || { cat "$SPEC_ROOT/resolve.log" >&2; return 1; }
    grep -Fq '["1.31.1"]' "$WORKSPACE/struo.lock/pub/test.toml" || return
    grep -Fq '["10.0.1"]' "$WORKSPACE/struo.lock/pub/analyzer.toml"
  }

  It 'reconsiders the test runner when its analyzer needs a newer meta package'
    When call check_constrained_suite
    The status should be success
  End

  check_lock() {
    pin="$WORKSPACE/struo.lock/pub/path.toml"
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\ndependency_overrides: {path: 1.9.0}\n' > "$WORKSPACE/pubspec.yaml"
    if struo build pub > "$SPEC_ROOT/missing.log" 2>&1; then return 1; fi
    grep -q 'struo lock' "$SPEC_ROOT/missing.log" || return
    dart pub get --directory="$WORKSPACE" > "$SPEC_ROOT/get.log" 2>&1 || return
    cp "$WORKSPACE/pubspec.lock" "$SPEC_ROOT/original"
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\ndependency_overrides: {path: ^1.9.0}\n' > "$WORKSPACE/pubspec.yaml"
    struo lock > "$SPEC_ROOT/import.log" 2>&1 || return
    grep -Fq '["1.9.0"]' "$pin" || return
    cp "$pin" "$SPEC_ROOT/old-pin"
    rm "$WORKSPACE/struo.lock/pub/dart-sdk.toml"
    if struo lock --check > "$SPEC_ROOT/legacy.log" 2>&1; then return 1; fi
    struo lock > "$SPEC_ROOT/migrate.log" 2>&1 || return
    test -s "$WORKSPACE/struo.lock/pub/dart-sdk.toml" || return
    cmp "$pin" "$SPEC_ROOT/old-pin" || return
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\ndependencies: {path: ^1.9.0}\n' > "$WORKSPACE/pubspec.yaml"
    struo lock --update path@1.9.1 > "$SPEC_ROOT/update.log" 2>&1 || return
    grep -Fq '["1.9.1"]' "$pin" || return
    cmp "$WORKSPACE/pubspec.lock" "$SPEC_ROOT/original" || return
    struo lock --check > "$SPEC_ROOT/check.log" 2>&1 || return
    rm "$WORKSPACE/pubspec.lock"
    struo build sample.check > "$SPEC_ROOT/build.log" 2>&1 || return
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\ndependencies: {path: 1.9.0}\n' > "$WORKSPACE/pubspec.yaml"
    if struo build sample.check > "$SPEC_ROOT/stale.log" 2>&1; then return 1; fi
    grep -q 'struo lock' "$SPEC_ROOT/stale.log" || return
    if struo lock --check > "$SPEC_ROOT/diff.log" 2>&1; then return 1; fi
    grep -Fq '["1.9.1"]' "$pin" || return
    cat "$SPEC_ROOT/old-pin" >> "$pin"
    struo lock > "$SPEC_ROOT/reconcile.log" 2>&1 || return
    cmp "$pin" "$SPEC_ROOT/old-pin" || return
    struo build sample.check > "$SPEC_ROOT/rebuild.log" 2>&1 || return
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\n' > "$WORKSPACE/pubspec.yaml"
    struo lock > "$SPEC_ROOT/remove.log" 2>&1 || return
    test ! -e "$pin" && test ! -e "$WORKSPACE/pubspec.lock"
  }

  It 'imports Pub once and reconciles Struo pins without rewriting the native lockfile'
    Skip if 'Dart SDK not installed' dart_unavailable
    When call check_lock
    The status should be success
  End

  check_path_override() {
    mkdir -p "$WORKSPACE/vendor/lib"
    printf 'name: path\nversion: 1.9.0\nenvironment: {sdk: ^3.6.0}\n' > "$WORKSPACE/vendor/pubspec.yaml"
    printf 'name: sample\nenvironment: {sdk: ^3.6.0}\ndependencies: {path: {path: vendor}}\n' > "$WORKSPACE/pubspec.yaml"
    dart pub get --directory="$WORKSPACE" > "$SPEC_ROOT/get.log" 2>&1 || return
    printf 'dependency_overrides: {path: 1.9.0}\n' > "$WORKSPACE/pubspec_overrides.yaml"
    struo lock > "$SPEC_ROOT/hosted.log" 2>&1 || return
    test -f "$WORKSPACE/struo.lock/pub/path.toml" || return
    struo build sample.check > "$SPEC_ROOT/build.log" 2>&1 || return
    rm "$WORKSPACE/pubspec_overrides.yaml"
    if struo build sample.check > "$SPEC_ROOT/stale.log" 2>&1; then return 1; fi
    struo lock > "$SPEC_ROOT/local.log" 2>&1 || return
    test ! -e "$WORKSPACE/struo.lock/pub/path.toml" || return
    struo build sample.check > "$SPEC_ROOT/local-build.log" 2>&1
  }

  It 'switches between a path dependency and a hosted override'
    Skip if 'Dart SDK not installed' dart_unavailable
    When call check_path_override
    The status should be success
  End

  check_workspace_override() {
    mkdir -p "$WORKSPACE/bin" || return
    dart pub unpack path@1.9.1 --no-resolve --output="$SPEC_ROOT" > "$SPEC_ROOT/unpack.log" 2>&1 || return
    mkdir "$WORKSPACE/member" || return
    cp -R "$SPEC_ROOT/path-1.9.1/lib" "$WORKSPACE/member/" || return
    printf 'name: path\nversion: 1.9.1\nenvironment: {sdk: ^3.6.0}\nresolution: workspace\n' > "$WORKSPACE/member/pubspec.yaml"
    printf 'name: app\nenvironment: {sdk: ^3.6.0}\ndependencies: {file: 7.0.1}\n' > "$WORKSPACE/pubspec.yaml"
    printf 'workspace: [member]\n' > "$WORKSPACE/pubspec_overrides.yaml"
    cat > "$WORKSPACE/bin/main.dart" <<'EOF'
import 'package:file/local.dart';
void main() => print(const LocalFileSystem().path.join('a', 'b'));
EOF
    struo lock > "$SPEC_ROOT/lock.log" 2>&1 || return
    test ! -e "$WORKSPACE/struo.lock/pub/path.toml" || return
    struo build app.main > "$SPEC_ROOT/compile.log" 2>&1 || { cat "$SPEC_ROOT/compile.log" >&2; return 1; }
    printf 'workspace: []\n' > "$WORKSPACE/pubspec_overrides.yaml"
    struo lock > "$SPEC_ROOT/relock.log" 2>&1 || return
    test -f "$WORKSPACE/struo.lock/pub/path.toml"
  }

  It 'compiles through a hosted dependency to an overridden workspace member'
    Skip if 'Dart SDK not installed' dart_unavailable
    When call check_workspace_override
    The status should be success
  End

  check_external_input() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/dart-console/." "$WORKSPACE/" || return
    printf 'original' > "$SPEC_ROOT/external"
    cat > "$WORKSPACE/test/greeting_test.dart" <<EOF
import 'dart:io';
import 'package:test/test.dart';
void main() {
  test('clean stage', () {
    final leftover = File('leftover');
    expect(leftover.existsSync(), isFalse);
    leftover.writeAsStringSync('from previous run');
  });
  test('external input', () => expect(File(r'$SPEC_ROOT/external').readAsStringSync(), 'original'));
}
EOF
    struo test > "$SPEC_ROOT/first.log" 2>&1 || { cat "$SPEC_ROOT/first.log" >&2; return 1; }
    struo test > "$SPEC_ROOT/clean.log" 2>&1 || { cat "$SPEC_ROOT/clean.log" >&2; return 1; }
    printf 'changed' > "$SPEC_ROOT/external"
    if struo test > "$SPEC_ROOT/second.log" 2>&1; then return 1; fi
    grep -q 'Actual:.*changed' "$WORKSPACE/.struo/out/greeting.test/test/dart.log"
  }

  It 'reruns a suite by default when only an undeclared external file changes'
    Skip if 'Dart SDK not installed' dart_unavailable
    When call check_external_input
    The status should be success
  End

  check_declared_inputs() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/dart-console/." "$WORKSPACE/" || return
    cat > "$WORKSPACE/struo.star" <<'EOF'
pub_workspace(name = "pub", cache_tests = ["greeting"], test_env_inherit = ["GREETING"], test_data = ["message.txt"])
EOF
    cat > "$WORKSPACE/test/greeting_test.dart" <<'EOF'
import 'dart:io';
import 'package:test/test.dart';
void main() {
  test('message', () => expect(File('message.txt').readAsStringSync(), Platform.environment['GREETING']));
}
EOF
    printf 'Hi' > "$WORKSPACE/message.txt"
    export GREETING=Hi
    struo test greeting.test > "$SPEC_ROOT/first.log" 2>&1 || { cat "$SPEC_ROOT/first.log" >&2; return 1; }
    struo test greeting.test > "$SPEC_ROOT/second.log" 2>&1 || return
    grep -q 'cache hit' "$SPEC_ROOT/second.log" || return
    export GREETING=Hello
    if struo test greeting.test > "$SPEC_ROOT/env.log" 2>&1; then return 1; fi
    grep -q 'Expected:.*Hello' "$WORKSPACE/.struo/out/greeting.test/test/dart.log" || return
    export GREETING=Hi
    printf 'Bye' > "$WORKSPACE/message.txt"
    if struo test greeting.test > "$SPEC_ROOT/data.log" 2>&1; then return 1; fi
    grep -q 'Actual:.*Bye' "$WORKSPACE/.struo/out/greeting.test/test/dart.log"
  }

  It 'reuses an opted-in suite until its declared environment or fixture changes'
    Skip if 'Dart SDK not installed' dart_unavailable
    When call check_declared_inputs
    The status should be success
  End
End
