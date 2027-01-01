# `nx_task`

An `nx_task` is one task of one project in an [Nx](https://nx.dev) workspace, such as the
`build` of `my-app`. [`nx_workspace`](/reference/prelude/nx_workspace) creates one for each
task, so you rarely declare it yourself. Do it only for a task that Nx's project graph does not
cover.

## Example

```starlark
nx_task(
    name = "hello_world__build",
    srcs = ["apps/hello-world/**/*.js"],
    commands = ["mkdir -p dist/apps/hello-world && cp apps/hello-world/src/*.js dist/apps/hello-world/"],
    outputs = ["dist/apps/hello-world"],
    project = "hello-world",
    project_root = "apps/hello-world",
    runnable = True,
    task = "build",
)
```

A task declared by hand needs `commands` and `runnable = True`. Without them the build stops,
because Struo has nothing to run.

Print the complete starter, with its source files:

```sh
struo query example nx_task nx-task
```

The starter has no `commands`. Add them before you build it.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `project` | string | yes |  | Nx project name as it appears in the project graph |
| `task` | string | yes |  | Nx target name for the project, such as `build`, `test`, or `lint` |
| `project_root` | string | no |  | Workspace-relative directory that holds the project's sources |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Excludes installed packages from declared sources and graph fingerprints. Execution still tracks installed dependencies separately. |
| `outputs` | list&lt;string&gt; | no | `[]` | Workspace-relative Nx output paths or patterns with `{projectRoot}`, `{workspaceRoot}`, and `{projectName}` expanded. Only existing matches are cached; absent outputs are valid |
| `executor` | string | no |  | Nx executor name, part of the cache key |
| `executor_graph` | string | no |  | Resolver-owned canonical graph used by plugin executor actions |
| `workspace_outputs` | list&lt;string&gt; | no | `[]` | Resolver-owned output patterns excluded from workspace source hashing |
| `project_type` | string | no |  | Nx project type reported by the graph: `app`, `lib`, or `e2e` |
| `runnable` | bool | no | `false` | Whether there is something to run. Set it with `commands` |
| `commands` | list&lt;string&gt; | no | `[]` | Shell commands to run. `nx_workspace` takes them from the executor's options |
| `command_cwd` | string | no |  | Resolver-owned working directory of the command |
| `command_env` | map&lt;string, string&gt; | no | `{}` | Resolver-owned environment variables from the executor's `env` option |
| `node` | string | no | `node` | Node.js executable used to identify the toolchain in the cache key |
| `dependencies` | list&lt;string&gt; | no | `["node_modules/**/*"]` | Installed package files required at execution time |
| `config` | list&lt;string&gt; | no | `["nx.json", "package.json", "pnpm-lock.yaml", "yarn.lock", "package-lock.json"]` | Workspace-level configuration inputs |
| `env` | map&lt;string, string&gt; | no | `{}` | User-supplied environment variables applied after `command_env` |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variables inherited by name |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `nx_task` | Tasks whose outputs this task needs |

## Providers and verbs

The target emits `nx_task`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

## How a task runs

Struo schedules, hashes, and caches the task, and restores its outputs. Nx's own task runner is
never started. What runs depends on the task's executor:

- **`nx:run-commands`** and its aliases (`@nx/run-commands:run-commands`,
  `@nrwl/run-commands:run-commands`, `@nx/workspace:run-commands`, and
  `@nrwl/workspace:run-commands`): Struo runs `options.command` or `options.commands` in a POSIX
  shell on Linux and macOS, or `cmd.exe` on Windows. It adds `options.args` unless the task or a
  command sets `forwardAllArgs` to false.
- **`nx:run-script`**: Struo runs the package manager command that Nx puts in
  `metadata.runCommand`, in the project's directory.
- **Any other executor** runs through the `runExecutor` function of the installed Nx, with the
  project graph and the default configuration.

## Environment

Commands can call installed tools such as `tsc` and `vitest` by name. `PATH` holds, in this
order:

1. the `node_modules/.bin` directories from the command's working directory up to the workspace
   root;
2. the directories of Node.js and of the workspace's package manager;
3. the system directories.

Your shell's `PATH` is not in it, so changing it does not invalidate cached tasks. A task whose
Nx `inputs` include `{"env": "PATH"}` gets your shell's value instead, as part of its cache key.
`HOME` is passed only when the inputs name it the same way.

## Inputs and outputs

The workspace's sources and installed dependencies are inputs, without declared outputs, runtime
caches, and `node_modules/.vite`. The outputs of upstream tasks are inputs too, also indirect
ones, so a change in generated files reruns the tasks that use them.

In Nx, an output is a pattern for the cache and does not have to exist. Struo saves the files
that match and restores them to their original paths. A missing coverage directory is fine when
no coverage was requested. Patterns use the installed Nx's own matcher, including alternatives
such as `{projectRoot}/dist/**/*.{js,d.ts}`.

Output tokens take their values from the default configuration, including nested ones such as
`{options.outputPath.base}`. With Nx 24, Struo also resolves fallbacks such as
`{options.outputPath ?? dist/{projectRoot}}`. In a saved graph file, replace them with the
resolved paths.

Tasks named in the workspace's `test_targets` become [`nx_test`](/reference/prelude/nx_test)
targets, with the same attributes.

## Sources

- [Nx executors](https://nx.dev/concepts/executors-and-configurations) describe the per-task
  contract Struo translates.
- [Nx run-commands](https://nx.dev/nx-api/nx/executors/run-commands) defines the shell command
  executor that Struo runs natively.
- [Nx run-script](https://nx.dev/nx-api/nx/executors/run-script) defines the package.json script
  executor that Struo runs natively.
