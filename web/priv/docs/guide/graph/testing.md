# Run Tests

Struo runs your existing test suite and saves the results so you can inspect failures later. For a test target named `tests`, run `struo test tests`. To read the last report without running the suite again, use `struo query test-results tests`.

::: cards
- checkup_list [Run and inspect one test target](/reference/cli/test): Read the saved report and check whether your runner can rerun a single test.

  Help me run one safe local test target with Struo and inspect its results. Read https://struo.run/docs-markdown/guide/graph/testing for the exact steps. Prefer discovered tests; otherwise declare one target for the installed runner with all source and test inputs.

  Review tests for external side effects before execution. Run the target, inspect retained results, and report test totals and failures. Repeat it and report whether results were cached or why the kind runs again. If supported, list its test manifest and rerun one exact ID from that list.

  Keep changes local and don't weaken assertions or skip failures. Do not push, publish, deploy, or change shared infrastructure. Show the diff, commands, and verification gaps.
:::

<!-- reference -->

Struo starts your existing runner, such as Jest, pytest, or Go's own; it doesn't replace it.

## Run your first tests

If Struo [reads your project](/guide/graph/ecosystems), its tests are already
there:

```sh
struo query tests
struo test
```

Otherwise, declare them. This `struo.star` covers a project tested with pytest:

```starlark
pytest_test(name = "tests", srcs = ["src/**/*.py", "tests/**/*.py"])
```

`srcs` lists the tests and the code they load. The kind depends on your test
runner, which must already be installed in the project:

| Runner | Target kind |
| --- | --- |
| pytest | [`pytest_test`](/reference/prelude/pytest_test) |
| Vitest | [`vitest_test`](/reference/prelude/vitest_test) |
| Jest | [`jest_test`](/reference/prelude/jest_test) |
| Node.js test runner | [`node_test`](/reference/prelude/node_test) |
| RSpec | [`rspec_test`](/reference/prelude/rspec_test) |
| Minitest | [`minitest_test`](/reference/prelude/minitest_test) |
| ShellSpec | [`shellspec_test`](/reference/prelude/shellspec_test) |

Run all tests, or one target by name:

```sh
struo test
struo test tests
```

```text
struo: ran 1 test batches across 1 local workers, 1 passed, 0 failed, 829 ms
  tests: 12 passed, 0 failed, 0 skipped (12 total)
```

Run it again without changing anything. Struo restores the results instead of
running the tests. A few kinds always run, such as `node_test` and the tests of a
discovered Mix project. Their pages say so.

## Find out why a test failed

Struo prints each failed test with its message:

```text
struo: tests failed in `tests`

  ✗ test/greet.test.js > greets by name
      AssertionError: expected 'Hello, Ada!' to be 'Hello, Ad!'

Run `struo query test-results tests --format json` for the full report
```

## Inspect retained results

Struo keeps the latest results of every target, so you can read them again
without running anything:

```sh
struo query test-results tests
```

Add `--summary-only` for the totals. To see one test, copy its ID from the
results:

```sh
struo query test-results tests --case 'suite::case_name' --format json
```

If a test ran more than once, `--attempt 1` shows its first attempt. Recent runs
and how long they took are in `struo query test-attempts --limit 20`.

## Run one exact unit

After a target has run once, Struo knows the tests in it. List them, then run one
by its ID:

```sh
struo query test-manifest tests
struo test tests --test-unit '<id>'
```

Use an ID from the list and not one you wrote yourself. If you added or renamed
tests, run the whole target once to update the list. Running one test works for
pytest, Vitest, Jest, RSpec, Minitest (by file), Rust, and Android tests. For
other kinds, run the whole target.

## Run tests at the same time

Struo runs as many tests at once as your computer has room for. Limit that with
`--jobs`:

```sh
struo test --jobs 4
```

After the first run of a pytest, Vitest, Jest, RSpec, or Minitest target, Struo
also splits its test files into groups, called batches, and runs those side by
side.

### Tune batching

Change how a target is split with `batching`:

```starlark
batching = "case",
```

- `file` is the default. Tests in one file stay together.
- `case` runs each test on its own. Use it when a few slow tests share a file.
- `target` never splits. Use it when starting the runner is slow, or when tests
  in different files affect each other.

Smaller batches start the runner more often, so measure before you keep a change.
RSpec, Vitest, Jest, and pytest support all three.

## Read results from a tool

Every command here accepts `--format json`. Check the exit status first, then
read the results from the JSON instead of the printed text. Agents can use the
[MCP tools](/reference/mcp/tools), which return the same data.

## Add selection to a project module

You can write your own target kind for a test runner Struo doesn't know. This
command prints a starter and the result format it must produce:

```sh
struo query module-contract --format json
```

The [Modules reference](/reference/modules/) describes the whole contract.

## Next steps

- [Test Selection](/guide/graph/test-selection): run only the tests a
  change affects, and split them across CI jobs.
- [Linting](/guide/graph/linting): check code next to your tests.
- [`struo test`](/reference/cli/test): every option.
