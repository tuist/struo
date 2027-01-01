# `nx_workspace`

An `nx_workspace` turns the tasks of an [Nx](https://nx.dev) workspace into targets that Struo
schedules and caches. Struo creates it when it finds an `nx.json`, so you need no `struo.star`.
Declare one yourself to choose other tasks or change an attribute. The
[Nx guide](/guide/graph/nx) starts from a workspace you already have.

## Example

```starlark
nx_workspace(
    name = "nx",
    srcs = ["nx.json", "package.json"],
    resolver_inputs = ["nx.json", "package.json", "**/project.json", "**/package.json"],
)
```

Install the workspace's dependencies with its package manager first, so that `node_modules/nx`
exists. Struo never installs them or changes lockfiles. Then list the tasks:

```sh
struo query targets --kind nx_task
```

Print the complete starter, with its source files:

```sh
struo query example nx_workspace nx-workspace-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `node` | string | no | `node` | Node.js executable name, absolute path, or workspace-relative path |
| `targets` | list&lt;string&gt; | no | `["build", "test", "lint"]` | Nx task names to emit with their transitive task dependencies; empty list includes every task |
| `test_targets` | list&lt;string&gt; | no | `["test"]` | Nx task names that run test suites, such as `test:lib`; emitted as `nx_test` targets even when `targets` leaves them out. Replaces the default, so include `test` to keep tasks named `test` as suites |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Text inputs available while deriving the graph |
| `graph_file` | string | no |  | Optional workspace-relative Nx project-graph JSON snapshot. Include external package nodes for plugin execution and top-level `namedInputs` beside `graph` for workspace-wide named input definitions. Struo reads it directly instead of invoking Nx |
| `coverage_per_test` | bool | no | `false` | Forward isolated coverage opt-in to generated test targets running one native Jest or Vitest command |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Product source globs forwarded to coverage-enabled test targets |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `nx_task`, `nx_test` | The tasks Struo creates. Struo fills this in |

## Providers and verbs

The target emits `nx_workspace`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

## How tasks become targets

Struo asks Nx for its project graph when it loads the workspace, and creates one target per
project and task. Nx decides which projects and tasks exist, their inputs, and how an executor
behaves. Dependencies follow `dependsOn`, including `^` for upstream projects, `project:target`
references, and the object form.

By default Struo creates every `build`, `test`, and `lint` task and the tasks they depend on,
whatever their name. Set `targets` to an empty list to include every task Nx reports.

Tasks in `test_targets` become [`nx_test`](/reference/prelude/nx_test) targets, and the others
[`nx_task`](/reference/prelude/nx_task) targets. See
[how a task runs](/reference/prelude/nx_task#how-a-task-runs).

Add targets of your own beside this one only for work that Nx does not cover.

## Sources

- [`nx graph`](https://nx.dev/nx-api/nx/documents/graph) defines the project graph consumed by
  the native integration.
- [Nx executors](https://nx.dev/concepts/executors-and-configurations) describe the per-task
  contract Struo translates.
