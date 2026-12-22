# `nx_test`

A cacheable test suite from an [Nx](https://nx.dev) workspace.

## Description

The native Nx resolver emits `nx_test` for the tasks named in the workspace's
[`test_targets`](/docs/reference/prelude/nx_workspace#attributes), which is
`["test"]` by default. Other tasks remain [`nx_task`](/docs/reference/prelude/nx_task) targets and do not advertise
the test verb. The workspace seed reports both application and library
suites as first-party test roots, so `struo test` runs all of them.

Commands and plugin executors use the same action contract as `nx_task`.
Struo owns scheduling, input hashing, caching, output snapshots, and restoration.
Plugin actions invoke the installed Nx `runExecutor` API, not Nx's task runner.

Each task is one suite unit in `struo.test_results.v1`. Its exit status determines
success or failure, and its duration and log are retained. Individual assertions
are not imported. Case listing, case filtering, and within-suite sharding are
unsupported. Failed commands cannot produce a passing suite.

## Attributes

All attributes are shared with [`nx_task`](/docs/reference/prelude/nx_task),
including `project`, `task`, `commands`, `command_cwd`, `command_env`, `outputs`,
`executor_graph`, and `workspace_outputs`.

The `affected-inputs` verb uses declared graph inputs for ordinary
suites without loading execution metadata. Suites with per-test coverage
also report inputs from their coverage provider.

Set `coverage_per_test = true` with product `coverage_sources` to enable
coverage-assisted selection for a single resolved Jest or Vitest command.
This mode discovers and isolates native cases through the same collector as
the dedicated runner target kinds. It preserves the command working directory
and declared environment. Python 3 is required to resolve native argv without
executing shell expansion.

Plugin executors, shell pipelines, multi-command tasks and task outputs are
not supported in coverage mode. They must retain graph selection rather than
treating a task's exit status as complete case evidence. Ordinary suite
execution remains unchanged when coverage is disabled.

## Providers

The target emits `nx_task` and `struo_test_info`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | none, executes when used as a prerequisite |
| `test` | `default`, `test_results`, `logs` |
| `test-discovery` | `test_inventory`, in coverage mode |

## Example

```sh
struo query example nx_test nx-test
struo test hello__test
```
