# Test Selection and Sharding with Tuist

Leave out tests your change doesn't touch, based on what each test ran before, and
let Tuist split the rest across CI jobs. Both need a project
[connected to Tuist](/guide/infrastructure/tuist#create-and-connect-a-project).

## Coverage-assisted selection

Struo's normal selection follows the build graph: change a file, and every test
of every target that uses it runs. Coverage says more. If Tuist knows which tests
ran the code you changed, Struo can run only those.

The result is an estimate based on earlier runs. Keep running all your tests on
the default branch, both to catch what it misses and to give Tuist fresh data.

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

Then run every test on your default branch and send the coverage to Tuist:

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

If Tuist has no coverage for the project yet, your checkout has uncommitted
changes, or Tuist can't be reached, Struo falls back to the build graph's
selection and says why.

Commit your work first, and run from the directory with the root `struo.toml`.
Tuist compares your commit with the last fully tested one, so a shallow clone in
CI works. If you use `--changed-path` instead of `--all`, list every file that
changed since that commit.

If your Tuist project has test selection rules for the branch, those rules win. A
rule can ask Struo to run everything, or to record coverage during the run.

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
targets, and `!` removes some. Tuist accepts up to 1,000 patterns in each list.

### Save the selection for later

To choose tests in one job and run them in another, save a plan:

```sh
struo query test-plan --changed-path lib/source.go --coverage-selection --format json > plan.json
struo test --plan plan.json
```

A saved plan leaves out only whole targets, so it can run more tests than the
direct command.

## Distribute tests through Tuist

Tuist can keep the test plan and give each CI job its part, called a shard.

After a full test run, make the plan in one job:

```sh
struo query test-plan --shards 4 --reference "$CI_EXECUTION_ID" --format json
```

```json
{"shard_plan_id":"<UUID>","shards":[0,1,2,3]}
```

`--reference` identifies this CI run. Struo detects it on supported CI services,
so you can leave it out there. Add `--changed-path` or `--coverage-selection` to
split only the affected tests.

Start one job for each number in `shards`:

```sh
struo test --shard-plan "$SHARD_PLAN_ID" --shard-index "$SHARD_INDEX" --jobs 4
```

A job with nothing to do succeeds. A job fails when a test fails or a result is
missing.

You can set `TUIST_SHARD_PLAN_ID` and `TUIST_SHARD_INDEX` in the environment
instead of passing the options.

### Rerun a shard

Raise `--shard-attempt` each time you repeat a shard. On GitHub Actions, Struo
reads the attempt number for you. To replace the report of the same attempt,
raise `--shard-report-revision`.

## Next steps

- [Choose Which Tests Run](/guide/graph/test-selection): selection and splitting
  without a provider.
- [Tuist](/guide/infrastructure/tuist): connect a project and sign in.
- [`struo test`](/reference/cli/test): every option.
