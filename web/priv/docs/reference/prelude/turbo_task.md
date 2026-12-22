# `turbo_task`

One package task in a native [Turborepo](https://turborepo.com) workspace.

## Description

`turbo_task` represents a single package and task pair from turbo's task
graph. Struo hashes its declared inputs, schedules it against the resolved
graph, and runs the package script directly from the package directory
through a POSIX shell on Linux and macOS, or `cmd.exe` on Windows. The
task's `PATH` holds the `node_modules/.bin` directories from the package
directory through the workspace root, the directories of Node.js and of
the workspace's package manager (from the root `packageManager` field or the
lockfile), and the system directories. It does not include your
shell's `PATH`, so changing it does not invalidate cached tasks. List `PATH`
in turbo.json `passThroughEnv` to pass it through; it then becomes part of the
cache key. `HOME` is likewise only passed when turbo.json lists it.
When the workspace's package manager runs `pre` and `post` scripts, the
resolver sets `pre_command` and `post_command`, and the task runs them around
`command`, each in its own shell, stopping at the first failure.

Most attributes are filled in by the
[`turbo_workspace`](/docs/reference/prelude/turbo_workspace) resolver.
Declaring a `turbo_task` by hand is only necessary when the workspace is
not covered by the `turbo` native project.

Inputs are the files of every directory in `source_dirs`, excluding every
task's declared outputs, `node_modules`, `.turbo`, and untracked files git
ignores; each source directory's `package.json` (all discovered packages for
a root task), even if declared as an output; committed files an ignore rule matches and the matches of
`task_inputs`; the workspace configuration files in `config` and
`global_inputs`; the installed
packages in `dependencies` and in each source directory's `node_modules`,
without tool caches (`.cache`, `.nitro`, `.vite`, `.vite-temp`,
`.vitest-cache`) and pnpm's install bookkeeping;
and the output snapshots of upstream tasks, transitively. An empty
`source_dirs` entry selects the whole workspace.

Turborepo outputs are cache patterns, not required products. After a
successful run, Struo stores the existing matches in a task-owned snapshot,
honoring `!` negations, and restores them to their original workspace
paths. Absent outputs are valid. With `cache` set to false, the task runs
on every build and its outputs are neither snapshotted nor restored.

The action needs no command filesystem setup or stream redirection, and
unpacks missing upstream outputs from their snapshots before running, so
any execution provider can run it with `struo build --remote`.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package` | string | yes |  | Workspace package name, or `//` for a root task |
| `task` | string | yes |  | Turborepo task name, such as `build`, `test`, or `lint` |
| `_default_build` | bool | no | `true` | Resolver-owned opt-out from targetless `struo build` for tasks other than `build` |
| `command` | string | yes |  | The package script the task runs, executed through the platform shell from `package_dir` |
| `pre_command` | string | no | `""` | Resolver-owned `pre<task>` script, run first in its own shell |
| `post_command` | string | no | `""` | Resolver-owned `post<task>` script, run after `command` succeeds |
| `package_dir` | string | no |  | Workspace-relative package directory; empty for the workspace root |
| `outputs` | list&lt;string&gt; | no | `[]` | Workspace-relative output globs, with `!` negations. Existing matches are cached and restored; absent outputs are valid |
| `cache` | bool | no | `true` | False when turbo.json disables caching; the action always runs and its outputs are not restored |
| `source_dirs` | list&lt;string&gt; | no | `[]` | Workspace-relative directories whose files are inputs: the package and its internal workspace dependencies. An empty string selects the whole workspace |
| `workspace_package_dirs` | list&lt;string&gt; | no | `[]` | Resolver-owned package directories whose manifests are inputs to root tasks even if declared as outputs |
| `other_packages` | list&lt;string&gt; | no | `[]` | Workspace packages outside `source_dirs`; their `node_modules` links are left out of the inputs |
| `workspace_outputs` | list&lt;string&gt; | no | `[]` | Resolver-owned output globs of every task, excluded from source inputs; a pattern rooted at its package that a negated output carves into, such as `*/**` beside `!src/**`, is left out |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Resolver-owned globs removed from `srcs`: the package's `node_modules` and `.turbo` and task outputs inside it. Test discovery, `graph-fingerprint`, and `affected-tests` skip them |
| `srcs_respect_gitignore` | bool | no | `false` | For generated targets, filter untracked sources through workspace `.gitignore` files in `graph-fingerprint` without changing source ownership |
| `_affected_srcs` | list&lt;string&gt; | no | `[]` | Resolver-owned globs that select this task's tests in `affected-tests`: its package, the workspace packages it depends on, configuration files, and `globalDependencies` |
| `_affected_extra_srcs` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Resolver-owned `include` and `exclude` globs for explicit task inputs that select downstream tests, even when deleted |
| `task_inputs` | list&lt;string&gt; | no | `[]` | Resolver-owned workspace-relative globs from turbo.json `inputs`, without negations, `$TURBO_DEFAULT$`, and globs outside the workspace; a literal directory also contributes every file in it, and matches are inputs even when git ignores them |
| `global_inputs` | list&lt;string&gt; | no | `[]` | Workspace-relative files from `globalDependencies` |
| `node` | string | no | `node` | Node.js executable that runs the task wrapper |
| `dependencies` | list&lt;string&gt; | no | `["node_modules/**/*"]` | Installed package files required at execution time; each source directory's `node_modules` is added |
| `config` | list&lt;string&gt; | no | root `package.json`, lockfiles, `turbo.json`, `turbo.jsonc`, `pnpm-workspace.yaml`, `.yarnrc.yml`, `.npmrc`, and `tsconfig*.json` | Workspace-level configuration inputs |
| `env` | map&lt;string, string&gt; | no | `{}` | User-supplied environment variables applied last |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variables inherited by name, from `env`, `passThroughEnv`, and their global forms |

## Providers

The target emits `turbo_task`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | none |

## Example

```sh
struo query example turbo_task turbo-task
struo build greeting__build
```

## Sources

- [Turborepo task configuration](https://turborepo.com/docs/reference/configuration)
  describes the per-task contract Struo translates.
