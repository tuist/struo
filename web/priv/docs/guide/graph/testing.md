# Testing

You keep the test runner you have, such as Jest, pytest or Go's own. Struo starts it, skips it when nothing the tests read has changed, and keeps the results so you can look at a failure again without repeating the run.

## Run your first tests

If Struo [reads your project](/guide/graph/ecosystems), its tests are already
there:

```sh
struo query tests
struo test
```

If your [`pyproject.toml`](/reference/prelude/python_dependencies) declares pytest,
run `struo lock` before the first test run. Struo discovers the suite as `tests`.

You can also declare suites yourself. This `struo.star` uses an installed pytest:

```starlark
pytest_test(name = "tests", srcs = ["src/**/*.py", "tests/**/*.py"])
```

`srcs` lists the tests and the code they load. This example uses an installed
pytest. To let Struo install it with uv, declare
[`python_dependencies`](/reference/prelude/python_dependencies) and run
`struo lock`. Choose the target kind that matches your runner:

| Runner | Target kind |
| --- | --- |
| pytest | [`pytest_test`](/reference/prelude/pytest_test) |
| Vitest | [`vitest_test`](/reference/prelude/vitest_test) |
| Jest | [`jest_test`](/reference/prelude/jest_test) |
| Node.js test runner | [`node_test`](/reference/prelude/node_test) |
| RSpec | [`rspec_test`](/reference/prelude/rspec_test) |
| Minitest | [`minitest_test`](/reference/prelude/minitest_test) |
| ShellSpec | [`shellspec_test`](/reference/prelude/shellspec_test) |

Run everything you declared:

```sh
struo test --all
```

```text
struo: ran 1 test batches across 1 local workers, 1 passed, 0 failed, 829 ms
  tests: 12 passed, 0 failed, 0 skipped (12 total)
```

Without `--all`, `struo test` can leave out tests that only `struo.star` declares,
for example when Struo also finds a native project or a GitHub workflow.

While you work on one part, name its target. Run this twice:

```sh
struo test tests
```

The second time, Struo says `cached` and restores the results instead of running the
tests. A few kinds always run, such as `node_test` and the tests of a discovered Mix
project. Their pages say so.

## Find out why a test failed

Struo prints each failed test with its message:

```text
struo: tests failed in `tests`

  ✗ test/greet.test.js > greets by name
      AssertionError: expected 'Hello, Ada!' to be 'Hello, Ad!'

Run `struo query test-results tests --format json` for the full report
```

If the runner stops before it reaches a test, for example because a file can't be imported,
there is no failed test to list. The runner's own error is in the output of `struo test`.

`node_test` prints only the counts. Its messages are in `node.tap`, in the target's test output,
such as `.struo/out/unit/test/node.tap` for a target named `unit`.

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

After a whole target has passed, Struo knows the tests in it. List them, then run one
by its ID:

```sh
struo query test-manifest tests
struo test tests --test-unit '<id>'
```

Use an ID from the list and not one you wrote yourself. Struo updates the list when the
whole target passes. After you edit a file the tests read, or while a test fails, it says
the list is stale, and you run the whole target again. The first line of the list says
`filtering=unsupported` when the runner can't run a single test. Then run the whole
target.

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

## Read results from a program

Every command here accepts `--format json`. Check the exit status first, then
read the results from the JSON instead of the printed text. Agents can use the
[MCP tools](/reference/mcp/tools), which return the same data.

## Use a runner Struo doesn't know

You can write your own target kind for it. This command prints a starter and the
result format it must produce:

```sh
struo query module-contract --format json
```

The [Modules reference](/reference/modules/) describes the whole contract.

## Read next

- [Test selection](/guide/graph/test-selection): run only the tests a change
  affects.
- [Test sharding](/guide/graph/test-sharding): divide a long suite between CI jobs.
- [`struo test`](/reference/cli/test): look up every option.
