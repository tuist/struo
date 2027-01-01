# `turbo_workspace`

A `turbo_workspace` turns the tasks of a [Turborepo](https://turborepo.com) workspace into
targets that Struo schedules and caches. Struo creates it when it finds a `turbo.json` or
`turbo.jsonc`, so you need no `struo.star`. Declare one yourself to choose other tasks or change
an attribute. The [Turborepo guide](/guide/graph/turborepo) starts from a workspace you already
have.

## Example

```starlark
turbo_workspace(
    name = "turbo",
    srcs = ["turbo.json", "package.json"],
    resolver_inputs = ["turbo.json", "package.json", "**/package.json"],
    targets = ["build", "test", "lint", "typecheck"],
)
```

To list the tasks, you need Node.js but not the installed dependencies:

```sh
struo query targets --kind turbo_task
```

Before you build or test, install the dependencies with the workspace's package manager. Struo
never installs them or changes lockfiles.

Print the complete starter, with its source files:

```sh
struo query example turbo_workspace turbo-workspace-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `node` | string | no | `node` | Node.js executable name, absolute path, or workspace-relative path |
| `targets` | list&lt;string&gt; | no | `["build", "test", "lint"]` | Task names to emit with the tasks they depend on; empty list includes every task |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Text inputs available while deriving the graph |
| `graph_file` | string | no |  | Optional workspace-relative graph snapshot with `packages` (the package items of `turbo query`) and `dry` (the output of `turbo run --dry=json`). Struo reads it instead of the Turborepo configuration. It is never used as a fallback |
| `coverage_per_test` | bool | no | `false` | Forward isolated coverage opt-in to generated test targets running one native Jest or Vitest command |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Product source globs forwarded to coverage-enabled test targets |
| `srcs_ignore_exceptions` | list&lt;string&gt; | no | `[]` | Workspace-relative globs from task `inputs` and `globalDependencies` that keep matching graph sources in the fingerprint despite Git ignore rules |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `turbo_task` | The tasks Struo creates. Struo fills this in |

## Providers and verbs

The target emits `turbo_workspace`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

Building this target builds every `build` task. Build a `lint` or other task by its name, and
run `test` tasks with `struo test`.

## How tasks become targets

Struo reads the `package.json` files and the Turborepo configuration, and creates one target per
package and task. Dependencies follow `dependsOn`, including `^` for upstream packages,
`package#task` references, and package configurations that extend the root one. Struo does not
run `turbo`.

By default Struo creates every `build`, `test`, and `lint` task and the tasks they depend on. It
skips names that no package defines. Set `targets` to an empty list to include every task.

- Tasks named `test` become [`turbo_test`](/reference/prelude/turbo_test) targets, and the
  others [`turbo_task`](/reference/prelude/turbo_task) targets.
- A task without a script gets no target. What depends on it depends on the tasks behind it
  instead.
- Persistent and interactive tasks get no target.

Struo expands wildcards in environment variable lists against your environment, so a change
there reloads the graph.

## Unsupported settings

Loading stops with a `turbo.unsupported` error that names the setting when the configuration
uses something Struo cannot follow, such as `with`, structured `inputs`, or the loose `envMode`.
Remove the setting, or supply a `graph_file` that you have reviewed.

## Sources

- [Turborepo task configuration](https://turborepo.com/docs/reference/configuration) defines
  `dependsOn`, `outputs`, `cache`, `env`, and `passThroughEnv`.
- [`turbo run --dry`](https://turborepo.com/docs/reference/run#--dry----dry-run) produces the
  `dry` part of a `graph_file` snapshot.
