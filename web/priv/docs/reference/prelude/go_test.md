# `go_test`

A `go_test` compiles the tests of one Go package and runs them. Declare one for each package with
tests. For a module with a `go.mod`, Struo creates these targets through
[`go_workspace`](/reference/prelude/go_workspace).

## Example

```starlark
go_test(
    name = "GreetingTests",
    srcs = ["internal/greeting/greeting_test.go"],
    dependencies = {"target_under_test": ["Greeting"]},
    package = "./internal/greeting",
    labels = ["unit"],
)
```

Print the complete starter, with its source files:

```sh
struo query example go_test go-comprehensive
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `args` | list&lt;string&gt; | no | `[]` | Arguments passed to the compiled test binary |
| `test_env` | map&lt;string, string&gt; | no | `{}` | Test environment values |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment names inherited by the runner |
| `rundir` | string | no | empty | Package-relative working directory for the test binary |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed through generic test discovery |
| `timeout_ms` | int | no | empty | Optional test timeout in milliseconds |
| `cover_packages` | list&lt;string&gt; | no | `[]` | Import path patterns included in coverage instrumentation |
| `coverage_per_test` | bool | no | `false` | Measure which code each test runs. See [coverage of each test](#coverage-of-each-test). Without `cover_packages`, it measures `./...` |
| `fail_fast` | bool | no | `false` | Stop after the first failing test |
| `short` | bool | no | `false` | Request Go short test mode |
| `count` | int | no | `0` | Run selected tests this many times when greater than zero |
| `parallel` | int | no | `0` | Maximum tests run concurrently inside the test binary |
| `shuffle` | string | no | empty | `on`, `off`, or a shuffle seed |

It also accepts every [common Go attribute](/reference/prelude/go_source#common-go-attributes) and
the link attributes of [`go_binary`](/reference/prelude/go_binary#attributes).

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `go_package`, `go_dependency_set`, `c_provider` | Go packages, external modules, and C libraries |
| `embed` | `go_package` | Sources compiled into the same package |
| `target_under_test` | `go_package` | Library or program whose sources are compiled into the test package, as in Buck2 |
| `cdeps` | `c_provider` | C libraries used through cgo |

## Providers, verbs, and outputs

The target emits `go_package` and `struo_test_info`.

| Verb | Output groups | Requires |
| --- | --- | --- |
| `build` | `binary` | none |
| `test` | `default`, `test_results`, `logs`, `coverage` | `binary` |
| `test-discovery` | `test_inventory` | `binary` |

Testing writes `test_results.json`, `go-test.log`, and `native_results.jsonl` to
`.struo/out/<target>/test/`, and `coverage.out` when coverage is on. A normal run lists benchmarks as
skipped, and you can then run one by name. Tests run only for the operating system and architecture of the
computer.

On Linux and macOS, `TMPDIR` is a short path, so that Unix domain sockets work in a deeply nested workspace.
To use another path, set `TMPDIR` in `test_env` or list it in `env_inherit`.

## Coverage of each test

With `coverage_per_test = True`, Struo runs each top-level test in its own process and records the
code it reaches, so that
[test selection](/guide/graph/test-selection#coverage-assisted-selection) can leave out tests that a
change doesn't affect. Compiling can come from the cache. The measurement runs each time.

This needs Linux, `strace`, and permission to trace the test process. Without them the tests still
run once, and Struo reports partial coverage. Coverage also stays partial for a test that:

- fails, is skipped, or has subtests that are created while it runs;
- starts another process;
- reaches code outside the module, or code whose import path Struo can't resolve;
- is a benchmark.

Struo keeps selecting such a test by its dependencies. It stops tracing when the test process ends
and doesn't wait for processes left in the background.

`struo test --all --coverage-report` sends the results to your infrastructure provider.
