#shellcheck shell=bash

Describe 'locked JavaScript dependencies'
  actual_node() { node -p process.execPath; }
  actual_npm() { npm --global root; }
  BeforeAll 'NODE_EXE=$(actual_node); NPM_ROOT=$(actual_npm); export NODE_EXE NPM_ROOT'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  build_locked_package() {
    ln -s "$WORKSPACE" "$SPEC_ROOT/linked-workspace"
    WORKSPACE="$SPEC_ROOT/linked-workspace"
    cat > "$WORKSPACE/package.json" <<'EOF'
{"name":"tiny-cli","version":"1.0.0","workspaces":["local"],"scripts":{"build":"node build.js"},"dependencies":{"local":"file:./local"}}
EOF
    mkdir "$WORKSPACE/local"
    printf '%s\n' '{"name":"local","version":"1.0.0"}' > "$WORKSPACE/local/package.json"
    printf '%s\n' 'module.exports = "installed from the lock"' > "$WORKSPACE/local/index.js"
    printf '%s\n' 'require("fs").writeFileSync("product.txt", require("local"))' > "$WORKSPACE/build.js"
    (cd "$WORKSPACE" && "$NODE_EXE" "$NPM_ROOT/npm/bin/npm-cli.js" install --package-lock-only --offline --no-audit --no-fund >/dev/null) || return
    cat > "$WORKSPACE/struo.toml" <<EOF
[[target]]
name = "deps"
kind = "javascript_dependencies"
srcs = ["local/**/*"]
[target.attrs]
resolver_inputs = ["package.json", "package-lock.json"]

[[target]]
name = "cli"
kind = "javascript_build"
srcs = ["build.js", "local/index.js"]
deps = ["node_modules"]
[target.attrs]
node = "$NODE_EXE"
script = "build"
outputs = ["product.txt"]
EOF
    PATH="$(dirname "$NODE_EXE"):$PATH" struo --format json query validate-workspace > "$SPEC_ROOT/validation.json" || return
    jq -e '.valid' "$SPEC_ROOT/validation.json" >/dev/null || { cat "$SPEC_ROOT/validation.json" >&2; return 1; }
    PATH="$(dirname "$NODE_EXE"):$PATH" struo --quiet build cli >/dev/null || return
    cat "$WORKSPACE/.struo/out/cli/project/product.txt"
  }

  It 'builds a locked CLI with no React Native dependency'
    When call build_locked_package
    The status should be success
    The stdout should equal 'installed from the lock'
  End

  pnpm_missing() { ! command -v pnpm >/dev/null; }

  build_pnpm_bin() {
    export PATH="$(dirname "$NODE_EXE"):$PATH"
    mkdir "$SPEC_ROOT/tool" "$SPEC_ROOT/second"
    printf '%s\n' '{"name":"test-tool","version":"1.0.0","bin":{"test-tool":"cli.js"}}' > "$SPEC_ROOT/tool/package.json"
    printf '%s\n' '#!/usr/bin/env node' 'console.log("portable bin")' > "$SPEC_ROOT/tool/cli.js"
    (cd "$SPEC_ROOT/tool" && pnpm pack --pack-destination "$WORKSPACE" >/dev/null) || return
    printf '%s\n' '{"name":"test-app","scripts":{"build":"test-tool > product.txt"},"dependencies":{"test-tool":"1.0.0"}}' > "$WORKSPACE/package.json"
    local integrity
    integrity=$("$NODE_EXE" -e 'console.log("sha512-" + require("crypto").createHash("sha512").update(require("fs").readFileSync(process.argv[1])).digest("base64"))' "$WORKSPACE/test-tool-1.0.0.tgz") || return
    cat > "$WORKSPACE/pnpm-lock.yaml" <<EOF
lockfileVersion: '9.0'
importers:
  .:
    dependencies:
      test-tool: {specifier: 1.0.0, version: 1.0.0}
packages:
  test-tool@1.0.0:
    resolution: {integrity: $integrity, tarball: 'file:test-tool-1.0.0.tgz'}
    hasBin: true
snapshots:
  test-tool@1.0.0: {}
EOF
    cat > "$WORKSPACE/struo.toml" <<EOF
[[target]]
name = "deps"
kind = "javascript_dependencies"
srcs = ["test-tool-1.0.0.tgz"]
[target.attrs]
resolver_inputs = ["package.json", "pnpm-lock.yaml"]

[[target]]
name = "cli"
kind = "javascript_build"
deps = ["node_modules"]
[target.attrs]
script = "build"
outputs = ["product.txt"]
EOF
    cp -R "$WORKSPACE/." "$SPEC_ROOT/second/" || return
    local path cache deps_key first_deps= build_key first_build=
    for path in "$WORKSPACE" "$SPEC_ROOT/second"; do
      cache="$path/../$(basename "$path")-cache"
      XDG_CACHE_HOME="$cache" "$STRUO_BIN" -C "$path" --format json build cli > "$path.build.json" || return
      XDG_CACHE_HOME="$cache" "$STRUO_BIN" -C "$path" --format json build node_modules > "$path.deps.json" || return
      deps_key=$(jq -er '.action_digest | select(test("^[0-9a-f]{64}$"))' "$path.deps.json") || return
      build_key=$(jq -er '.action_digest | select(test("^[0-9a-f]{64}$"))' "$path.build.json") || return
      test "${first_deps:-$deps_key}" = "$deps_key" && test "${first_build:-$build_key}" = "$build_key" || return
      first_deps=$deps_key first_build=$build_key
      test -L "$path/.struo/out/node_modules/root/node_modules/.bin/test-tool" || return
      cat "$path/.struo/out/cli/project/product.txt" || return
    done
    rm -rf "$SPEC_ROOT/second/.struo"
    NO_COLOR=1 XDG_CACHE_HOME="$SPEC_ROOT/workspace-cache" "$STRUO_BIN" -C "$SPEC_ROOT/second" -vv --format json build cli > "$SPEC_ROOT/restored.json" 2> "$SPEC_ROOT/restored.log" || return
    jq -e '.cache == "hit"' "$SPEC_ROOT/restored.json" >/dev/null || return
    grep -q 'identifier=node_modules:layout cache="hit"' "$SPEC_ROOT/restored.log" || return
    XDG_CACHE_HOME="$SPEC_ROOT/workspace-cache" "$STRUO_BIN" -C "$SPEC_ROOT/second" --format json build node_modules >/dev/null || return
    "$SPEC_ROOT/second/.struo/out/node_modules/root/node_modules/.bin/test-tool"
  }

  It 'uses portable pnpm executables across fresh checkout paths'
    Skip if 'pnpm is required' pnpm_missing
    When call build_pnpm_bin
    The status should be success
    The line 1 of stdout should equal 'portable bin'
    The line 2 of stdout should equal 'portable bin'
    The line 3 of stdout should equal 'portable bin'
  End

  install_pnpm_esm_package() {
    export PATH="$(dirname "$NODE_EXE"):$PATH"
    mkdir -p "$WORKSPACE/packages/cli" "$WORKSPACE/packages/library"
    printf '%s\n' '{"name":"esm-workspace","type":"module"}' > "$WORKSPACE/package.json"
    printf '%s\n' 'packages: ["packages/*"]' > "$WORKSPACE/pnpm-workspace.yaml"
    printf '%s\n' '{"name":"cli","scripts":{"build":"node build.cjs"},"dependencies":{"library":"workspace:*"}}' > "$WORKSPACE/packages/cli/package.json"
    printf '%s\n' '{"name":"library","version":"1.0.0"}' > "$WORKSPACE/packages/library/package.json"
    printf '%s\n' 'module.exports = "workspace library"' > "$WORKSPACE/packages/library/index.js"
    printf '%s\n' 'require("fs").writeFileSync("product.txt", require("library"))' > "$WORKSPACE/packages/cli/build.cjs"
    (cd "$WORKSPACE" && pnpm install --lockfile-only --offline >/dev/null) || return
    cat > "$WORKSPACE/struo.toml" <<'EOF'
[[target]]
name = "deps"
kind = "javascript_dependencies"
srcs = ["packages/*/package.json"]
[target.attrs]
resolver_inputs = ["package.json", "pnpm-lock.yaml", "pnpm-workspace.yaml"]

[[target]]
name = "cli"
kind = "javascript_build"
deps = ["packages+cli.node_modules"]
srcs = ["packages/cli/build.cjs", "packages/library/index.js"]
[target.attrs]
script = "build"
package_dir = "packages/cli"
outputs = ["packages/cli/product.txt"]
EOF
    struo --quiet build cli >/dev/null || return
    cat "$WORKSPACE/.struo/out/cli/project/packages/cli/product.txt"
  }

  It 'builds a pnpm workspace member from an ESM checkout'
    Skip if 'pnpm is required' pnpm_missing
    When call install_pnpm_esm_package
    The status should be success
    The stdout should equal 'workspace library'
  End

  install_pnpm_under_unrelated_workspace() {
    export PATH="$(dirname "$NODE_EXE"):$PATH"
    printf '%s\n' '{"name":"standalone","scripts":{"build":"echo independent > product.txt"}}' > "$WORKSPACE/package.json"
    (cd "$WORKSPACE" && pnpm install --lockfile-only --offline >/dev/null) || return
    printf '%s\n' 'packages: 42' > "$SPEC_ROOT/pnpm-workspace.yaml"
    cat > "$WORKSPACE/struo.toml" <<'EOF'
[[target]]
name = "deps"
kind = "javascript_dependencies"
[target.attrs]
resolver_inputs = ["package.json", "pnpm-lock.yaml"]

[[target]]
name = "cli"
kind = "javascript_build"
deps = ["node_modules"]
[target.attrs]
script = "build"
outputs = ["product.txt"]
EOF
    struo --quiet build cli >/dev/null || return
    cat "$WORKSPACE/.struo/out/cli/project/product.txt"
  }

  It 'does not install an undeclared ancestor pnpm workspace'
    Skip if 'pnpm is required' pnpm_missing
    When call install_pnpm_under_unrelated_workspace
    The status should be success
    The stdout should equal 'independent'
  End
End
