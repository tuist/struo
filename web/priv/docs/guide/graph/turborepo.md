# Turborepo Workspaces

If you delete a package's `dist/` folder, you may be able to restore it without rebuilding. Struo reads the outputs you list in Turborepo 2's `turbo.json` and can restore them from a previous build with matching inputs.

::: cards
- checkup_list [Try a Turborepo task](/reference/prelude/turbo_workspace): Check which files Struo can reuse and flag unsupported settings.

  Help me try Struo on this Turborepo workspace. Read https://struo.run/docs-markdown/guide/graph/turborepo for the exact steps and supported settings. Check Node.js and installed packages, then inspect turbo.json or turbo.jsonc and the selected package scripts.

  List targets, build one safe application task and its dependencies, and run a test task. Repeat the build and report cache results and declared output paths. Explain that each test task is one suite rather than claiming individual test-case selection. Report unsupported configuration without removing it.

  Keep changes local and preserve the lockfile and Turborepo workflow. Do not run publishing tasks, deploy, push, or change shared infrastructure. Show any diff and verification gaps.
:::

<!-- reference -->

## Prerequisites

You need Node.js and the workspace's installed packages, on Linux, macOS, or
Windows. You don't need Docker, and Struo doesn't run `turbo`. It reads Turborepo 2
configuration. Install your packages with the package manager you use today:

```sh
node --version
npm install
```

Struo never installs packages or changes your lockfile.

## Start from an existing project

### List the targets

Go to the directory that contains `turbo.json` or `turbo.jsonc`. You don't need a
`struo.star`:

```sh
struo query targets
```

For a workspace with an app that uses a UI package, you see:

```text
targets:
  turbo (turbo_workspace) [build]
    tool node: node
  _acme_ui__build (turbo_task) [build]
    tool node: node
  _acme_ui__test (turbo_test) [build, test, test-discovery]
    tool node: node
  web__build (turbo_task) [build]
    tool node: node
  web__test (turbo_test) [build, test, test-discovery]
    tool node: node
```

Each task of a package is one [target](/guide/concepts#target), named after the
package and the task. Characters other than letters, digits, and underscores become
underscores, so `@acme/ui#build` is `_acme_ui__build`. A root task such as
`//#format` is `root__format`. `turbo` stands for the whole workspace.

### Build a task

```sh
struo build web__build
```

```text
  ✓ _acme_ui__build                                          built      510ms
  ✓ web__build                                               built      376ms
```

Struo follows `dependsOn`, so it builds the UI package first. Run the same command
again and both lines say `cached`. If you delete a directory that the task names in
`outputs`, such as `dist/**`, Struo puts it back without running the task. As in
Turborepo, files that `outputs` doesn't name aren't saved.

To build every package, like `turbo run build`, leave out the name:

```sh
struo build
```

### Run tests

```sh
struo test
struo test web__test
```

The first command runs the `test` task of every package, and the second runs one.
Struo treats each task as one test suite: it passes or fails as a whole, and you
can't pick single test cases. When it fails, Struo prints what the test runner
printed.

### Run only the affected tests

Pass the files you changed:

```sh
struo query affected-tests --changed-path packages/ui/src/index.js
struo test --changed-path packages/ui/src/index.js
```

The first command lists the tests, and the second runs them. A change to a package
selects its tests and the tests of the packages that depend on it.

### Run other tasks

Run any listed task with `struo build`, including `lint`:

```sh
struo build web__lint
```

Struo doesn't list tasks that keep running, such as `dev`. Start those with
`turbo` or your package manager.

## Choose which tasks to include

Struo lists the `build`, `test`, and `lint` tasks, and the tasks they depend on. To
choose others, add a `struo.star` next to `turbo.json` and name them in `targets`.
An empty list includes every task:

```starlark
turbo_workspace(
    name = "turbo",
    srcs = ["turbo.json", "package.json"],
    resolver_inputs = ["turbo.json", "package.json", "**/package.json"],
    targets = ["build", "test", "lint", "typecheck"],
)
```

A script in the root `package.json` becomes a target only when `turbo.json` has a
`//#task` entry for it, as in Turborepo.

## Inputs and environment

Struo gives each task the files it needs and runs it again when one of them
changes:

- the files of its package and of the workspace packages it depends on;
- the installed packages, lockfile, and root configuration files, and the files in
  `globalDependencies`;
- the outputs of the tasks it depends on.

A root task gets the whole workspace. The task's `inputs` in `turbo.json` can add
files to this list but not remove any, so a change can rerun more tasks than Turbo
would.

Struo leaves out untracked files that Git ignores. If a task reads one, such as
`.env.local`, name it in the task's `inputs`. Otherwise the task doesn't run again
when the file changes, and doesn't get the file at all on another computer. Struo
ignores `inputs` that point outside the workspace.

Tasks receive the environment variables that `turbo.json` names in `env`,
`passThroughEnv`, and their global forms, and the ones Turborepo adds for your
framework. They don't see your shell's `PATH` or `HOME`. They find the tools in
`node_modules/.bin`, Node.js, your package manager, and the system directories. If
a task needs a tool installed elsewhere, list `PATH` in `passThroughEnv`.

## How tasks run

Struo runs each script from its package's directory, including its `pre` and `post`
scripts when your package manager would run them. It saves the files that match
`outputs`. A task with `"cache": false` runs every time.

When you change `turbo.json`, add a package, or edit a script, the next command
uses the new version.

## Run tasks remotely

Once you have an
[infrastructure provider that runs actions](/guide/infrastructure/remote-execution),
send a task to it by name:

```sh
struo build --remote --compute workers web__build
```

`workers` is the name you gave the provider. The remote computer needs Node.js, and
your package manager if a script calls it, at the same paths as on your computer.

## Share results between checkouts that use pnpm

On Linux and macOS, pnpm writes the path of the checkout into the commands it
installs, so two checkouts don't share results. Install with this setting in each
clean checkout to avoid it:

```sh
npm_config_prefer_symlinked_executables=true pnpm install
```

Results also differ when a task writes absolute paths into its own output.

## When Struo doesn't support your configuration

Struo stops and names the setting instead of guessing. The settings it doesn't
support include:

- a package configuration that extends anything other than `["//"]`, and a root
  configuration that extends another one;
- `with` on a task, custom task commands, and loose environment mode;
- future flags other than `globalConfiguration` and `affectedUsingTaskInputs`.

Change the setting, or give Struo a saved copy of the graph. Set `graph_file` on the
`turbo_workspace` target to a JSON file with two keys: `packages`, the package items
from `turbo query`, and `dry`, the output of `turbo run <tasks> --dry=json`. Save it
again whenever your packages or tasks change, because Struo then ignores your live
configuration.

## Target kinds

- [`turbo_workspace`](/reference/prelude/turbo_workspace) is the whole workspace,
  and the only one you declare yourself.
- [`turbo_task`](/reference/prelude/turbo_task) is one task of a package.
- [`turbo_test`](/reference/prelude/turbo_test) is the tests of a package.

## Next steps

- [Use Struo in CI](/guide/ci): let CI and your team reuse each other's results.
- [Run Tests](/guide/graph/testing): read past results and run tests at the same
  time.
- [Remote Execution](/guide/infrastructure/remote-execution): set up the provider
  behind `--remote`.
