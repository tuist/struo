# `elixir_test`

An `elixir_test` runs ExUnit tests against an application that Struo has already compiled. Declare
one for the tests of an [`elixir_library`](/reference/prelude/elixir_library). For a Mix project,
Struo creates the test targets through [`mix_workspace`](/reference/prelude/mix_workspace).

## Example

```starlark
elixir_library(
    name = "greeting",
    srcs = ["lib/**/*.ex"],
    app_name = "greeting",
    mix_env = "test",
)

elixir_test(
    name = "greeting_test",
    srcs = ["test/**/*_test.exs"],
    deps = ["./greeting"],
    labels = ["unit"],
)
```

Print the complete starter, with its source files:

```sh
struo query example elixir_test elixir-test-minimal
```

The library has to be compiled with `mix_env = "test"`.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `coverage_per_test` | bool | no | `false` | Measure which code each test runs. See [coverage](#coverage-assisted-selection) |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Source files to measure |
| `_mix_test_defaults` | bool | no | `false` | Set by Struo. Leaves test path and file-pattern selection to Mix |
| `staged_workspace` | bool | no | `false` | Run Mix tests in a copy of the project. See [run in a private copy](#private-native-test-layout) |
| `mix_config` | string | no | empty | Path of a `mix.exs`. Set it to run the tests through Mix |
| `lockfile` | string | no | `mix.lock` | Path of the lockfile, used when it exists |
| `config` | list&lt;string&gt; | no | `["config/**/*.exs"]` | Config file globs that the tests depend on |
| `config_files` | list&lt;string&gt; | no | `[]` | Another name for `config`, as in Buck2: config file globs |
| `data` | list&lt;string&gt; | no | `[]` | Data file globs available during tests |
| `os_env` | map&lt;string, string&gt; | no | `{}` | Another name for `env`, as in Buck2: variables exported before running tests |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variable names inherited before explicit `env` values |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables exported before running tests |
| `test_args` | list&lt;string&gt; | no | `[]` | Additional arguments appended to the test runner |
| `setup_tasks` | list&lt;list&lt;string&gt;&gt; | no | `[]` | Mix tasks to run before the tests, in order. See [setup tasks](#setup-tasks) |
| `elixir_opts` | list&lt;string&gt; | no | `[]` | Options for `elixir`, when the tests run without Mix |
| `setup` | string | no | empty | Shell commands to run before the tests |
| `no_start` | bool | no | `false` | Pass `--no-start` to `mix test` |
| `ez_deps` | list&lt;string&gt; | no | `[]` | Unsupported. Setting it fails |
| `tools` | list&lt;string&gt; | no | `[]` | Programs and files that the setup uses |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed through `struo_test_info` |
| `timeout_ms` | int | no | empty | Optional test timeout in milliseconds |
| `cacheable` | bool | no | `true` | Reuse a passing result while nothing changed |

`elixir_opts` fails together with `mix_config`; use `test_args` there. `setup_tasks` needs Mix.

Set `cacheable = False` when the tests use a service outside the project, such as a database. They then
run every time and see your environment variables, home directory, and `PATH`. Struo does this for the
test targets it creates from a Mix project.

### Setup tasks

Each setup task is a list with the task and its arguments, without `mix`:

```starlark
setup_tasks = [
    ["ecto.create", "--quiet", "--no-compile", "--no-deps-check"],
    ["ecto.migrate", "--quiet", "--no-compile", "--no-deps-check"],
],
```

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `elixir_app` | The test-environment Elixir application under test |

## Providers

The target emits `struo_test_info`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `test` | `default`, `test_results`, `logs` |
| `test-discovery` | `test_inventory` |

## With and without Mix

Tests run with `elixir` and ExUnit directly, so a package needs no `mix.exs`. They run with
`mix test --no-compile --no-deps-check` when `mix_config` is set or the application is a
[`mix_project`](/reference/prelude/mix_project). In both cases Struo compiles the application
first and the test run doesn't compile it again. Aliases of the `test` task still apply.

Tests run in the directory of the package, with a separate build directory. Changing a test file
runs the tests again without compiling the application. In a Mix project that Struo found itself,
a changed test file can also compile the application again, because Struo can't tell which files it
reads. Changing a source of the library does both.

Struo saves the output in log files and takes the results from ExUnit itself. Skipped tests count
once, excluded tests don't count, and a test whose setup failed counts as a failure.

### Private native test layout

Some suites read or write files in `_build/test/lib`. With `staged_workspace = True`, Struo copies the
project, its dependencies, and their compiled applications into a new directory before each run, and runs
the tests there. Tests can't leave files behind for the next run or change your own `_build`. The home
directory is new as well.

Only files you list in `srcs`, `data`, `config`, or `tools`, the lockfile, and the sources of
dependencies are copied. Local dependencies keep their place relative to the project.

The copy changes `File.cwd!()` and the location of the test files. It doesn't change `__DIR__` in compiled
code, so a test that compares the two fails. It also isn't a sandbox: code can still use absolute paths
and the network. Inputs that are symbolic links fail. This needs Mix, and `setup_tasks` instead of
`setup`.

For test targets that Struo creates from a Mix project, set `test_staged_workspace` on
[`mix_workspace`](/reference/prelude/mix_workspace).

## Coverage-assisted selection

With `coverage_per_test = True`, Struo runs each test in its own Erlang VM and records the code it
reaches, so that [test selection](/guide/graph/test-selection#coverage-assisted-selection) can leave out
tests that a change doesn't affect. List the code to measure in `coverage_sources`. Each of those files
has to be compiled by a dependency. Tests with the same name in different modules are kept apart.

This needs Python 3 and a standard test configuration: `test_args`, `setup_tasks`, `setup`,
`staged_workspace`, and aliases of the `test` task fail. Coverage is incomplete for a test that fails, is
skipped, opens a port, or starts another VM, and Struo keeps selecting it by its dependencies.
