# `turbo_workspace`

Native [Turborepo](https://turborepo.com) workspace seed.

## Description

`turbo_workspace` reads the workspace's `package.json` files and its
`turbo.json` or `turbo.jsonc` configuration, and emits one task target per
package and task pair. Dependency edges follow `dependsOn`, including the
upstream `^` form, `package#task` references, and package configurations that
extend the root configuration.

Your Turborepo configuration remains the source of truth for packages and
tasks. Struo does not run `turbo`: it schedules, caches, and optionally
executes remotely the package scripts itself. Tasks named
`test` become [`turbo_test`](/docs/reference/prelude/turbo_test) targets;
the rest become [`turbo_task`](/docs/reference/prelude/turbo_task) targets.

The default task filter emits every `build`, `test`, and `lint` task,
together with the tasks they depend on. Names that no package defines are
skipped. Set `targets` to the empty list to include every task. Tasks
without a script are bridged: their dependents depend on the runnable tasks
behind them. Persistent and interactive tasks are not emitted.

Struo expands wildcard environment patterns against your environment, so a
changed environment reloads the graph.

When the configuration uses a setting Struo cannot follow, such as `with`,
structured `inputs`, or the loose `envMode`, loading stops with a
`turbo.unsupported` error that names the setting, and no tasks are emitted.
Remove the setting, or supply a `graph_file` snapshot that you have reviewed.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `node` | string | no | `node` | Node.js executable name, absolute path, or workspace-relative path |
| `targets` | list&lt;string&gt; | no | `["build", "test", "lint"]` | Task names to emit with the tasks they depend on; empty list includes every task |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Text inputs available while deriving the graph |
| `graph_file` | string | no |  | Optional workspace-relative graph snapshot with `packages` (the package items of `turbo query`) and `dry` (the output of `turbo run --dry=json`). Struo reads it instead of the Turborepo configuration. It is never used as a fallback |
| `coverage_per_test` | bool | no | `false` | Forward isolated coverage opt-in to generated test targets running one native Jest or Vitest command |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Product source globs forwarded to coverage-enabled test targets |
| `_default_build` | bool | no | `true` | Resolver-owned eligibility for targetless builds; false if no package has a `build` task |
| `_default_test_roots` | list&lt;string&gt; | no | `[]` | Resolver-owned test target names selected by targetless `struo test` |
| `_affected_srcs` | list&lt;string&gt; | no | `[]` | Resolver-owned: every file, so a file no task reads, such as `README.md`, selects no tests in `affected-tests`, as turbo maps it to the root package |
| `srcs_ignore_exceptions` | list&lt;string&gt; | no | `[]` | Workspace-relative globs from task `inputs` and `globalDependencies` that keep matching graph sources in the fingerprint despite Git ignore rules |

## Providers

The target emits `turbo_workspace`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | none |

Building the seed builds every emitted `build` task. Build a `lint` or other
task by its target name, and run `test` tasks with `struo test`.

## Direct Use

Inspect the automatically derived graph. This needs Node.js, but not the
workspace's installed dependencies:

```sh
struo query workspace
struo query targets --kind turbo_task
```

Before you build or test, install the dependencies with the workspace's
package manager:

```sh
npm install
```

Struo never installs Node.js dependencies or updates lock files.

No `struo.toml` is required. To configure the resolver explicitly, author a
target equivalent to:

```toml
[[target]]
name = "turbo"
kind = "turbo_workspace"
srcs = ["turbo.json", "package.json"]

[target.attrs]
resolver_inputs = ["turbo.json", "package.json", "**/package.json"]
targets = ["build", "test", "lint", "typecheck"]
```

## Example

```sh
struo query example turbo_workspace turbo-workspace-native-project
```

## Sources

- [Turborepo task configuration](https://turborepo.com/docs/reference/configuration)
  defines `dependsOn`, `outputs`, `cache`, `env`, and `passThroughEnv`.
- [`turbo run --dry`](https://turborepo.com/docs/reference/run#--dry----dry-run)
  produces the `dry` part of a `graph_file` snapshot.
