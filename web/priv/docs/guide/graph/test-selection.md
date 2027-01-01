# Run Affected Tests

After a small edit, you can run just the tests that depend on the files you changed. Preview the test selection with `struo query test-plan --changed-path src/library.rs` to see which tests would run for that file.

Struo can miss a test if it doesn't know about a file the test reads. Compare the selection with a full run before relying on it in CI.

::: cards
- checkup_list [Inspect affected tests](/reference/cli/query/test-plan): Check why Struo chose each test for your changes.

  Help me inspect affected-test selection for a local change. Read https://struo.run/docs-markdown/guide/graph/test-selection for the exact steps. Start with graph-based selection and use the complete changed-file list, including uncommitted edits.

  First preview the test plan and explain why Struo selected each target, including any conservative fallback. Then inspect the selected tests for side effects. If they're safe to run locally, run them with the same changed paths. Otherwise explain why you stopped. Report selected targets, executed test totals, and the exit status. Identify where a full test run remains necessary; don't claim selection proves all tests pass.

  Keep changes local. Do not commit just to enable coverage selection or configure a provider. Do not push, publish, deploy, or change shared infrastructure. Report unavailable coverage checks rather than substituting unsupported commands.
:::

<!-- reference -->

Struo already skips a test whose files haven't changed when it can find an earlier result. Selection also helps with tests that can't be cached, and avoids checking each target. Graph-based selection needs no additional setup.

## Plan affected tests before running

Pass the files that changed. Struo follows the graph from those files to
every test that depends on them:

```sh
struo query test-plan --changed-path src/library.rs
```

This lists the tests without running them. Add `--format json` to see why Struo selected each target and whether it fell back to a wider run. To run the selected tests:

```sh
struo test --changed-path src/library.rs
```

Repeat `--changed-path` for each file. Without any paths, `struo test` runs the
default suite. This Bash script stops if Git fails and skips the run if the pull
request has no changes. It keeps names with spaces intact and includes both
paths of a renamed file.

```bash
files=$(mktemp) || exit 1
trap 'rm -f "$files"' EXIT
git diff --name-only --no-renames -z origin/main...HEAD > "$files" || exit 1
args=()
while IFS= read -r -d '' path; do
    args+=("--changed-path=$path")
done < "$files"
if ((${#args[@]})); then
    struo test "${args[@]}"
fi
```

Run the script at the repository root. Replace `origin/main` with the pull
request's base branch. This comparison covers committed changes only. For local
work, include staged, unstaged and untracked files too.

Struo can select extra tests when it can't tell what a file affects. To catch
tests it misses, run `struo test --all` on a schedule or on your main branch.

## Coverage-assisted selection

Following the graph can run more tests than needed, because one changed file
selects every test in the targets that use it. Coverage records which code each
test ran. With it, Struo can run only the tests that ran the code you changed.

The result is an estimate based on earlier runs. Keep running all your tests on
the default branch, both to catch what it misses and to record fresh coverage.

### Record what each test covers

Turn it on for a test target:

```starlark
vitest_test(
    name = "tests",
    srcs = ["src/**/*.js", "test/**/*.test.js"],
    coverage_per_test = True,
    coverage_sources = ["src/**/*.js"],
)
```

This works for Go, pytest, RSpec, Minitest, Jest, Vitest, Rust, JVM and Android
host tests, ExUnit, CTest, Zig, Bazel, ShellSpec, and Apple tests that run on
macOS. The page of each [target kind](/reference/prelude/) says what else it
needs. Tests on Android devices and Apple simulators always run in full.

Then run every test on your default branch and send the coverage to your provider:

```sh
struo test --all --coverage-report
```

If a build flag selects your instrumented targets, pass the same `--config`
value to `--coverage-report` and `--coverage-selection`. These runs don't reuse
cached test results for tests that need measurement.

### Run the tests a change needs

On other branches, ask for a selection:

```sh
struo test --all --coverage-selection
```

Struo prints what it decided:

```text
Struo: coverage-based test selection: 2 of 4 tests selected, 2 skipped
```

Some tests always run, because Struo can't record what they cover: ignored tests,
and tests it can't isolate, such as ones that start processes. The lines they run
don't count as covered. When Struo reports coverage, it prints how many of a
target's tests this applies to.

If the provider has no coverage for the project yet or can't be reached, or your
checkout has uncommitted changes, Struo falls back to the graph's selection
and says why.

Commit your work first, and run from the directory with `struo.star`.
The provider compares your commit with the last fully tested one, so a shallow clone in
CI works. If you use `--changed-path` instead of `--all`, list every file that
changed since that commit.

Your provider can also have its own test selection rules for a branch, and those
win. A rule can ask Struo to run everything, or to record coverage during the run.

### Choose the files that count

A change to a file outside `coverage_sources` that the tests depend on, such as a
lockfile or `struo.star`, runs the whole target. Adjust which files do that in
`struo.star`:

```starlark
coverage(paths = ["crates/**", "Cargo.toml", "Cargo.lock"])
test_selection(tracked_files = ["crates/core/migrations/**", "!docs/**"])
```

`coverage` limits both features to these files, which helps when a repository
holds several products. `tracked_files` adds files whose change runs whole
targets, and `!` removes some. Each list can hold up to 1,000 patterns.

### Save the selection for later

To choose tests in one job and run them in another, save a plan:

```sh
struo query test-plan --changed-path lib/source.go --coverage-selection --format json > plan.json
struo test --plan plan.json
```

A saved plan leaves out only whole targets, so it can run more tests than the
direct command. To run its parts in several jobs, see
[Test Sharding](/guide/graph/test-sharding).

## Next steps

- [Preview two test plans](/examples/affected-tests): see how a change to a shared file affects selection.
- [Test Sharding](/guide/graph/test-sharding): divide the selected
  tests between jobs.
- [Use Struo in CI](/guide/ci): the workflow these commands go in.
- [`struo test`](/reference/cli/test): every selection option.
