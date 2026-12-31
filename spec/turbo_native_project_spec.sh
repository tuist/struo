#shellcheck shell=bash
# End-to-end specs for the graph Struo derives from a Turborepo workspace
# without a manifest of its own. Turbo's package graph and dry run provide the
# task graph that Struo schedules, caches, and runs without `turbo run`.

Describe 'turborepo native project'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  copy_starter() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/turbo-workspace-native-project/." "$WORKSPACE/"
  }

  # ShellSpec reads `Skip` only at the start of a line, so a guard such as
  # `cmd || Skip` runs `Skip` as a missing command. `Skip if` takes these
  # conditions instead.
  node_unavailable() {
    ! command -v node >/dev/null 2>&1
  }

  npm_unavailable() {
    ! command -v npm >/dev/null 2>&1
  }

  # Runs in a subshell, as `Skip if` conditions do; the installed packages
  # stay in the workspace.
  npm_install_fails() {
    ! (cd "$WORKSPACE" && npm install --no-audit --no-fund --loglevel=error >/dev/null 2>&1)
  }

  target_ids() {
    struo --format json query targets | jq -r '.[] | "\(.kind) \(.id)"' | sort
  }

  It 'derives Turborepo tasks with no struo.star present'
    Skip if 'node and npm are required' npm_unavailable
    copy_starter
    rm "$WORKSPACE/struo.star" "$WORKSPACE/graph.json"
    Skip if 'npm install failed; skipping (offline?)' npm_install_fails

    When call target_ids
    The status should be success
    The stdout should equal "turbo_task _example_greeting__build
turbo_task hello__build
turbo_test hello__test
turbo_workspace turbo"
    The path "$WORKSPACE/struo.star" should not be exist
  End

  cache_and_invalidation() {
    printf '%s ' "$(struo --format json build hello__build | jq -r .cache)" || return
    rm -rf "$WORKSPACE/apps/hello/dist" "$WORKSPACE/packages/greeting/dist"
    printf '%s ' "$(struo --format json build hello__build | jq -r .cache)" || return
    test ! -e "$WORKSPACE/packages/greeting/dist/index.js" || return
    sed -i.bak "s/Hello, /Hi, /" "$WORKSPACE/packages/greeting/build.js" && rm "$WORKSPACE/packages/greeting/build.js.bak"
    printf '%s ' "$(struo --format json build hello__build | jq -r .cache)" || return
    cat "$WORKSPACE/apps/hello/dist/message.txt"
  }

  It 'restores outputs from cache and rebuilds consumers when an upstream package changes'
    Skip if 'node is required' node_unavailable
    copy_starter

    When call cache_and_invalidation
    The status should be success
    The stdout should equal 'miss hit miss Hi, Turborepo!'
  End

  rebuild_with_manifest_output() {
    cp "$WORKSPACE/apps/hello/package.json" "$SPEC_ROOT/original.json" || return
    result=$(STRUO_CHANGE_TRACKER=0 struo --format json build hello__build) || return
    printf '%s\n' "$result" | jq -e '.cache == "miss"' >/dev/null || return
    cp "$SPEC_ROOT/original.json" "$WORKSPACE/apps/hello/package.json" || return
    rm "$WORKSPACE/apps/hello/dist/version.txt" || return
    result=$(STRUO_CHANGE_TRACKER=0 struo --format json build hello__build) || return
    printf '%s\n' "$result" | jq -e '.cache == "hit"' >/dev/null || return
    jq -e '.generated' "$WORKSPACE/apps/hello/package.json" >/dev/null || return
    test "$(cat "$WORKSPACE/apps/hello/dist/version.txt")" = '0.0.0' || return
    greeting_before=$(STRUO_CHANGE_TRACKER=0 struo --format json build _example_greeting__build) || return
    printf '%s\n' "$greeting_before" | jq -e '.cache == "hit"' >/dev/null || return
    cp "$WORKSPACE/packages/greeting/dist/index.js" "$SPEC_ROOT/greeting.js" || return
    sed -i.bak 's/0\.0\.0/1.2.3/' "$WORKSPACE/apps/hello/package.json"
    rm "$WORKSPACE/apps/hello/package.json.bak"
    rm "$WORKSPACE/packages/greeting/dist/index.js" || return
    greeting_after=$(STRUO_CHANGE_TRACKER=0 struo --format json build _example_greeting__build) || return
    printf '%s\n' "$greeting_after" | jq -e --argjson before "$greeting_before" \
      '.cache == "hit" and .action_digest == $before.action_digest' >/dev/null || return
    cmp "$SPEC_ROOT/greeting.js" "$WORKSPACE/packages/greeting/dist/index.js" || return
    result=$(STRUO_CHANGE_TRACKER=0 struo --format json build hello__build) || return
    printf '%s\n' "$result" | jq -r .cache
    cat "$WORKSPACE/apps/hello/dist/version.txt"
  }

  It 'rebuilds when a package manifest listed as an output changes'
    Skip if 'node is required' node_unavailable
    copy_starter
    jq '(.dry.tasks[] | select(.taskId == "hello#build").resolvedTaskDefinition.outputs) += ["package.json"]' \
      "$WORKSPACE/graph.json" > "$WORKSPACE/graph.tmp"
    mv "$WORKSPACE/graph.tmp" "$WORKSPACE/graph.json"
    cat >> "$WORKSPACE/apps/hello/build.js" <<'JS'
const manifest = require('./package.json');
fs.writeFileSync('dist/version.txt', manifest.version + '\n');
fs.writeFileSync('package.json', JSON.stringify({ ...manifest, generated: true }) + '\n');
JS

    When call rebuild_with_manifest_output
    The status should be success
    The stdout should equal 'miss
1.2.3'
  End

  build_three_times() {
    for _ in 1 2 3; do
      printf '%s ' "$(STRUO_CHANGE_TRACKER=0 struo --format json build "$1" | jq -r .cache)" || return
    done
  }

  It 'settles when a task writes the same Prisma client again on every run'
    Skip if 'node is required' node_unavailable
    copy_starter
    cat >> "$WORKSPACE/apps/hello/build.js" <<'JS'
fs.mkdirSync('node_modules/.prisma/client', { recursive: true });
fs.writeFileSync('node_modules/.prisma/client/index.js', 'client');
JS

    When call build_three_times hello__build
    The status should be success
    The stdout should equal 'miss miss hit '
  End

  root_manifest_input() {
    result=$(struo --format json build root__build) || return
    printf '%s\n' "$result" | jq -e '.cache == "miss"' >/dev/null || return
    result=$(struo --format json build root__build) || return
    printf '%s\n' "$result" | jq -e '.cache == "hit"' >/dev/null || return
    sed -i.bak 's/0\.0\.0/1.2.3/' "$WORKSPACE/apps/hello/package.json"
    rm "$WORKSPACE/apps/hello/package.json.bak"
    result=$(struo --format json build root__build) || return
    printf '%s\n' "$result" | jq -r .cache
    cat "$WORKSPACE/root-version.txt"
  }

  It 'rebuilds a root task when a nested manifest listed as an output changes'
    Skip if 'node is required' node_unavailable
    copy_starter
    jq '(.dry.tasks[] | select(.taskId == "hello#build").resolvedTaskDefinition.outputs) += ["package.json"] |
        .dry.tasks += [{taskId: "//#build", package: "//", task: "build", directory: "", command: "node root.js",
                        resolvedTaskDefinition: {outputs: ["root-version.txt"]}}]' \
      "$WORKSPACE/graph.json" > "$WORKSPACE/graph.tmp"
    mv "$WORKSPACE/graph.tmp" "$WORKSPACE/graph.json"
    printf 'require("node:fs").writeFileSync("root-version.txt", require("./apps/hello/package.json").version + "\\n");\n' \
      > "$WORKSPACE/root.js"

    When call root_manifest_input
    The status should be success
    The stdout should equal 'miss
1.2.3'
  End

  linked_manifest_input() {
    result=$(struo --format json build --sandbox copied-inputs hello__build) || return
    printf '%s\n' "$result" | jq -e '.cache == "miss"' >/dev/null || return
    result=$(struo --format json build --sandbox copied-inputs hello__build) || return
    printf '%s\n' "$result" | jq -e '.cache == "hit"' >/dev/null || return
    sed -i.bak 's/0\.0\.0/1.2.3/' "$WORKSPACE/shared/version.json"
    rm "$WORKSPACE/shared/version.json.bak"
    result=$(struo --format json build --sandbox copied-inputs hello__build) || return
    printf '%s\n' "$result" | jq -r .cache
    cat "$WORKSPACE/apps/hello/dist/version.txt"
  }

  It 'rebuilds when the referent of a linked manifest changes'
    Skip if 'node is required' node_unavailable
    copy_starter
    mkdir "$WORKSPACE/shared"
    mv "$WORKSPACE/apps/hello/package.json" "$WORKSPACE/shared/version.json"
    ln -s ../../shared/current.json "$WORKSPACE/apps/hello/package.json"
    ln -s version.json "$WORKSPACE/shared/current.json"
    printf '\nfs.writeFileSync("dist/version.txt", require("./package.json").version + "\\n");\n' \
      >> "$WORKSPACE/apps/hello/build.js"

    When call linked_manifest_input
    The status should be success
    The stdout should equal 'miss
1.2.3'
  End

  It 'rejects a linked manifest that backtracks through a directory'
    Skip if 'node is required' node_unavailable
    copy_starter
    mkdir -p "$WORKSPACE/shared/real/nested"
    cp "$WORKSPACE/apps/hello/package.json" "$WORKSPACE/shared/version.json"
    mv "$WORKSPACE/apps/hello/package.json" "$WORKSPACE/shared/real/version.json"
    ln -s real/nested "$WORKSPACE/shared/alias"
    ln -s ../../shared/alias/../version.json "$WORKSPACE/apps/hello/package.json"

    When call struo build hello__build
    The status should be failure
    The stderr should include 'Turborepo manifest symbolic link cannot backtrack through a directory'
  End

  It 'runs only build tasks by default, like turbo run build'
    Skip if 'node is required' node_unavailable
    copy_starter
    printf 'throw new Error("test task must not run during build")\n' > "$WORKSPACE/apps/hello/test.js"

    When call struo --format json build
    The status should be success
    The stdout should not include 'hello__test'
    The path "$WORKSPACE/apps/hello/dist/message.txt" should be exist
  End

  It 'reports when there is no default build task'
    Skip if 'node is required' node_unavailable
    copy_starter
    jq 'del(.dry.tasks[] | select(.task == "build")) | .dry.tasks[].dependencies = []' \
      "$WORKSPACE/graph.json" > "$WORKSPACE/reduced.json"
    mv "$WORKSPACE/reduced.json" "$WORKSPACE/graph.json"

    When call struo build
    The status should be failure
    The stderr should include 'such as `struo build turbo`'
  End

  It 'fails the suite when its upstream build output changes the result'
    Skip if 'node is required' node_unavailable
    copy_starter
    sed -i.bak "s/Hello, /Hi, /" "$WORKSPACE/packages/greeting/build.js"

    When call struo test hello__test
    The status should be failure
    The stderr should include 'hello__test'
    The stderr should include 'AssertionError'
  End

  affected_cases() {
    result=$(struo --format json query affected-tests "$@") || return
    printf '%s\n' "$result" | jq -r '.[] | [.id, .reasons[]] | join(" ")'
  }

  It 'selects tests when an explicit input outside the package was deleted'
    Skip if 'node is required' node_unavailable
    copy_starter
    jq '(.dry.tasks[] | select(.taskId == "hello#build")).resolvedTaskDefinition |=
      (.inputs = ["$TURBO_DEFAULT$", "../../shared/config/**/*.txt", "!../../shared/config/private-*"] |
       .outputs += ["../../shared/config/generated.txt"])' "$WORKSPACE/graph.json" > "$WORKSPACE/edited.json"
    mv "$WORKSPACE/edited.json" "$WORKSPACE/graph.json"

    When call affected_cases --changed-path shared/config/deleted.txt --changed-path shared/config/private-file.txt --changed-path shared/config/private-dir/deleted.txt --changed-path shared/config/generated.txt --changed-path shared/config/unrelated.json
    The status should be success
    The stdout should equal 'hello__test changed dependency `hello__build` input `shared/config/deleted.txt`'
  End
End

# A pnpm monorepo that keeps the task graph patterns of public Turborepo
# projects; see fixtures/turbo_monorepo/README.md.
Describe 'turborepo pnpm monorepo'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  install_monorepo() {
    command -v node >/dev/null 2>&1 || return 1
    cp -R "$REPO_ROOT/fixtures/turbo_monorepo/." "$WORKSPACE/"
    # Reuse the caller's package caches; the spec isolates HOME.
    npm_config_cache="${SPEC_ORIGINAL_HOME:-$HOME}/.npm"
    export npm_config_cache
    package_manager=$(node -p 'require(process.argv[1]).packageManager' "$WORKSPACE/package.json") || return 1
    if command -v pnpm >/dev/null 2>&1; then
      set -- pnpm
    else
      set -- npx -y "$package_manager"
    fi
    (cd "$WORKSPACE" && [ "$("$@" --version)" = "${package_manager#pnpm@}" ] &&
      "$@" install --frozen-lockfile --store-dir "${SPEC_ORIGINAL_HOME:-$HOME}/.local/share/pnpm/store") >/dev/null 2>&1
  }

  # Runs in a subshell, as `Skip if` conditions do; the copied fixture and
  # its installed packages stay in the workspace.
  monorepo_unavailable() {
    ! install_monorepo
  }

  # The Turborepo tasks that ran instead of coming from cache while building
  # each given target, sorted and space-separated.
  executed_tasks() {
    for target in "$@"; do
      struo -v build "$target" 2>&1 | sed -n 's/.*Run Turborepo task · \([^ ]*\) · .* · executed.*/\1/p'
    done | LC_ALL=C sort -u | tr '\n' ' '
  }

  target_graph() {
    struo --format json query targets | jq -r '.[] | [.kind, .id] + (.deps // []) | join(" ")' | sort
  }

  It 'derives the task graph turbo resolves, bridging tasks that have no script'
    Skip if 'node and pnpm are required (offline?)' monorepo_unavailable

    When call target_graph
    The status should be success
    The stdout should equal "turbo_task _acme_core__build
turbo_task _acme_core__lint
turbo_task _acme_ui__lint _acme_core__build
turbo_task _acme_web__build _acme_core__build
turbo_task _acme_web__lint _acme_core__build
turbo_task root__lint
turbo_test _acme_core__test
turbo_test _acme_web__test _acme_core__build
turbo_workspace turbo _acme_core__build _acme_web__build"
  End

  restore_outputs() {
    struo --format json build _acme_web__build | jq -r .cache || return
    rm -rf "$WORKSPACE/apps/web/build" "$WORKSPACE/packages/core/dist" "$WORKSPACE/packages/core/.cache"
    struo --format json build _acme_web__build | jq -r .cache || return
    test ! -e "$WORKSPACE/packages/core/.cache/build-info.json" || return
    struo --format json build _acme_core__build >/dev/null || return
    cat "$WORKSPACE/apps/web/build/index.html" "$WORKSPACE/packages/core/.cache/build-info.json"
    test ! -e "$WORKSPACE/apps/web/build/cache" && echo 'cache directory not restored'
  }

  It 'builds through workspace bins and source-only packages and restores outputs except negated ones'
    Skip if 'node and pnpm are required (offline?)' monorepo_unavailable

    When call restore_outputs
    The status should be success
    The stdout should equal 'miss
hit
<h1>Hello, Turborepo!</h1>
<!-- development -->
{"files":["index.js"]}
cache directory not restored'
  End

  shared_configuration_change() {
    executed_tasks turbo root__lint _acme_ui__lint >/dev/null
    printf '{ "banner": "/* acme v2 */" }\n' > "$WORKSPACE/tooling/config/compiler.json"
    executed_tasks turbo root__lint _acme_ui__lint
    head -1 "$WORKSPACE/packages/core/dist/index.js"
  }

  # Root tasks receive the whole workspace, so `//#lint` reruns too; the
  # unrelated package lint tasks stay cached.
  It 'reruns only the tasks downstream of a changed configuration package'
    Skip if 'node and pnpm are required (offline?)' monorepo_unavailable

    When call shared_configuration_change
    The status should be success
    The stdout should equal '//#lint @acme/core#build @acme/ui#lint @acme/web#build /* acme v2 */'
  End

  environment_changes() {
    struo build _acme_web__build >/dev/null 2>&1 || return
    APP_MODE=production executed_tasks _acme_web__build
    tail -1 "$WORKSPACE/apps/web/build/index.html"
    APP_MODE=production executed_tasks _acme_web__build
    printf '| '
    APP_MODE=production ACME_REGION=eu executed_tasks _acme_web__build
  }

  It 'passes declared task and global environment variables and keys the cache on them'
    Skip if 'node and pnpm are required (offline?)' monorepo_unavailable

    When call environment_changes
    The status should be success
    The stdout should equal '@acme/web#build <!-- production -->
| @acme/core#build @acme/web#build '
  End

  path_changes() {
    struo build _acme_web__build >/dev/null 2>&1 || return
    mkdir -p "$WORKSPACE/../extra-bin" "$WORKSPACE/../other-home"
    HOME="$WORKSPACE/../other-home" PATH="$WORKSPACE/../extra-bin:$PATH" executed_tasks _acme_web__build
    printf 'none'
  }

  It "keeps the caller's PATH and HOME out of task cache keys"
    Skip if 'node and pnpm are required (offline?)' monorepo_unavailable

    When call path_changes
    The status should be success
    The stdout should equal 'none'
  End

  It 'runs every package test suite'
    Skip if 'node and pnpm are required (offline?)' monorepo_unavailable

    When call struo test
    The status should be success
    The stdout should include '_acme_core__test: 1 passed, 0 failed'
    The stdout should include '_acme_web__test: 1 passed, 0 failed'
  End

  lint_with_finding() {
    printf '\n// FIXME\n' >> "$WORKSPACE/apps/web/src/page.js"
    struo build _acme_web__lint
  }

  It 'fails lint tasks, including root tasks, on findings'
    Skip if 'node and pnpm are required (offline?)' monorepo_unavailable

    When call lint_with_finding
    The status should be failure
    The stderr should include 'src/page.js: FIXME'
  End
End
