# shellcheck shell=bash

Describe 'JavaScript package builds'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  node_unavailable() { ! command -v node >/dev/null 2>&1; }
  windows() { case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) return 0 ;; *) return 1 ;; esac; }
  root_user() { [ "$(id -u)" = 0 ]; }

  prepare_javascript_builds() {
    cat > "$WORKSPACE/package.json" <<'EOF'
{"scripts":{"build":"node build.cjs"}}
EOF
    cat > "$WORKSPACE/package-lock.json" <<'EOF'
{"lockfileVersion":3,"packages":{"":{"scripts":{"build":"node build.cjs"}}}}
EOF
    cat > "$SPEC_ROOT/npm" <<'EOF'
#!/bin/sh
case "$1" in
  --version) echo 11.0.0 ;;
  run) node build.cjs ;;
  *) exit 1 ;;
esac
EOF
    chmod +x "$SPEC_ROOT/npm"
    cat > "$WORKSPACE/build.cjs" <<'EOF'
const { mkdirSync, writeFileSync, readFileSync } = require('node:fs')
const { tmpdir } = require('node:os')
const { basename, dirname, join } = require('node:path')
const fixture = basename(dirname(process.cwd().split('/.struo/')[0]))
const temp = join(tmpdir(), `struo-build-test-${fixture}`)
writeFileSync(temp, readFileSync('build.cjs'), { flag: 'wx' })
console.log(`StruoTemporaryProbe=${tmpdir()}`)
mkdirSync('dist')
writeFileSync('dist/result', 'ok')
EOF
    cat > "$WORKSPACE/struo.toml" <<'EOF'
[[target]]
name = "Dependencies"
kind = "javascript_dependencies"
[target.attrs]
resolver_inputs = ["package.json", "package-lock.json"]

[[target]]
name = "First"
kind = "javascript_build"
deps = ["node_modules"]
srcs = ["build.cjs"]
[target.attrs]
script = "build"
outputs = ["dist"]

[[target]]
name = "Second"
kind = "javascript_build"
deps = ["node_modules"]
srcs = ["build.cjs"]
[target.attrs]
script = "build"
outputs = ["dist"]
EOF
  }

  check_javascript_temp_dirs() {
    export PATH="$SPEC_ROOT:$PATH"
    struo -vv build --all > "$SPEC_ROOT/build.log" 2>&1 || { cat "$SPEC_ROOT/build.log" >&2; return 1; }
    test "$(cat "$WORKSPACE/.struo/out/First/project/dist/result")" = ok || return
    test "$(cat "$WORKSPACE/.struo/out/Second/project/dist/result")" = ok || return
    sed -n 's/^.*StruoTemporaryProbe=//p' "$SPEC_ROOT/build.log" | sort -u > "$SPEC_ROOT/temp-dirs"
    test "$(wc -l < "$SPEC_ROOT/temp-dirs" | tr -d ' ')" = 2 || return
    while IFS= read -r directory; do
      test ! -e "$directory" || return
    done < "$SPEC_ROOT/temp-dirs"
    rm -r "$WORKSPACE/.struo/out/First/project/dist" || return
    struo --format json query validate-actions First > "$SPEC_ROOT/validation.json" &&
      python3 -c 'import json, sys; r = json.load(sys.stdin); assert r["valid"] and any(a["identifier"] == "First:javascript-build" and a["valid"] and not any("not validated" in text for text in a.get("limitations", [])) for a in r["actions"])' \
        < "$SPEC_ROOT/validation.json" || {
      cat "$SPEC_ROOT/validation.json" >&2
      return 1
    }
    # Force a cache miss for both targets; a prior invocation must not poison it.
    printf '\n// another action key\n' >> "$WORKSPACE/build.cjs"
    struo build --all > "$SPEC_ROOT/build.log" 2>&1 || { cat "$SPEC_ROOT/build.log" >&2; return 1; }
  }

  It 'isolates the Node temporary directory for each package build'
    Skip if 'Node.js not installed' node_unavailable
    Skip if 'Unix temporary-directory isolation only' windows
    prepare_javascript_builds

    When call check_javascript_temp_dirs
    The status should be success
  End

  check_readonly_temp() {
    export PATH="$SPEC_ROOT:$PATH"
    cat >> "$WORKSPACE/build.cjs" <<'EOF'
const { chmodSync } = require('node:fs')
const readonly = join(tmpdir(), `struo-readonly-${fixture}`)
mkdirSync(readonly)
writeFileSync(join(readonly, 'file'), '')
chmodSync(readonly, 0o555)
EOF
    status=0
    struo -vv build First > "$SPEC_ROOT/build.log" 2>&1 || status=$?
    temp_dir=$(sed -n 's/^.*StruoTemporaryProbe=//p' "$SPEC_ROOT/build.log" | head -1)
    readonly="$temp_dir/struo-readonly-$(basename "$SPEC_ROOT")"
    if [ -n "$temp_dir" ] && [ -d "$readonly" ]; then
      chmod u+w "$readonly"
      rm -rf "$readonly"
      rm -f "$temp_dir/struo-build-test-$(basename "$SPEC_ROOT")"
      case "$(basename "$temp_dir")" in struo-js-*) rmdir "$temp_dir" ;; esac
    fi
    [ "$status" = 0 ] && grep -q 'Could not remove Struo temporary directory' "$SPEC_ROOT/build.log" &&
      test "$(cat "$WORKSPACE/.struo/out/First/project/dist/result")" = ok
  }

  It 'keeps the build result when temporary-directory cleanup fails'
    Skip if 'Node.js not installed' node_unavailable
    Skip if 'Unix temporary-directory isolation only' windows
    Skip if 'root can unlink from read-only directories' root_user
    prepare_javascript_builds

    When call check_readonly_temp
    The status should be success
  End
End
