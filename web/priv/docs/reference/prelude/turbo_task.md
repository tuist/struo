# `turbo_task`

A `turbo_task` is one task of one package in a [Turborepo](https://turborepo.com) workspace,
such as the `build` of `web`. [`turbo_workspace`](/reference/prelude/turbo_workspace) creates
one for each task, so you rarely declare it yourself. Do it only for a script that `turbo.json`
does not cover.

## Example

```starlark
turbo_task(
    name = "greeting__build",
    srcs = ["packages/greeting/**/*.js"],
    command = "node build.js",
    outputs = ["packages/greeting/dist/**"],
    package = "@example/greeting",
    package_dir = "packages/greeting",
    source_dirs = ["packages/greeting"],
    task = "build",
)
```

```sh
struo build greeting__build
```

Print the complete starter, with its source files:

```sh
struo query example turbo_task turbo-task
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package` | string | yes |  | Workspace package name, or `//` for a root task |
| `task` | string | yes |  | Turborepo task name, such as `build`, `test`, or `lint` |
| `command` | string | yes |  | The package script the task runs, executed through the platform shell from `package_dir` |
| `pre_command` | string | no | empty | Resolver-owned `pre<task>` script, run first in its own shell |
| `post_command` | string | no | empty | Resolver-owned `post<task>` script, run after `command` succeeds |
| `package_dir` | string | no |  | Workspace-relative package directory; empty for the workspace root |
| `outputs` | list&lt;string&gt; | no | `[]` | Workspace-relative output globs, with `!` negations. Existing matches are cached and restored; absent outputs are valid |
| `cache` | bool | no | `true` | False when turbo.json disables caching; the action always runs and its outputs are not restored |
| `source_dirs` | list&lt;string&gt; | no | `[]` | Workspace-relative directories whose files are inputs: the package and its internal workspace dependencies. An empty string selects the whole workspace |
| `workspace_package_dirs` | list&lt;string&gt; | no | `[]` | Resolver-owned package directories whose manifests are inputs to root tasks even if declared as outputs |
| `other_packages` | list&lt;string&gt; | no | `[]` | Workspace packages outside `source_dirs`; their `node_modules` links are left out of the inputs |
| `workspace_outputs` | list&lt;string&gt; | no | `[]` | Resolver-owned output globs of every task, excluded from source inputs; a pattern rooted at its package that a negated output carves into, such as `*/**` beside `!src/**`, is left out |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Resolver-owned globs removed from `srcs`: the package's `node_modules` and `.turbo` and task outputs inside it. Test discovery, `graph-fingerprint`, and `affected-tests` skip them |
| `srcs_respect_gitignore` | bool | no | `false` | For generated targets, filter untracked sources through workspace `.gitignore` files in `graph-fingerprint` without changing source ownership |
| `task_inputs` | list&lt;string&gt; | no | `[]` | Resolver-owned workspace-relative globs from turbo.json `inputs`, without negations, `$TURBO_DEFAULT$`, and globs outside the workspace; a literal directory also contributes every file in it, and matches are inputs even when git ignores them |
| `global_inputs` | list&lt;string&gt; | no | `[]` | Workspace-relative files from `globalDependencies` |
| `node` | string | no | `node` | Node.js executable that runs the task wrapper |
| `dependencies` | list&lt;string&gt; | no | `["node_modules/**/*"]` | Installed package files required at execution time; each source directory's `node_modules` is added |
| `config` | list&lt;string&gt; | no | root `package.json`, lockfiles, `turbo.json`, `turbo.jsonc`, `pnpm-workspace.yaml`, `.yarnrc.yml`, `.npmrc`, and `tsconfig*.json` | Workspace-level configuration inputs |
| `env` | map&lt;string, string&gt; | no | `{}` | User-supplied environment variables applied last |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variables inherited by name, from `env`, `passThroughEnv`, and their global forms |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `turbo_task` | Tasks whose outputs this task needs |

## Providers and verbs

The target emits `turbo_task`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

## How a task runs

Struo runs the package script itself, from the package directory, in a POSIX shell on Linux and
macOS or `cmd.exe` on Windows. It never starts `turbo`. When the package manager runs `pre` and
`post` scripts, Struo runs them before and after the command, each in its own shell, and stops
at the first failure.

`PATH` holds, in this order:

1. the `node_modules/.bin` directories from the package directory up to the workspace root;
2. the directories of Node.js and of the package manager, which Struo finds from
   `packageManager` in the root `package.json` or from the lockfile;
3. the system directories.

Your shell's `PATH` is not in it, so changing it does not invalidate cached tasks. To pass it
through, list `PATH` in `passThroughEnv` in `turbo.json`. It then becomes part of the cache key.
`HOME` too is passed only when `turbo.json` lists it.

Any execution provider can run the task with `struo build --remote`.

## Inputs and outputs

A task's inputs are:

- the files in every directory of `source_dirs`. An empty entry selects the whole workspace;
- the `package.json` of each source directory, or of every package for a root task, even when an
  output pattern matches it;
- committed files that an ignore rule matches, and files that match `task_inputs`;
- the files in `config` and `global_inputs`;
- the installed packages in `dependencies` and in each source directory's `node_modules`;
- the outputs of upstream tasks, also indirect ones.

Struo leaves out every task's declared outputs, `.turbo`, untracked files that Git ignores, tool
caches in `node_modules` (`.cache`, `.nitro`, `.vite`, `.vite-temp`, and `.vitest-cache`), and
pnpm's own bookkeeping.

In Turborepo, an output is a pattern for the cache and does not have to exist. Struo saves the
files that match, respects `!` patterns, and restores them to their original paths. With
`cache = false` the task runs in every build, and its outputs are neither saved nor restored.

## Sources

- [Turborepo task configuration](https://turborepo.com/docs/reference/configuration) describes
  the per-task contract Struo translates.
