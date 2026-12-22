# Test Selection

Run the tests a change can affect and leave out the rest. Start here once running
every test takes too long.

You may not need this. Struo already skips a test whose files haven't changed, as
long as it can find the earlier result. Selection helps with tests that can't be
cached, and avoids checking each target.

There are two ways to select tests. Following the build graph needs no setup.
Adding coverage leaves out more tests, and needs an infrastructure provider.

## Plan affected tests before running

Pass the files that changed. Struo follows the build graph from those files to
every test that depends on them:

```sh
struo query test-plan --changed-path src/library.rs
```

This lists the tests without running them. To run them:

```sh
struo test --changed-path src/library.rs
```

Repeat `--changed-path` for more files. In a pull request, take the list from
Git:

```sh
struo test $(git diff --name-only origin/main...HEAD | sed 's/^/--changed-path=/')
```

File names with spaces need a safer way to build the list.

If Struo can't tell what a file affects, it runs the tests rather than skipping
them. You may see more tests than you expected, but not fewer. That depends on
your targets listing the files they read, so keep a full `struo test --all` on a
schedule or on your main branch.

## Coverage-assisted selection

Following the build graph can run more tests than needed, because one changed file
selects every test in the targets that use it. Coverage records which code each
test ran. With it, Struo can run only the tests that ran the code you changed.

The result is an estimate based on earlier runs. Keep running all your tests on
the default branch, both to catch what it misses and to record fresh coverage.

::: info Needs a provider
An [infrastructure provider](/guide/infrastructure/#available-providers) keeps the
coverage from earlier runs. [Tuist](/guide/infrastructure/tuist#create-and-connect-a-project)
is the only one that supports this today.
:::

### Record what each test covers

Turn it on for a test target:

```toml
[[target]]
name = "tests"
kind = "vitest_test"
srcs = ["src/**/*.js", "test/**/*.test.js"]

[target.attrs]
coverage_per_test = true
coverage_sources = ["src/**/*.js"]
```

This works for Go, pytest, RSpec, Minitest, Jest, Vitest, Rust, JVM and Android
host tests, ExUnit, CTest, Zig, Bazel, ShellSpec, and Apple tests that run on
macOS. The page of each [target kind](/reference/prelude/) says what else it
needs. Tests on Android devices and Apple simulators always run in full.

Then run every test on your default branch and send the coverage to your provider:

```sh
struo test --all --coverage-report
```

These runs don't reuse cached test results, because the tests must run to be
measured. Expect them to take longer.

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
checkout has uncommitted changes, Struo falls back to the build graph's selection
and says why.

Commit your work first, and run from the directory with the root `struo.toml`.
The provider compares your commit with the last fully tested one, so a shallow clone in
CI works. If you use `--changed-path` instead of `--all`, list every file that
changed since that commit.

Your provider can also have its own test selection rules for a branch, and those
win. A rule can ask Struo to run everything, or to record coverage during the run.

### Choose the files that count

A change to a file outside `coverage_sources` that the tests depend on, such as a
lockfile or `struo.toml`, runs the whole target. Adjust which files do that in the
root `struo.toml`:

```toml
[coverage]
paths = ["crates/**", "Cargo.toml", "Cargo.lock"]

[test_selection]
tracked_files = ["crates/core/migrations/**", "!docs/**"]
```

`[coverage]` limits both features to these files, which helps when a repository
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

- [Test Sharding](/guide/graph/test-sharding): divide the selected
  tests between jobs.
- [Use Struo in CI](/guide/ci): the workflow these commands go in.
- [`struo test`](/reference/cli/test): every selection option.
