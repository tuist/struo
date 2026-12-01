# shellcheck shell=bash

Describe 'plain pnpm native project'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  create_workspace() {
    mkdir -p "$WORKSPACE/packages/a/test"
    printf '%s\n' '{"name":"root","private":true,"packageManager":"pnpm@11.12.0"}' > "$WORKSPACE/package.json"
    printf 'packages:\n  - packages/*\n' > "$WORKSPACE/pnpm-workspace.yaml"
    cat > "$WORKSPACE/packages/a/package.json" <<'JSON'
{"name":"a","scripts":{"build":"node -e \"require('node:fs').writeFileSync('out.txt','a')\"","test":"node --test test/*.test.mjs"}}
JSON
    printf '%s\n' "import test from 'node:test'; test('example', () => {});" > "$WORKSPACE/packages/a/test/a.test.mjs"
    git -C "$WORKSPACE" init --quiet
  }

  target_ids() {
    set -o pipefail
    struo --format json query targets | jq -r '
      .[] | select(
        (.id == "a__build" and (.capabilities | index("build"))) or
        (.id == "a__test" and (.capabilities | index("test")))
      ) | .id' | sort
  }

  It 'discovers member build and test scripts before pnpm install'
    create_workspace

    When call target_ids
    The status should be success
    The stdout should equal 'a__build
a__test'
  End

  pinned_tools_missing() {
    ! command -v node >/dev/null || ! command -v pnpm >/dev/null
  }

  It 'discovers scripts even when the lock format is unsupported'
    create_workspace
    printf 'lockfileVersion: 6\n' > "$WORKSPACE/pnpm-lock.yaml"

    When call target_ids
    The status should be success
    The stdout should equal "$(printf 'a__build\na__test')"
  End

  It 'does not enumerate nested packages when pnpm 11 omits packages'
    create_workspace
    printf '{}\n' > "$WORKSPACE/pnpm-workspace.yaml"

    When call target_ids
    The status should be success
    The stdout should equal ''
  End

  It 'diagnoses a negative extglob instead of treating it as a workspace exclusion'
    create_workspace
    printf "packages: ['!(skip)']\n" > "$WORKSPACE/pnpm-workspace.yaml"

    When call target_ids
    The status should be failure
    The stderr should include 'Extglobs are not supported'
  End

  build_products() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/pnpm-workspace/." "$WORKSPACE/" || return
    version=$(pnpm --version) || return
    jq --arg manager "pnpm@$version" '.packageManager = $manager' "$WORKSPACE/package.json" > "$SPEC_ROOT/package.json" || return
    mv "$SPEC_ROOT/package.json" "$WORKSPACE/package.json" || return
    struo --format json query targets | jq -e 'map(select(.kind == "pnpm_build" or .kind == "pnpm_test") | .id) | sort == ["consumer__build", "consumer__test", "provider__build"]' > /dev/null || return
    struo --format json build consumer__build | jq -er .cache || return
    product="$WORKSPACE/.struo/out/consumer__build/project/packages/consumer/out.txt"
    cat "$product" || return
    rm "$product" || return
    struo --format json build consumer__build | jq -er .cache || return
    cat "$product" || return
    printf 'amended\n' > "$WORKSPACE/packages/provider/input.txt"
    struo --format json build consumer__build | jq -er .cache || return
    cat "$product" || return
    test ! -e "$WORKSPACE/node_modules" && test ! -e "$WORKSPACE/packages/consumer/out.txt"
  }

  It 'stages workspace products, restores them from cache, and invalidates the consumer'
    Skip if 'Node and pnpm are required' pinned_tools_missing
    When call build_products
    The status should be success
    The stdout should equal 'miss
original
hit
original
miss
amended'
  End

  test_suite() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/pnpm-workspace/." "$WORKSPACE/" || return
    printf '\n[[target]]\nname = "deps"\nkind = "javascript_dependencies"\n' >> "$WORKSPACE/struo.toml"
    struo --format json query test-plan --target consumer__test > "$SPEC_ROOT/test-plan" || return
    struo test > "$SPEC_ROOT/test-output" || return
    find "$WORKSPACE/.struo/out/consumer__test" -name test_results.json -exec jq -er 'select(.runner.type == "pnpm" and (.artifacts.logs | length) == 1) | .cases[] | [.id, .status] | @tsv' {} +
  }

  It 'runs default tests against graph-owned links and reports one suite per script'
    Skip if 'Node and pnpm are required' pinned_tools_missing
    When call test_suite
    The status should be success
    The stdout should equal "$(printf 'consumer__test::suite\tpassed')"
  End
End
