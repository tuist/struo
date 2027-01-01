# `turbo_test`

A `turbo_test` runs the `test` script of one package in a [Turborepo](https://turborepo.com)
workspace and caches the result. [`turbo_workspace`](/reference/prelude/turbo_workspace) creates
one for each task named `test`. You rarely declare it yourself.

## Example

```starlark
turbo_test(
    name = "hello__test",
    srcs = ["test.js"],
    command = "node test.js",
    package = "hello",
    source_dirs = [""],
    task = "test",
)
```

```sh
struo test hello__test
```

Print the complete starter, with its source files:

```sh
struo query example turbo_test turbo-test
```

## Attributes

All [attributes of `turbo_task`](/reference/prelude/turbo_task#attributes) apply, and these two:

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `coverage_per_test` | bool | no | `false` | Measure which product files each Jest or Vitest case reaches |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | JavaScript or TypeScript product files to measure |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `turbo_task` | Tasks that must run before the tests |

## Providers and verbs

The target emits `turbo_task` and `struo_test_info`.

| Verb | Output groups |
| --- | --- |
| `build` | none |
| `test` | `default`, `test_results`, `logs` |
| `test-discovery` | `test_inventory` |

`test-discovery` lists the tests without running them.

`build` runs the tests too. Struo uses it when another task depends on this one.
`test-discovery` works only with coverage.

## Results

`struo test` without a target name runs the suite of every package. Each task is one suite: its
exit status decides whether it passed, and Struo keeps its duration and log. Struo does not read
individual assertions, and cannot list, filter, or split the cases. A failed script never gives
a passing suite.

The script runs as [in `turbo_task`](/reference/prelude/turbo_task#how-a-task-runs), also on a
remote worker.

## Coverage

With `coverage_per_test = True` and `coverage_sources`, Struo finds the cases and runs each one
on its own, as [`jest_test`](/reference/prelude/jest_test) and
[`vitest_test`](/reference/prelude/vitest_test) do. It keeps the package's working directory and
environment. It needs Python 3 to split the command into arguments without running a shell.

This works only for a script with a single Jest or Vitest command. Shell pipelines, package
manager wrappers, several commands, and tasks with outputs are not supported, and `pre_command`
and `post_command` do not run. Leave coverage off for those, and Struo selects them by their
inputs.
