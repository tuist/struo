# Nx Workspaces

When you change an app, you can reuse the build of a shared library it depends on. Struo uses your existing `nx.json` and local Nx installation, so you don't need to describe the tasks again.

::: cards
- checkup_list [Try an Nx task](/reference/prelude/nx_workspace): Build one app and see which tasks Struo skips on the next run.

  Help me try Struo on one Nx project. Read https://struo.run/docs-markdown/guide/graph/nx for the exact steps. Check Node.js, installed packages, and the local Nx version before querying targets from nx.json.

  Review the selected task scripts for side effects. Build one application task and its dependencies, run a safe test task, and repeat the build. Report discovered target names, test results, and which tasks reused cached results. Preserve Nx configuration and the lockfile.

  Keep changes local. Do not run publishing tasks, deploy, push, or change shared infrastructure. Show any diff and verification gaps.
:::

<!-- reference -->

## Prerequisites

You need Node.js and the workspace's installed packages, on Linux, macOS, or
Windows. You don't need Docker. Struo uses the copy of Nx in `node_modules`, so
install your packages with the package manager you use today:

```sh
node --version
npm install
```

Struo never installs packages or changes your lockfile.

## Start from an existing project

### List the targets

Go to the directory that contains `nx.json`. You don't need a `struo.star`:

```sh
struo query targets
```

For a workspace with an app that uses a library, you see:

```text
targets:
  nx (nx_workspace) [build]
    tool node: node
    tool nx: nx
  my_app__build (nx_task) [build]
    tool node: node
    tool nx: nx
  my_app__test (nx_test) [build, test, test-discovery, affected-inputs]
    tool node: node
    tool nx: nx
  core__build (nx_task) [build]
    tool node: node
    tool nx: nx
  core__test (nx_test) [build, test, test-discovery, affected-inputs]
    tool node: node
    tool nx: nx
```

Each Nx task is one [target](/guide/concepts#target), named after the project and
the task. The task `build` of the project `my-app` is `my_app__build`. `nx` stands
for the whole workspace.

### Build a task

```sh
struo build my_app__build
```

```text
  ✓ core__build                                              built      383ms
  ✓ my_app__build                                            built      314ms
```

Struo follows `dependsOn`, so it builds the library first. Run the same command
again and both lines say `cached`.

Name what each task writes in its `outputs`, in `nx.json` or in the project. If you
then delete `dist/`, Struo puts it back without running the task:

```json
{
  "targetDefaults": {
    "build": { "outputs": ["{projectRoot}/dist"] }
  }
}
```

Don't rely on the directories Nx assumes when `outputs` is missing. Struo doesn't
save those, so a cache hit would leave them empty.

To build every project, name the workspace:

```sh
struo build nx
```

`struo build` without a name runs the `test` tasks too.

### Run tests

```sh
struo test
struo test my_app__test
```

The first command runs the `test` task of every project, and the second runs one.
Struo treats each task as one test suite: it passes or fails as a whole, and you
can't pick single test cases. When it fails, Struo prints what the test runner
printed.

### Run only the affected tests

Pass the files you changed:

```sh
struo query affected-tests --changed-path libs/core/src/index.js
struo test --changed-path libs/core/src/index.js
```

The first command lists the tests, and the second runs them. As with
`nx affected`, a change to a project selects its tests and the tests of the
projects that depend on it. A change to a lockfile, a workspace file, or a root
TypeScript configuration selects every test.

### Run other tasks

Run any listed task with `struo build`, including `lint`:

```sh
struo build my_app__lint
```

## Choose which tasks to include

Struo lists the `build`, `test`, and `lint` tasks, and the tasks they depend on. To
choose others, add a `struo.star` next to `nx.json` and name them in `targets`. An
empty list includes every task:

```starlark
nx_workspace(
    name = "nx",
    srcs = ["nx.json", "package.json"],
    resolver_inputs = ["nx.json", "package.json", "**/project.json", "**/package.json"],
    targets = [],
)
```

`struo test` runs only tasks named `test`. If yours have other names, list them in
`test_targets`, and include `test` if some projects still use it:

```starlark
resolver_inputs = ["nx.json", "package.json", "**/project.json", "**/package.json"],
test_targets = ["test", "test:lib"],
```

## Inputs and environment

Struo runs a task again when a file in the workspace or an installed package
changes. It looks at more files than the task's Nx `inputs`, so a change can rerun
more tasks than Nx would. It leaves out the outputs of your tasks and the files
that `.gitignore` or `.nxignore` exclude.

This has two consequences to know about:

- A task that reads an ignored file, such as `.env.local`, doesn't run again when
  that file changes. Add the file to the task's Nx `inputs`.
- Struo reads only the ignore files inside the workspace, not your global Git
  excludes. Add personal files to the workspace's `.gitignore` if you don't want
  them to affect the result.

Tasks don't see your shell's `PATH` or `HOME`. They find the tools in
`node_modules/.bin`, Node.js, your package manager, and the system directories. If
a task needs a tool installed elsewhere, add the variable to its `inputs`:

```json
{
  "targetDefaults": {
    "build": { "inputs": ["default", { "env": "PATH" }] }
  }
}
```

Install SDKs, NuGet packages, and test browsers yourself before you run tasks that
need them.

## How tasks run

Struo runs tasks itself and doesn't use Nx's task runner or its cache. Command and
script tasks run directly. Tasks that use a plugin run through the installed Nx
with their default configuration.

When you change `nx.json`, add a project, or edit `dependsOn`, the next command
uses the new version.

## Load the project graph from a file

If a computer can't run Nx, save the graph with `nx graph --file=graph.json`, commit
it, and set `graph_file = "graph.json"` on the `nx_workspace` target. Save it again
whenever your projects change, because Struo then ignores your live
configuration. The [`nx_workspace` reference](/reference/prelude/nx_workspace)
lists what the file must contain when your tasks use plugins.

## Target kinds

- [`nx_workspace`](/reference/prelude/nx_workspace) is the whole workspace, and the
  only one you declare yourself.
- [`nx_task`](/reference/prelude/nx_task) is one task of a project.
- [`nx_test`](/reference/prelude/nx_test) is the tests of a project.

## Next steps

- [Use Struo in CI](/guide/ci): let CI and your team reuse each other's results.
- [Run Tests](/guide/graph/testing): read past results and run tests at the same
  time.
- [Remote Execution](/guide/infrastructure/remote-execution): send slow tasks to
  other computers.
