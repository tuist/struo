#shellcheck shell=bash
# End-to-end specs for the graph Struo derives from an Nx workspace without a
# manifest of its own. Nx's project graph API provides the graph that Struo
# translates into task targets so it can schedule and cache them.

Describe 'nx native project'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  nx_toolchain_unavailable() {
    command -v node >/dev/null 2>&1 || return 0
    command -v npm >/dev/null 2>&1 || return 0
    return 1
  }

  # `Skip` is shellspec syntax only at the start of a line; after `||` or `&&`
  # the shell runs it as a command that does not exist.
  missing_command() { ! command -v "$1" >/dev/null 2>&1; }
  not_linux() { [ "$(uname -s)" != Linux ]; }
  fixture_install_failed() { ! install_fixture; }

  copy_fixture() {
    cp -R "$REPO_ROOT/fixtures/$1/." "$WORKSPACE/"
  }

  install_fixture() {
    (cd "$WORKSPACE" && npm install --no-audit --no-fund --loglevel=error >/dev/null 2>&1)
  }

  with_locked_fixture() {
    (cd "$WORKSPACE" && npm ci --ignore-scripts --no-audit --no-fund --no-update-notifier --loglevel=error >/dev/null) && "$@"
  }

  target_ids() {
    struo --format json query targets | jq -r '.[] | "\(.kind) \(.id)"' | sort
  }

  daemonless_graph_project_changes() (
    set -o pipefail
    export NX_DAEMON=false STRUO_CHANGE_TRACKER=0
    ids=$(target_ids) || return
    printf '%s\n' "$ids" | grep -qx 'nx_task hello_world__build' || return
    mv "$WORKSPACE/apps/hello-world/project.json" "$WORKSPACE/app-config" || return
    ids=$(target_ids) || return
    printf '%s\n' "$ids" | grep -qx 'nx_workspace nx' || return
    printf '%s\n' "$ids" | grep -qx 'nx_task greeter__build' || return
    if printf '%s\n' "$ids" | grep -qx 'nx_task hello_world__build'; then return 1; fi
    jq '.name = "renamed-app"' "$WORKSPACE/app-config" > "$WORKSPACE/apps/hello-world/project.json" || return
    ids=$(target_ids) || return
    printf '%s\n' "$ids" | grep -qx 'nx_task renamed_app__build' || return
    if printf '%s\n' "$ids" | grep -qx 'nx_task hello_world__build'; then return 1; fi
    cp "$WORKSPACE/app-config" "$WORKSPACE/apps/hello-world/project.json" || return
    ids=$(target_ids) || return
    printf '%s\n' "$ids" | grep -qx 'nx_task hello_world__build' || return
    if printf '%s\n' "$ids" | grep -qx 'nx_task renamed_app__build'; then return 1; fi
    jq '.name = "greeter"' "$WORKSPACE/app-config" > "$WORKSPACE/apps/hello-world/project.json" || return
    if target_ids > "$SPEC_ROOT/duplicate.stdout" 2> "$SPEC_ROOT/duplicate.stderr"; then return 1; fi
    grep -Fq 'defined in multiple locations' "$SPEC_ROOT/duplicate.stderr" || return
    printf 'removed, added, and edited project seen; duplicate rejected\n'
  )

  rebuild_without_output() {
    struo --format json build probe || return
    rm "$WORKSPACE/packages/app/result.txt"
    struo --format json build probe
  }

  optional_outputs() {
    result=$(struo --format json build probe) || return
    printf '%s\n' "$result" | jq -er '.cache == "miss"' >/dev/null || return
    test ! -e "$WORKSPACE/packages/app/coverage" || return
    result=$(struo --format json build probe) || return
    printf '%s\n' "$result" | jq -er '.cache == "hit"' >/dev/null || return
    printf present > "$WORKSPACE/packages/app/mode"
    result=$(struo --format json build probe) || return
    printf '%s\n' "$result" | jq -er '.cache == "miss"' >/dev/null || return
    test -f "$WORKSPACE/packages/app/coverage/result.txt" || return
    rm -rf "$WORKSPACE/packages/app/coverage"
    result=$(struo --format json build probe) || return
    printf '%s\n' "$result" | jq -er '.cache == "hit"' >/dev/null || return
    printf fail > "$WORKSPACE/packages/app/mode"
    if struo --format json build probe > "$WORKSPACE/failure.stdout" 2> "$WORKSPACE/failure.stderr"; then
      return 1
    fi
    grep -q 'exit code 13' "$WORKSPACE/failure.stderr" || return
    printf 'miss hit miss hit; failure propagated\n'
  }

  It 'derives Nx tasks with no struo.star present'
    Skip if 'node and npm are required' nx_toolchain_unavailable
    copy_fixture nx_hello

    When call with_locked_fixture target_ids
    The status should be success
    The stdout should include 'nx_workspace nx'
    The stdout should include 'nx_task hello_world__build'
    The stdout should include 'nx_test hello_world__test'
    The stdout should include 'nx_task greeter__build'
    The path "$WORKSPACE/struo.star" should not be exist
  End

  It 'restores files matched by Nx output brace globs on a cache hit'
    Skip if 'node and npm are required' nx_toolchain_unavailable
    copy_fixture nx_hello

    brace_outputs() (
      set -o pipefail
      export NX_DAEMON=false NX_NO_CLOUD=true
      cd "$WORKSPACE" || return
      project=apps/hello-world/project.json
      mkdir -p generated/probe/manual || return
      printf 'not an output\n' > generated/probe/manual/config.js || return
      printf 'generated/probe/manual/\n' >> .gitignore || return
      jq '.targets.build = {executor: "nx:run-commands",
        options: {outputDir: "compat", command: "cp generated/probe/manual/config.js generated/probe/a.js && touch generated/probe/a.d.ts generated/probe/a.js.map && mkdir -p dist/compat && cp generated/probe/a.js dist/compat/bundle.js"},
        outputs: ["{workspaceRoot}/generated/probe/**/*.{js,d.ts}{,.map}", "!{workspaceRoot}/probe/manual/**/*", "dist/{options.outputDir}/bundle.js"]} |
        .targets.compat = {executor: "nx:run-commands", options: {command: "false"},
          outputs: ["{projectRoot}/out/*.{js,ts}", "dist/compat"]}' "$project" > "$SPEC_ROOT/project.json" || return
      mv "$SPEC_ROOT/project.json" "$project" || return
      struo --format json build hello_world__build | jq -er .cache || return
      struo --format json build hello_world__build | jq -er .cache || return
      rm generated/probe/a.js generated/probe/a.d.ts generated/probe/a.js.map dist/compat/bundle.js || return
      struo --format json build hello_world__build | jq -er .cache || return
      test -f generated/probe/a.js && test -f generated/probe/a.d.ts && test -f generated/probe/a.js.map || return
      cmp generated/probe/a.js dist/compat/bundle.js || return
      printf 'changed input\n' > generated/probe/manual/config.js || return
      struo --format json build hello_world__build | jq -er .cache || return
      cmp generated/probe/manual/config.js generated/probe/a.js
    )

    When call with_locked_fixture brace_outputs
    The status should be success
    The stdout should equal 'miss
hit
hit
miss'
  End

  It 'hashes ignored inputs of an output-free task from an offline graph with brace outputs'
    Skip if 'node is required' missing_command node
    mkdir -p "$WORKSPACE/app" "$WORKSPACE/other" "$WORKSPACE/dist/manual"
    printf old > "$WORKSPACE/dist/manual/config.js"
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"nodes":{"app":{"type":"app","data":{"root":"app","targets":{"build":{"executor":"nx:run-commands","options":{"command":"cat dist/manual/config.js"}}}}},"other":{"type":"lib","data":{"root":"other","targets":{"generate":{"executor":"nx:run-commands","options":{"command":"false"},"outputs":["{workspaceRoot}/dist/**/*.{js,ts}","!{workspaceRoot}/dist/{manual,fixtures}/**/*"]}}}}},"dependencies":{}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json")
STAR

    offline_brace_outputs() (
      struo --format json build app__build | jq -er .cache || return
      struo --format json build app__build | jq -er .cache || return
      printf new > "$WORKSPACE/dist/manual/config.js" || return
      struo --format json build app__build | jq -er .cache
    )

    When call offline_brace_outputs
    The status should be success
    The stdout should include 'miss
hit
miss'
  End

  It 'matches brace outputs when the workspace lists more than one OS argument can carry'
    Skip if 'node and npm are required' nx_toolchain_unavailable
    copy_fixture nx_hello

    large_brace_workspace() (
      cd "$WORKSPACE" || return
      mkdir -p generated || return
      jq -n '[range(1400) | {key:("optional-" + tostring),value:{executor:"nx:run-commands", options:{command:"false"}, outputs:[("{workspaceRoot}/generated/" + ("a" * 85) + tostring + ".{js,ts}")]}}] | from_entries | {nodes:{app:{type:"app",data:{root:".",targets:(. + {build:{executor:"nx:run-commands",options:{command:"touch generated/actual.js"},outputs:["{workspaceRoot}/generated/actual.{js,ts}"]}})}}},dependencies:{}}' > graph.json || return
      cat > struo.star <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json")
STAR
      struo --format json build app__build >/dev/null || return
      rm generated/actual.js || return
      struo --format json build app__build | jq -er .cache || return
      test -f generated/actual.js
    )

    When call with_locked_fixture large_brace_workspace
    The status should be success
    The stdout should equal 'hit'
  End

  It 'does not snapshot sources when only negative output patterns resolve'
    Skip if 'node and npm are required' nx_toolchain_unavailable
    copy_fixture nx_hello

    negative_only_outputs() (
      cd "$WORKSPACE" || return
      project=apps/hello-world/project.json
      jq '.targets.build = {executor:"nx:run-commands", options:{command:"true"},
        outputs:["{options.unset}","!{workspaceRoot}/apps/{hello-world,missing}/**/*"]}' "$project" > "$SPEC_ROOT/project.json" || return
      mv "$SPEC_ROOT/project.json" "$project" || return
      struo --format json build hello_world__build | jq -er .cache || return
      test ! -e .struo/out/hello_world__build/nx-outputs/manifest.json
    )

    When call with_locked_fixture negative_only_outputs
    The status should be success
    The stdout should equal 'miss'
  End

  It 'runs one task with a large output list and hashes its ignored negated input'
    Skip if 'node and npm are required' nx_toolchain_unavailable
    copy_fixture nx_hello

    large_task_outputs() (
      cd "$WORKSPACE" || return
      mkdir -p generated/manual || return
      printf old > generated/manual/config.js || return
      printf 'generated/manual/\n' >> .gitignore || return
      project=apps/hello-world/project.json
      jq '.targets.build = {executor:"nx:run-commands", options:{command:"cp generated/manual/config.js generated/output.js"},
        outputs: (["{workspaceRoot}/generated/*.{js,ts}","!{workspaceRoot}/generated/manual"] + [range(1400) | ("{workspaceRoot}/generated/" + ("a" * 85) + tostring)])}' "$project" > "$SPEC_ROOT/project.json" || return
      mv "$SPEC_ROOT/project.json" "$project" || return
      struo --format json build hello_world__build | jq -er .cache || return
      rm generated/output.js || return
      struo --format json build hello_world__build | jq -er .cache || return
      cmp generated/manual/config.js generated/output.js || return
      printf new > generated/manual/config.js || return
      struo --format json build hello_world__build | jq -er .cache || return
      cmp generated/manual/config.js generated/output.js
    )

    When call with_locked_fixture large_task_outputs
    The status should be success
    The stdout should equal 'miss
hit
miss'
  End

  It 'restores Nx output fallbacks and runs the same workspace-linked test as native Nx'
    Skip if 'node and npm are required' nx_toolchain_unavailable
    copy_fixture nx_hello

    workspace_linked_tasks() (
      export NX_DAEMON=false NX_NO_CLOUD=true NX_TUI=false
      cd "$WORKSPACE" || return
      project=apps/hello-world/project.json
      jq '.targets.build.outputs = ["{options.outputPath ?? dist/{projectRoot}/**.js}"]' "$project" > "$SPEC_ROOT/project.json" || return
      mv "$SPEC_ROOT/project.json" "$project" || return
      struo --format json test greeter__test > "$SPEC_ROOT/greeter.json" || return
      struo --format json build hello_world__build > "$SPEC_ROOT/build.json" || return
      jq -e '.cache == "miss"' "$SPEC_ROOT/build.json" >/dev/null || return
      rm -rf dist || return
      struo --format json build hello_world__build > "$SPEC_ROOT/build.json" || return
      jq -e '.cache == "hit"' "$SPEC_ROOT/build.json" >/dev/null || return
      cmp apps/hello-world/src/index.js dist/apps/hello-world/index.js || return
      node_modules/.bin/nx run hello-world:test --outputStyle=static > "$SPEC_ROOT/native.log" || return
      struo --format json test hello_world__test > "$SPEC_ROOT/struo.json" || return
      jq -e '.status == "passed" and .summary.passed == 1' "$(jq -r '.test_results' "$SPEC_ROOT/struo.json")" >/dev/null || return
      grep -Fxq 'Hello, Struo!' "$SPEC_ROOT/native.log" || return
      grep -Fx 'Hello, Struo!' .struo/out/hello_world__test/test/nx.log
    )

    When call with_locked_fixture workspace_linked_tasks
    The status should be success
    The stderr should be blank
    The stdout should equal 'Hello, Struo!'
  End

  It 'refreshes the daemonless project graph on project changes and reports invalid edits'
    Skip if 'node and npm are required' nx_toolchain_unavailable
    copy_fixture nx_hello

    When call with_locked_fixture daemonless_graph_project_changes
    The status should be success
    The stdout should equal 'removed, added, and edited project seen; duplicate rejected'
  End

  It 'runs package-local executables and restores their declared outputs from cache'
    Skip if 'node is required' missing_command node
    mkdir -p "$WORKSPACE/packages/app/node_modules/.bin" "$WORKSPACE/node_modules/.bin"
    printf '#!/bin/sh\nprintf workspace\n' > "$WORKSPACE/node_modules/.bin/nx-probe"
    printf '#!/bin/sh\nprintf package > result.txt\n' > "$WORKSPACE/packages/app/node_modules/.bin/nx-probe"
    chmod +x "$WORKSPACE/node_modules/.bin/nx-probe" "$WORKSPACE/packages/app/node_modules/.bin/nx-probe"
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_task(
    name = "probe",
    project = "app",
    project_root = "packages/app",
    task = "build",
    runnable = True,
    executor = "nx:run-commands",
    commands = ["nx-probe"],
    command_cwd = "packages/app",
    outputs = ["packages/app/result.txt"],
)
STAR

    When call rebuild_without_output
    The status should be success
    The stderr should be blank
    The stdout should include '"cache":"miss"'
    The stdout should include '"cache":"hit"'
    The contents of file "$WORKSPACE/packages/app/result.txt" should equal 'package'
  End

  build_three_times() {
    for _ in 1 2 3; do
      printf '%s ' "$(STRUO_CHANGE_TRACKER=0 struo --format json build "$1" | jq -r .cache)" || return
    done
  }

  It 'settles when a task writes the same root manifest and Prisma client on every run'
    Skip if 'node is required' missing_command node
    printf '{"name":"root"}' > "$WORKSPACE/package.json"
    cat > "$WORKSPACE/build.js" <<'JS'
const fs = require('node:fs');
fs.writeFileSync('package.json', fs.readFileSync('package.json'));
fs.mkdirSync('node_modules/.prisma/client', { recursive: true });
fs.writeFileSync('node_modules/.prisma/client/index.js', 'client');
JS
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_task(
    name = "probe",
    project = "root",
    project_root = ".",
    task = "build",
    runnable = True,
    executor = "nx:run-commands",
    commands = ["node build.js"],
    outputs = ["package.json"],
)
STAR

    When call build_three_times probe
    The status should be success
    The stdout should equal 'miss miss hit '
  End

  It 'keeps a generated package under node_modules out of action inputs'
    Skip if 'node is required' missing_command node
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_task(
    name = "probe",
    project = "app",
    project_root = "packages/app",
    task = "build",
    runnable = True,
    commands = ["mkdir -p node_modules/generated && printf generated > node_modules/generated/index.js"],
    outputs = ["node_modules/generated"],
    workspace_outputs = ["node_modules/generated", "packages/app/node_modules/installed"],
)
STAR
    mkdir -p "$WORKSPACE/packages/app/node_modules/installed"
    printf original > "$WORKSPACE/packages/app/node_modules/installed/index.js"

    fresh_package_key() {
      log_dir=$(struo_log_dir)
      struo --format json build probe >/dev/null || return
      test -f "$WORKSPACE/node_modules/generated/index.js" || return
      jq -r 'select(.fields.identifier == "probe:nx-run-commands" and .fields.action_digest).fields.action_digest' \
        "$log_dir"/*.log || return
      mv "$WORKSPACE/.struo" "$SPEC_ROOT/struo-$1" || return
      mv "$log_dir" "$SPEC_ROOT/logs-$1"
    }

    compare_generated_package_keys() {
      first=$(fresh_package_key first) && test -n "$first" || return
      second=$(fresh_package_key second) && test "$first" = "$second" || return
      printf changed > "$WORKSPACE/packages/app/node_modules/installed/index.js"
      third=$(fresh_package_key third) && test -n "$third" && test "$second" != "$third"
    }
    When call compare_generated_package_keys
    The status should be success
  End

  It 'tracks installed files not captured by Nx output globs'
    Skip if 'node is required' missing_command node
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_task(
    name = "probe",
    project = "app",
    project_root = "packages/app",
    task = "build",
    runnable = True,
    commands = ["cat packages/app/node_modules/generated/index.js > result.txt"],
    outputs = ["result.txt", "packages/app/node_modules/generated/**/*.js"],
)
STAR
    mkdir -p "$WORKSPACE/node_modules/nx/src" "$WORKSPACE/packages/app/node_modules/generated"
    # Nx's native output walker skips node_modules, but captures the explicit result.
    printf '%s\n' 'exports.expandOutputs = () => ["result.txt"];' > "$WORKSPACE/node_modules/nx/src/native.js"
    printf first > "$WORKSPACE/packages/app/node_modules/generated/index.js"

    rebuild_from_installed_file() {
      struo --format json build probe >/dev/null || return
      printf second > "$WORKSPACE/packages/app/node_modules/generated/index.js"
      struo --format json build probe >/dev/null || return
      cat "$WORKSPACE/result.txt"
    }
    When call rebuild_from_installed_file
    The status should be success
    The stdout should equal second
  End

  It 'caches absent Nx outputs and restores existing output trees without hiding failures'
    Skip if 'node is required' missing_command node
    mkdir -p "$WORKSPACE/packages/app"
    printf absent > "$WORKSPACE/packages/app/mode"
    cat > "$WORKSPACE/packages/app/probe.js" <<'JS'
const fs = require('node:fs');
const mode = fs.readFileSync('mode', 'utf8').trim();
if (mode === 'fail') process.exit(13);
fs.mkdirSync('node_modules/.vite/vitest', { recursive: true });
fs.writeFileSync('node_modules/.vite/vitest/results.json', String(Date.now()));
if (mode === 'present') {
  fs.mkdirSync('coverage', { recursive: true });
  fs.writeFileSync('coverage/result.txt', 'actual coverage');
}
JS
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_task(
    name = "probe",
    project = "app",
    project_root = "packages/app",
    task = "test",
    runnable = True,
    executor = "nx:run-commands",
    commands = ["node probe.js"],
    command_cwd = "packages/app",
    outputs = ["packages/app/coverage"],
)
STAR

    When call optional_outputs
    The status should be success
    The stderr should be blank
    The stdout should equal 'miss hit miss hit; failure propagated'
    The contents of file "$WORKSPACE/packages/app/coverage/result.txt" should equal 'actual coverage'
  End

  path_changes() {
    struo --format json build probe | jq -r .cache || return
    mkdir -p "$WORKSPACE/../extra-bin" "$WORKSPACE/../other-home"
    HOME="$WORKSPACE/../other-home" PATH="$WORKSPACE/../extra-bin:$PATH" struo --format json build probe | jq -r .cache
  }

  It "keeps the caller's PATH and HOME out of task cache keys and still finds the package manager"
    Skip if 'node is required' missing_command node
    Skip if 'npm is required' missing_command npm
    printf '%s\n' '{"name":"probe","private":true,"scripts":{"build":"node build.js"}}' > "$WORKSPACE/package.json"
    printf '%s\n' "require('node:fs').writeFileSync('result.txt', 'built')" > "$WORKSPACE/build.js"
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_task(
    name = "probe",
    project = "probe",
    task = "build",
    runnable = True,
    executor = "nx:run-script",
    commands = ["npm run build"],
    outputs = ["result.txt"],
)
STAR

    When call path_changes
    The status should be success
    The stdout should equal 'miss
hit'
    The contents of file "$WORKSPACE/result.txt" should equal 'built'
  End

  generated_dependency_changes() {
    SEED=first struo --format json build consumer >/dev/null || return
    test "$(cat "$WORKSPACE/result.txt")" = first || return
    SEED=second struo --format json build consumer >/dev/null || return
    test "$(cat "$WORKSPACE/result.txt")" = second || return
    rm "$WORKSPACE/generated.txt" "$WORKSPACE/result.txt"
    SEED=second struo --format json build consumer >/dev/null || return
    test ! -e "$WORKSPACE/generated.txt" || return
    cat "$WORKSPACE/result.txt"
  }

  It 'invalidates consumers when generated dependency contents change without source changes'
    Skip if 'node is required' missing_command node
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_task(
    name = "generate",
    project = "app",
    task = "generate",
    runnable = True,
    executor = "nx:run-commands",
    commands = ["printf %s \"$SEED\" > generated.txt"],
    env_inherit = ["SEED"],
    outputs = ["generated.txt"],
    workspace_outputs = ["generated.txt", "result.txt"],
)

nx_task(
    name = "consumer",
    deps = ["generate"],
    project = "app",
    task = "build",
    runnable = True,
    executor = "nx:run-commands",
    commands = ["cp generated.txt result.txt"],
    outputs = ["result.txt"],
    workspace_outputs = ["generated.txt", "result.txt"],
)
STAR

    When call generated_dependency_changes
    The status should be success
    The stderr should be blank
    The stdout should equal 'second'
  End

  It 'does not skip failing test prerequisites of builds'
    Skip if 'node is required' missing_command node
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_test(
    name = "check",
    project = "app",
    task = "test",
    runnable = True,
    executor = "nx:run-commands",
    commands = ["exit 7"],
)

nx_task(
    name = "consumer",
    deps = ["check"],
    project = "app",
    task = "build",
    runnable = True,
    executor = "nx:run-commands",
    commands = ["printf built > result.txt"],
    outputs = ["result.txt"],
)
STAR

    When call struo build consumer
    The status should be failure
    The stderr should include 'exit code 7'
    The path "$WORKSPACE/result.txt" should not be exist
  End

  It 'passes native JSONC configuration to plugin executors without a direct Devkit install'
    Skip if 'node and npm are required' nx_toolchain_unavailable
    printf '%s\n' '{"private":true,"devDependencies":{"nx":"24.1.0"}}' > "$WORKSPACE/package.json"
    Skip if 'npm install failed; skipping (offline?)' fixture_install_failed
    printf '%s\n' '{/* native Nx accepts comments */ "parallel":1,}' > "$WORKSPACE/nx.json"
    mkdir -p "$WORKSPACE/node_modules/probe-plugin" "$WORKSPACE/app"
    printf '%s\n' '{"name":"probe-plugin","executors":"./executors.json"}' > "$WORKSPACE/node_modules/probe-plugin/package.json"
    printf '%s\n' '{"executors":{"probe":{"implementation":"./probe.cjs","schema":"./schema.json"}}}' > "$WORKSPACE/node_modules/probe-plugin/executors.json"
    printf '%s\n' '{"type":"object","properties":{}}' > "$WORKSPACE/node_modules/probe-plugin/schema.json"
    printf '%s\n' 'module.exports = async (_, context) => ({ success: context.nxJsonConfiguration.parallel === 1 });' > "$WORKSPACE/node_modules/probe-plugin/probe.cjs"
    printf '%s\n' '{"name":"app","targets":{"build":{"executor":"probe-plugin:probe"}}}' > "$WORKSPACE/app/project.json"

    When call struo --format json build app__build
    The status should be success
    The stderr should be blank
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/node_modules/@nx/devkit" should not be exist
  End

  It 'loads the graph from the binary Nx declares when node_modules/.bin holds shell shims'
    Skip if 'node is required' missing_command node
    nx="$WORKSPACE/node_modules/nx"
    mkdir -p "$nx/dist/bin" "$nx/dist/src/project-graph" "$nx/dist/src/utils" "$nx/dist/src/config" "$WORKSPACE/node_modules/.bin"
    printf '%s\n' 'exports.loadRootEnvFiles = () => {};' > "$nx/dist/src/utils/dotenv.js"
    printf '%s\n' 'exports.readNxJson = () => ({});' > "$nx/dist/src/config/nx-json.js"
    printf '%s\n' '{}' > "$WORKSPACE/nx.json"
    printf '%s\n' '{"name":"nx","version":"23.0.0","bin":{"nx":"./dist/bin/nx.js"}}' > "$nx/package.json"
    printf '%s\n' '' > "$nx/dist/bin/nx.js"
    cat > "$nx/dist/src/project-graph/project-graph.js" <<'JS'
exports.createProjectGraphAsync = async () => ({
  nodes: { app: { name: 'app', type: 'app', data: { root: 'app', targets: { build: { executor: 'nx:run-commands', options: { command: 'true' } } } } } },
  dependencies: {},
});
JS
    # pnpm links binaries with a shell script instead of a symlink.
    printf '#!/bin/sh\nexec node "$(dirname "$0")/../nx/dist/bin/nx.js" "$@"\n' > "$WORKSPACE/node_modules/.bin/nx"
    chmod +x "$WORKSPACE/node_modules/.bin/nx"

    When call target_ids
    The status should be success
    The stdout should include 'nx_task app__build'
  End

  It 'loads many plugin tasks over a large external package graph within a bounded memory budget'
    Skip if 'ulimit -v is enforced on Linux' not_linux
    Skip if 'node is required' missing_command node
    node -e '
      const projects = {};
      for (let p = 0; p < 10; p++) {
        const targets = {};
        for (const t of ["build", "test", "lint", "build-package"]) targets[t] = { executor: "@probe/plugin:" + t };
        projects["lib" + p] = { type: "lib", data: { root: "libs/lib" + p, targets } };
      }
      const externalNodes = {};
      for (let i = 0; i < 4000; i++) {
        externalNodes["npm:pkg-" + i] = { type: "npm", name: "npm:pkg-" + i, data: { version: "1.0." + i, packageName: "pkg-" + i, hash: "sha512-" + "x".repeat(160) } };
      }
      require("node:fs").writeFileSync(process.argv[1], JSON.stringify({ graph: { nodes: projects, externalNodes, dependencies: {} } }));
    ' "$WORKSPACE/graph.json"
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json")
STAR

    # Each task encoding the graph again needed about 5 GiB of address space.
    # Two malloc arenas keep the reservation independent of the CPU count.
    bounded_query() { (ulimit -v 2097152 && MALLOC_ARENA_MAX=2 struo --format json query targets) | jq -r '.[].id' | grep -c '__'; }
    When call bounded_query
    The status should be success
    The stdout should equal 30
  End

  affected_by() {
    struo --format json query affected-tests --changed-path "$1" | jq -r '.[].id' | sort | tr '\n' ' '
  }

  It 'selects Nx tests without probing task execution tools'
    Skip if 'node is required' missing_command node
    mkdir -p "$SPEC_ROOT/bin" "$WORKSPACE/libs/core" "$WORKSPACE/libs/other"
    touch "$WORKSPACE/libs/core/index.ts" "$WORKSPACE/libs/other/index.ts"
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"graph":{"nodes":{
  "core":{"data":{"root":"libs/core","targets":{"test":{"executor":"nx:run-commands","options":{"command":"true"}}}}},
  "other":{"data":{"root":"libs/other","targets":{"test":{"executor":"nx:run-commands","options":{"command":"true"}}}}}
}}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json")
STAR
    cat > "$SPEC_ROOT/bin/node" <<SH
#!/bin/sh
printf 'node invoked\n' >> '$SPEC_ROOT/node-invocations'
exec '$(command -v node)' "\$@"
SH
    chmod +x "$SPEC_ROOT/bin/node"

    select_without_probe() (
      set -o pipefail
      export PATH="$SPEC_ROOT/bin:$PATH"
      affected_by libs/core/index.ts || return
      printf '\n'
      if test -f "$SPEC_ROOT/node-invocations"; then cat "$SPEC_ROOT/node-invocations"; fi
    )
    When call select_without_probe
    The status should be success
    The stdout should equal 'core__test '
  End

  It 'still selects Nx coverage suites through provider-only inputs'
    Skip if 'node is required' missing_command node
    Skip if 'Python 3 is required' missing_command python3
    mkdir -p "$WORKSPACE/libs/core" "$WORKSPACE/config" "$WORKSPACE/node_modules/.bin"
    touch "$WORKSPACE/libs/core/index.ts" "$WORKSPACE/config/shared.js"
    printf '#!/bin/sh\nprintf "30.0.0\\n"\n' > "$WORKSPACE/node_modules/.bin/jest"
    chmod +x "$WORKSPACE/node_modules/.bin/jest"
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"namedInputs":{},"graph":{"nodes":{
  "core":{"data":{"root":"libs/core","targets":{"test":{"executor":"nx:run-commands","options":{"command":"jest"}}}}}
}}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json")
STAR

    compare_selection() (
      set -o pipefail
      printf 'ordinary: '; affected_by config/shared.js || return
      printf '\ncoverage: '
      add_arguments nx 'coverage_per_test = True, coverage_sources = ["libs/core/index.ts"]'
      affected_by config/shared.js
    )
    When call compare_selection
    The status should be success
    The line 1 of stdout should equal 'ordinary: '
    The line 2 of stdout should equal 'coverage: core__test '
  End

  It 'selects tests for named workspace inputs but not unowned files'
    mkdir -p "$WORKSPACE/libs/core" "$WORKSPACE/libs/other" "$WORKSPACE/config" "$WORKSPACE/settings"
    touch "$WORKSPACE/libs/core/index.ts" "$WORKSPACE/libs/other/index.ts" "$WORKSPACE/config/shared.ts" "$WORKSPACE/settings/extra.json" "$WORKSPACE/README.md" "$WORKSPACE/pnpm-lock.yaml" "$WORKSPACE/tsconfig.base.json"
    printf '%s\n' '{}' > "$WORKSPACE/nx.json"
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"namedInputs":{"default":["{projectRoot}/**/*"],"shared":["{workspaceRoot}/config/*.{ts,mts}","{workspaceRoot}/settings/**.json","{workspaceRoot}/nx.json"]},"graph":{"nodes":{
  "core":{"name":"core","type":"lib","data":{"root":"libs/core","targets":{"test":{"executor":"nx:run-commands","options":{"command":"true"},"inputs":["default","shared"]}}}},
  "other":{"name":"other","type":"lib","data":{"root":"libs/other","targets":{"test":{"executor":"nx:run-commands","options":{"command":"true"}}}}}
},"dependencies":{}}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", srcs = ["nx.json"], graph_file = "graph.json")
STAR

    selections() {
      printf 'shared: '; affected_by config/shared.ts && echo
      printf 'readme: '; affected_by README.md && echo
      printf 'source: '; affected_by libs/other/index.ts && echo
      printf 'manifest: '; affected_by nx.json && echo
      printf 'lock: '; affected_by pnpm-lock.yaml && echo
      printf 'snapshot: '; affected_by graph.json && echo
      printf 'tsconfig: '; affected_by tsconfig.base.json && echo
      printf 'settings: '; affected_by settings/extra.json && echo
      printf 'removed package: '; affected_by libs/removed/package.json
    }
    When call selections
    The status should be success
    The line 1 of stdout should equal 'shared: core__test '
    The line 2 of stdout should equal 'readme: '
    The line 3 of stdout should equal 'source: other__test '
    The line 4 of stdout should equal 'manifest: core__test other__test '
    The line 5 of stdout should equal 'lock: core__test other__test '
    The line 6 of stdout should equal 'snapshot: core__test other__test '
    The line 7 of stdout should equal 'tsconfig: core__test other__test '
    The line 8 of stdout should equal 'settings: core__test '
    The line 9 of stdout should equal 'removed package: core__test other__test '
  End

  It 'selects the tests of projects that depend on a changed project, like nx affected'
    mkdir -p "$WORKSPACE/apps/app" "$WORKSPACE/libs/core" "$WORKSPACE/libs/ui" "$WORKSPACE/libs/other"
    for root in apps/app libs/core libs/ui libs/other; do printf x > "$WORKSPACE/$root/index.ts"; done
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"graph": {"nodes": {
  "app": {"type": "app", "data": {"root": "apps/app", "targets": {"test": {"executor": "nx:run-commands", "options": {"command": "true"}}}}},
  "ui": {"type": "lib", "data": {"root": "libs/ui", "targets": {"test": {"executor": "nx:run-commands", "options": {"command": "true"}}}}},
  "core": {"type": "lib", "data": {"root": "libs/core", "targets": {"test": {"executor": "nx:run-commands", "options": {"command": "true"}}}}},
  "other": {"type": "lib", "data": {"root": "libs/other", "targets": {"test": {"executor": "nx:run-commands", "options": {"command": "true"}}}}},
  "tools": {"type": "lib", "data": {"root": ".", "targets": {"test": {"executor": "nx:run-commands", "options": {"command": "true"}}}}}
}, "dependencies": {
  "app": [{"source": "app", "target": "ui", "type": "static"}, {"source": "app", "target": "npm:react", "type": "static"}],
  "ui": [{"source": "ui", "target": "core", "type": "implicit"}, {"source": "ui", "target": "tools", "type": "static"}],
  "core": [], "other": [], "tools": [{"source": "tools", "target": "other", "type": "static"}]
}}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json")
STAR

    selections() {
      affected_by libs/core/index.ts && echo
      affected_by libs/other/index.ts && echo
      affected_by README.md
    }
    When call selections
    The status should be success
    The line 1 of stdout should equal 'app__test core__test tools__test ui__test '
    The line 2 of stdout should equal 'app__test other__test tools__test ui__test '
    The line 3 of stdout should equal 'tools__test '
  End

  It 'runs test tasks that are not named test, such as test:lib, when test_targets names them'
    Skip if 'node is required' missing_command node
    mkdir -p "$WORKSPACE/libs/core"
    printf x > "$WORKSPACE/libs/core/index.ts"
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"graph": {"nodes": {"core": {"type": "lib", "data": {"root": "libs/core", "targets": {
  "build": {"executor": "nx:run-commands", "options": {"command": "true"}},
  "test:lib": {"executor": "nx:run-commands", "dependsOn": ["build"], "options": {"command": "printf tested > tested.txt", "cwd": "libs/core"}},
  "test:lib:dev": {"executor": "nx:run-commands", "options": {"command": "sleep 600"}}
}}}}, "dependencies": {"core": []}}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(
    name = "nx",
    graph_file = "graph.json",
    test_targets = ["test:lib"],
)
STAR

    named_tests() {
      target_ids | grep core__ || return
      affected_by libs/core/index.ts && echo
      struo --format json test core__test_lib | jq -r .status || return
      cat "$WORKSPACE/libs/core/tested.txt"
    }
    When call named_tests
    The status should be success
    The line 1 of stdout should equal 'nx_task core__build'
    The line 2 of stdout should equal 'nx_test core__test_lib'
    The line 3 of stdout should equal 'core__test_lib '
    The line 4 of stdout should equal 'completed'
    The line 5 of stdout should equal 'tested'
  End

  It 'applies every upstream dependsOn entry past a project that lacks one of the targets, like Nx'
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"graph": {"nodes": {
  "app": {"type": "app", "data": {"root": "app", "targets": {"build": {"executor": "nx:run-commands", "dependsOn": ["^build", "^compile"], "options": {"command": "true"}}}}},
  "mid": {"type": "lib", "data": {"root": "mid", "targets": {
    "build": {"executor": "nx:run-commands", "dependsOn": [{"target": "compile", "dependencies": true}], "options": {"command": "true"}},
    "lint": {"executor": "nx:run-commands", "dependsOn": [{"target": "build", "projects": ["app"], "dependencies": true}], "options": {"command": "true"}}
  }}},
  "base": {"type": "lib", "data": {"root": "base", "targets": {
    "build": {"executor": "nx:run-commands", "options": {"command": "true"}},
    "compile": {"executor": "nx:run-commands", "options": {"command": "true"}}
  }}}
}, "dependencies": {
  "app": [{"source": "app", "target": "mid", "type": "static"}],
  "mid": [{"source": "mid", "target": "base", "type": "static"}],
  "base": []
}}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json", targets = [])
STAR

    edges_of() {
      struo query "MATCH (a:Target)-[:DEPENDS_ON]->(b:Target) WHERE a.id = \"$1\" RETURN b.id" --format json |
        jq -r '.rows[][0]' | sort | tr '\n' ' '
    }
    both_edges() { edges_of app__build && echo && edges_of mid__build && echo && edges_of mid__lint; }
    When call both_edges
    The status should be success
    The line 1 of stdout should equal 'base__build base__compile mid__build '
    The line 2 of stdout should equal 'base__compile '
    The line 3 of stdout should equal 'app__build '
  End

  It 'runs project-qualified prerequisites without mistaking a local colon target for one'
    Skip if 'node is required' missing_command node
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"graph":{"nodes":{
  "app":{"type":"app","data":{"root":"app","targets":{
    "build":{"executor":"nx:run-commands","dependsOn":["app:build","tools:\"build:self\"","tools:local","tools:check:prod"],"options":{"command":"test -f built && test -f local"}},
    "tools:local":{"executor":"nx:run-commands","options":{"command":"touch local"}},
    "tools:check":{"executor":"nx:run-commands","configurations":{"prod":{}},"options":{"command":"exit 20"}}
  }}},
  "tools":{"type":"lib","data":{"root":"tools","targets":{
    "build:self":{"executor":"nx:run-commands","options":{"command":"touch built"}},
    "local":{"executor":"nx:run-commands","options":{"command":"exit 19"}},
    "check:prod":{"executor":"nx:run-commands","options":{"command":"exit 21"}}
  }}}
},"dependencies":{}}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json")
STAR

    When call struo --format json build app__build
    The status should be success
    The stdout should include 'app__build'
    The path "$WORKSPACE/built" should be file
    The path "$WORKSPACE/local" should be file
  End

  build_cache() { struo --format json build "$1" | jq -r .cache; }

  It 'keeps installed packages out of the Nx graph fingerprint'
    Skip if 'node is required' missing_command node
    mkdir -p "$WORKSPACE/app/node_modules/.bin"
    printf x > "$WORKSPACE/app/index.ts"
    printf 'node_modules\n' > "$WORKSPACE/.gitignore"
    printf '#!/bin/sh\nprintf initial > ../output\n' > "$WORKSPACE/app/node_modules/.bin/cli"
    chmod +x "$WORKSPACE/app/node_modules/.bin/cli"
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"graph":{"nodes":{"app":{"type":"app","data":{"root":"app","targets":{
  "build":{"executor":"nx:run-commands","options":{"command":"cli","cwd":"app"},"outputs":["{workspaceRoot}/output"]}
}}}},"dependencies":{}}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json")
STAR

    graph_sources() {
      first=$(struo --format json query graph-fingerprint) || return
      test "$(build_cache app__build)" = miss || return
      test "$(build_cache app__build)" = hit || return
      printf '#!/bin/sh\nprintf updated > ../output\n' > "$WORKSPACE/app/node_modules/.bin/cli"
      test "$(build_cache app__build)" = miss || return
      test "$(cat "$WORKSPACE/output")" = updated || return
      second=$(struo --format json query graph-fingerprint) || return
      test "$first" = "$second" || return
      printf changed >> "$WORKSPACE/app/index.ts"
      third=$(struo --format json query graph-fingerprint) || return
      test "$second" != "$third" || return
      printf 'only source edit changed the fingerprint\n'
    }
    When call graph_sources
    The status should be success
    The stdout should equal 'only source edit changed the fingerprint'
  End

  It 'keeps outputs declared with a trailing slash out of other tasks inputs'
    Skip if 'node is required' missing_command node
    mkdir -p "$WORKSPACE/app"
    printf x > "$WORKSPACE/app/index.ts"
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"graph": {"nodes": {"app": {"type": "app", "data": {"root": "app", "targets": {
  "build": {"executor": "nx:run-commands", "outputs": ["{options.outputPath}"],
    "options": {"outputPath": "staging/../dist-app/", "command": "mkdir -p dist-app && date +%s%N > dist-app/out.txt"}},
  "lint": {"executor": "nx:run-commands", "options": {"command": "true"}}
}}}}, "dependencies": {}}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json")
STAR

    lint_around_build() {
      build_cache app__lint && build_cache app__build >/dev/null && build_cache app__lint
    }
    When call lint_around_build
    The status should be success
    The stdout should equal 'miss
hit'
  End

  It 'keeps TypeScript build info that tools write into node_modules out of task inputs'
    Skip if 'node is required' missing_command node
    mkdir -p "$WORKSPACE/app" "$WORKSPACE/node_modules/vitest/dist"
    printf x > "$WORKSPACE/app/index.ts"
    printf '%s\n' 'module.exports = 1' > "$WORKSPACE/node_modules/vitest/dist/index.js"
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"graph": {"nodes": {"app": {"type": "app", "data": {"root": "app", "targets": {
  "lint": {"executor": "nx:run-commands", "options": {"command": "true"}}
}}}}, "dependencies": {}}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json")
STAR

    typecheck_writes() {
      build_cache app__lint || return
      # Vitest's typecheck leaves an incremental build file in its package.
      printf '{"v":1}' > "$WORKSPACE/node_modules/vitest/dist/tsconfig.tmp.tsbuildinfo"
      build_cache app__lint || return
      printf '%s\n' 'module.exports = 2' > "$WORKSPACE/node_modules/vitest/dist/index.js"
      build_cache app__lint
    }
    When call typecheck_writes
    The status should be success
    The stdout should equal 'miss
hit
miss'
  End

  It 'keeps install records and tool caches in node_modules out of task inputs, but not package stores'
    Skip if 'node is required' missing_command node
    mkdir -p "$WORKSPACE/app" "$WORKSPACE/node_modules/.bin" "$WORKSPACE/node_modules/.pnpm/a@1/node_modules/a"
    printf x > "$WORKSPACE/app/index.ts"
    printf old > "$WORKSPACE/node_modules/.bin/tool"
    printf old > "$WORKSPACE/node_modules/.pnpm/a@1/node_modules/a/index.js"
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"graph": {"nodes": {"app": {"type": "app", "data": {"root": "app", "targets": {
  "lint": {"executor": "nx:run-commands", "options": {"command": "true"}}
}}}}, "dependencies": {}}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json")
STAR

    install_state() {
      build_cache app__lint || return
      # pnpm records the checkout path and install time; Vitest keeps a cache.
      printf 'virtualStoreDir: %s\n' "$WORKSPACE" > "$WORKSPACE/node_modules/.modules.yaml"
      mkdir -p "$WORKSPACE/node_modules/.vitest-cache" "$WORKSPACE/app/node_modules/.cache"
      printf 1 > "$WORKSPACE/node_modules/.vitest-cache/results"
      printf 1 > "$WORKSPACE/app/node_modules/.cache/eslint"
      build_cache app__lint || return
      printf new > "$WORKSPACE/node_modules/.bin/tool"
      build_cache app__lint || return
      printf new > "$WORKSPACE/node_modules/.pnpm/a@1/node_modules/a/index.js"
      build_cache app__lint || return
      # Bun keeps package files in .bun; prisma generate writes .prisma.
      mkdir -p "$WORKSPACE/node_modules/.bun/b@1/node_modules/b" "$WORKSPACE/node_modules/.prisma/client"
      printf new > "$WORKSPACE/node_modules/.bun/b@1/node_modules/b/index.js"
      build_cache app__lint || return
      printf new > "$WORKSPACE/node_modules/.prisma/client/index.js"
      build_cache app__lint
    }
    When call install_state
    The status should be success
    The stdout should equal 'miss
hit
miss
miss
miss
miss'
  End

  It 'keeps gitignored and nxignored files out of task inputs, as Nx does'
    Skip if 'node is required' missing_command node
    mkdir -p "$WORKSPACE/app/fixtures" "$WORKSPACE/app/notes"
    printf x > "$WORKSPACE/app/index.ts"
    printf '%s\n' 'fixtures/out/*' '!fixtures/out/keep.json' > "$WORKSPACE/app/.gitignore"
    printf '%s\n' 'notes/' > "$WORKSPACE/app/.nxignore"
    cat > "$WORKSPACE/graph.json" <<'JSON'
{"graph": {"nodes": {"app": {"type": "app", "data": {"root": "app", "targets": {
  "lint": {"executor": "nx:run-commands", "options": {"command": "true"}}
}}}}, "dependencies": {}}}
JSON
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_workspace(name = "nx", graph_file = "graph.json")
STAR

    ignored_writes() {
      build_cache app__lint || return
      # A test byproduct and a note the ignore files exclude.
      mkdir -p "$WORKSPACE/app/fixtures/out"
      printf generated > "$WORKSPACE/app/fixtures/out/en.json"
      printf note > "$WORKSPACE/app/notes/todo.md"
      build_cache app__lint || return
      # A file the ignore rules re-include, then a source file.
      printf kept > "$WORKSPACE/app/fixtures/out/keep.json"
      build_cache app__lint || return
      printf y > "$WORKSPACE/app/index.ts"
      build_cache app__lint || return
      # Editing an ignore file changes what the task reads.
      printf '%s\n' 'fixtures/other' > "$WORKSPACE/app/.gitignore"
      build_cache app__lint
    }
    When call ignored_writes
    The status should be success
    The stdout should equal 'miss
hit
miss
miss
miss'
  End

  It 'accepts plugin executors that return their result instead of yielding it, like ng-packagr'
    Skip if 'node is required' missing_command node
    mkdir -p "$WORKSPACE/node_modules/@nx/devkit"
    printf '%s\n' '{"name":"@nx/devkit","main":"index.js"}' > "$WORKSPACE/node_modules/@nx/devkit/package.json"
    cat > "$WORKSPACE/node_modules/@nx/devkit/index.js" <<'JS'
exports.readJsonFile = () => ({});
// @nx/angular:package returns its result from an async generator.
exports.runExecutor = async function* () {
  require('node:fs').writeFileSync('result.txt', 'returned');
  return { success: true };
};
JS
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_task(
    name = "probe",
    project = "app",
    task = "build",
    runnable = True,
    executor = "probe:return",
    outputs = ["result.txt"],
    executor_graph = "{\"nodes\":{\"app\":{\"name\":\"app\",\"type\":\"app\",\"data\":{\"root\":\".\",\"targets\":{\"build\":{\"executor\":\"probe:return\"}}}}},\"dependencies\":{}}",
)
STAR

    When call struo --format json build probe
    The status should be success
    The stderr should be blank
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/result.txt" should equal 'returned'
  End

  It 'lets plugin executors fork Node.js workers in an ES module workspace'
    Skip if 'node is required' missing_command node
    mkdir -p "$WORKSPACE/node_modules/@nx/devkit"
    printf '%s\n' '{"type":"module"}' > "$WORKSPACE/package.json"
    printf '%s\n' '{"name":"@nx/devkit","main":"index.js"}' > "$WORKSPACE/node_modules/@nx/devkit/package.json"
    cat > "$WORKSPACE/node_modules/@nx/devkit/index.js" <<'JS'
const { fork } = require('node:child_process');
exports.readJsonFile = () => ({});
exports.runExecutor = async function* () {
  // Like jest-worker, pass a copy of the parent's Node.js flags to the worker.
  const execArgv = process.execArgv.filter((flag) => !flag.startsWith('--inspect'));
  const code = await new Promise((resolve) => fork(require.resolve('./worker.js'), [], { execArgv }).on('exit', resolve));
  yield { success: code === 0 };
};
JS
    printf '%s\n' "require('node:fs').writeFileSync('result.txt', 'forked')" > "$WORKSPACE/node_modules/@nx/devkit/worker.js"
    cat > "$WORKSPACE/struo.star" <<'STAR'
nx_task(
    name = "probe",
    project = "app",
    task = "build",
    runnable = True,
    executor = "probe:fork",
    outputs = ["result.txt"],
    executor_graph = "{\"nodes\":{\"app\":{\"name\":\"app\",\"type\":\"app\",\"data\":{\"root\":\".\",\"targets\":{\"build\":{\"executor\":\"probe:fork\"}}}}},\"dependencies\":{}}",
)
STAR

    When call struo --format json build probe
    The status should be success
    The stderr should be blank
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/result.txt" should equal 'forked'
  End

  compiler_dependency_outputs() {
    result=$(struo --format json build app__build) || return
    printf '%s\n' "$result" | jq -er '.cache == "miss"' >/dev/null || return
    rm -rf "$WORKSPACE/dist"
    result=$(struo --format json build app__build) || return
    printf '%s\n' "$result" | jq -er '.cache == "hit"' >/dev/null || return
    (cd "$WORKSPACE" && node -e 'console.log(require("./dist/app/index.js").answer, require("./dist/app/package.json").dependencies.tslib)') || return
    struo --format json build app__bundle >/dev/null || return
    rm "$WORKSPACE/generated/bundle.js" || return
    struo --format json build app__bundle | jq -er .cache || return
    test -f "$WORKSPACE/generated/bundle.js"
  }

  It 'retains external package dependencies for Nx 17 compiler actions and cache restoration'
    Skip if 'node and npm are required' nx_toolchain_unavailable
    cat > "$WORKSPACE/package.json" <<'JSON'
{"name":"nx17-probe","private":true,"dependencies":{"tslib":"2.4.1"},"devDependencies":{"nx":"17.1.3","@nx/js":"17.1.3","typescript":"5.2.2"}}
JSON
    Skip if 'npm install failed; skipping (offline?)' fixture_install_failed
    printf '%s\n' '{"plugins":["./dotenv-plugin.cjs"]}' > "$WORKSPACE/nx.json"
    printf '%s\n' 'STRUO_NX_GRAPH_BASE=loaded' 'STRUO_NX_GRAPH_VALUE=${STRUO_NX_GRAPH_BASE}-local' > "$WORKSPACE/.local.env"
    printf '%s\n' 'STRUO_NX_GRAPH_VALUE=wrong' > "$WORKSPACE/.env.local"
    cat > "$WORKSPACE/dotenv-plugin.cjs" <<'JS'
module.exports = {
  name: 'dotenv-probe',
  createNodes: ['**/project.json', () => {
    if (process.env.STRUO_NX_GRAPH_VALUE !== 'loaded-local') {
      throw new Error('root dotenv precedence and expansion were not preserved');
    }
    return { projects: {} };
  }],
};
JS
    printf '%s\n' '{"compilerOptions":{"importHelpers":true,"declaration":true,"module":"commonjs","target":"es2018","types":[]}}' > "$WORKSPACE/tsconfig.base.json"
    mkdir -p "$WORKSPACE/packages/app/src"
    printf '%s\n' 'export const answer: number = 42;' > "$WORKSPACE/packages/app/src/index.ts"
    printf '%s\n' '{"extends":"../../tsconfig.base.json","include":["src/**/*.ts"]}' > "$WORKSPACE/packages/app/tsconfig.lib.json"
    cat > "$WORKSPACE/packages/app/project.json" <<'JSON'
{"name":"app","sourceRoot":"packages/app/src","projectType":"library","targets":{"build":{"executor":"@nx/js:tsc","outputs":["{options.outputPath}"],"options":{"outputPath":"dist/app","main":"packages/app/src/index.ts","rootDir":"packages/app/src","tsConfig":"packages/app/tsconfig.lib.json","assets":[],"updateBuildableProjectDepsInPackageJson":true}},"lint":{"dependsOn":["bundle"],"command":"true"},"bundle":{"executor":"nx:run-commands","outputs":["{workspaceRoot}/generated/*.{js,ts}","!{workspaceRoot}/generated/manual/**/*"],"options":{"command":"mkdir -p generated && touch generated/bundle.js"}}}}
JSON

    When call compiler_dependency_outputs
    The status should be success
    The stderr should be blank
    The stdout should equal '42 2.4.1
hit'
  End
End
