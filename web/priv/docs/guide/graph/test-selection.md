# Test selection

After a small edit, you can run just the tests that depend on the files you changed. Tell Struo which files those are, and it follows the graph from them to the tests. It selects whole targets, so a target that covers every test file runs all of them. Declare smaller test targets to run less.

A test whose files haven't changed is usually skipped anyway, because Struo finds its earlier result in the cache. Selecting tests first helps when some of them can't be cached, or when a repository has so many that checking each one takes time.

Struo can miss a test if it doesn't know about a file the test reads. Compare the selection with a full run before you rely on it in CI.

## Plan affected tests before running

Pass a file that changed:

```sh
struo query test-plan --changed-path src/library.rs
```

This lists the tests without running them. Add `--format json` to see why Struo selected each target and whether it fell back to a wider run. To run the selected tests:

```sh
struo test --changed-path src/library.rs
```

Repeat `--changed-path` for each file. This Bash script does that for a pull request.
It stops if Git fails, keeps names with spaces intact, and includes both paths of a
renamed file. It also checks for two cases first: without any paths, `struo test` would
run the default suite, and when no test is affected, it would exit with an error.

```bash
files=$(mktemp) || exit 1
trap 'rm -f "$files"' EXIT
git diff --name-only --no-renames -z origin/main...HEAD > "$files" || exit 1
args=()
while IFS= read -r -d '' path; do
    args+=("--changed-path=$path")
done < "$files"
if ((${#args[@]} == 0)); then exit 0; fi
affected=$(struo query affected-tests "${args[@]}") || exit 1
echo "$affected"
if [ "$affected" = "affected tests: none" ]; then exit 0; fi
struo test "${args[@]}"
```

Run the script at the repository root. Replace `origin/main` with the pull
request's base branch. This comparison covers committed changes only. For local
work, include staged, unstaged and untracked files too.

Struo can select extra tests when it can't tell what a file affects. For example, if no
target lists your `README.md`, any test might read it, so a change to it can select them
all. List files that no test reads in a target of their own, and a change to them selects
nothing:

```starlark
filegroup(name = "docs", srcs = ["README.md", "docs/**/*.md"])
```

Each pattern has to match at least one file.

To catch tests that the selection misses, run `struo test --all` on a schedule or on your
main branch.

## Coverage-assisted selection

Following the graph can run more tests than needed, because one changed file
selects every test in the targets that use it. Coverage records which code each
test ran. With it, Struo can run only the tests that ran the code you changed. The
records are kept by an [infrastructure provider](/guide/infrastructure/#available-providers)
that supports this.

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
host tests, ExUnit, CTest, Zig, Bazel, ShellSpec, Apple tests that run on
macOS, and Nx or Turborepo tasks that run Jest or Vitest. The page of each [target kind](/reference/prelude/) says what else it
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
struo query test-plan --changed-path src/library.rs --coverage-selection --format json > plan.json
struo test --plan plan.json
```

Write `plan.json` to a directory Git ignores. Otherwise the file itself counts as an
uncommitted change, and Struo falls back to the graph's selection.

A saved plan leaves out only whole targets, so it can run more tests than the
direct command.

## Read next

- [Preview two test plans](/examples/affected-tests): see how a change to a shared file affects selection.
- [Test sharding](/guide/graph/test-sharding): divide the selected
  tests between jobs.
- [CI](/guide/ci#run-only-the-affected-tests): put the selection in a workflow.
