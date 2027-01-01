# `nx_test`

An `nx_test` runs the test task of one project in an [Nx](https://nx.dev) workspace and caches
the result. [`nx_workspace`](/reference/prelude/nx_workspace) creates one for every task named
in its `test_targets`, which is `test` by default. You rarely declare it yourself.

## Example

```starlark
nx_test(
    name = "hello__test",
    srcs = ["test.js"],
    commands = ["node test.js"],
    executor = "nx:run-commands",
    project = "hello",
    runnable = True,
    task = "test",
)
```

```sh
struo test hello__test
```

Print the complete starter, with its source files:

```sh
struo query example nx_test nx-test
```

## Attributes

All [attributes of `nx_task`](/reference/prelude/nx_task#attributes) apply, and these two:

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `coverage_per_test` | bool | no | `false` | Measure which product files each Jest or Vitest case reaches |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | JavaScript or TypeScript product files to measure |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `nx_task` | Tasks that must run before the tests |

## Providers and verbs

The target emits `nx_task` and `struo_test_info`.

| Verb | Output groups |
| --- | --- |
| `build` | none |
| `test` | `default`, `test_results`, `logs` |
| `test-discovery` | `test_inventory` |
| `affected-inputs` | none |

`test-discovery` lists the tests without running them. `struo query affected-tests` uses
`affected-inputs` to find the files the target reads besides `srcs`.

`build` runs the tests too. Struo uses it when another task depends on this one.
`test-discovery` works only with coverage.

## Results

`struo test` without a target name runs the suites of applications and libraries. Each task is
one suite: its exit status decides whether it passed, and Struo keeps its duration and log.
Struo does not read individual assertions, and cannot list, filter, or split the cases. A failed
command never gives a passing suite.

The commands run as [in `nx_task`](/reference/prelude/nx_task#how-a-task-runs).

## Coverage

With `coverage_per_test = True` and `coverage_sources`, Struo finds the cases and runs each one
on its own, as [`jest_test`](/reference/prelude/jest_test) and
[`vitest_test`](/reference/prelude/vitest_test) do. It keeps the task's working directory and
environment. It needs Python 3 to split the command into arguments without running a shell.

This works only for a task with a single Jest or Vitest command. Plugin executors, shell
pipelines, tasks with several commands, and tasks with outputs are not supported. Leave coverage
off for those, and Struo selects them by their inputs.
