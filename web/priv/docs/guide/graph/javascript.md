# JavaScript and TypeScript

Struo runs the test runner and the build command you already have, and skips them when the files they read haven't changed. In most JavaScript and TypeScript projects, you tell it which files those are. Your package manager stays the same.

If your repository uses [Nx](/guide/graph/nx) or
[Turborepo](/guide/graph/turborepo), Struo reads it as it is, so start with that
page. For a pnpm workspace, go to [Read a pnpm workspace](#read-a-pnpm-workspace).

In any other project, you describe your tests to Struo and run them with
`struo test`, and you wrap your build in a script that you run directly. You
don't need `struo build`.

## Run your tests

Install your packages as usual, then add a `struo.star` next to `package.json`. Choose
the tab for your test runner:

::: code-group
```starlark [Vitest]
vitest_test(
    name = "tests",
    srcs = ["src/**/*.js", "test/**/*.test.js"],
)
```

```starlark [Jest]
jest_test(
    name = "tests",
    srcs = ["src/**/*.js", "test/**/*.test.js"],
)
```
:::

`srcs` lists your tests and the code they load. Struo already includes
`node_modules`, `package.json`, and your lockfile. Run the tests twice:

```sh
struo test tests
struo test tests
```

The first run says `cache miss` and starts Vitest or Jest. The second says
`cache hit` and starts neither. Change a file in `src/` and the tests run again.

Put anything else the tests read, such as setup files, snapshots, or a
`tsconfig.json`, in `data`:

```starlark
data = ["test/setup.js", "tsconfig.json"],
```

When a test fails, Struo prints its name and message.
[Run Tests](/guide/graph/testing) shows how to run a single test.

### Use the Node.js test runner

To skip `node --test` when nothing has changed, run it from a script. Save this
as `scripts/test.sh` and make it executable:

```sh
#!/usr/bin/env -S struo exec -- bash
# struo input "../src/"
# struo input "../test/"
# struo input "../package.json"
# struo input "../package-lock.json"
# struo fingerprint "node --version"
# struo cwd ".."

npm test
```

The second `./scripts/test.sh` prints the saved output without starting Node.js.
Failed tests aren't saved, so they run again.

To have `struo test` report each test file separately instead, declare one target per
test file. This needs Node.js 24 or later. `entry` is the file to run. Put it in `srcs`
too, so that Struo knows this test reads it:

```starlark
node_test(
    name = "greeting",
    srcs = ["src/**/*.mjs", "test/greeting.test.mjs"],
    entry = "test/greeting.test.mjs",
)
```

These targets run every time, even when nothing has changed. To run only the ones a change
affects, name the changed file, as in `struo test --changed-path test/greeting.test.mjs`.
[Run Affected Tests](/guide/graph/test-selection) does this for a whole branch.

## Cache your build

Wrap the build command in a script that names its inputs and outputs. Save this
as `scripts/build.sh`:

```sh
#!/usr/bin/env -S struo exec -- bash
# struo input "../src/"
# struo input "../package.json"
# struo input "../package-lock.json"
# struo input "../vite.config.js"
# struo output "../dist/"
# struo fingerprint "node --version"
# struo cwd ".."

npm run build
```

```sh
chmod +x scripts/build.sh
./scripts/build.sh
```

Change the `input` lines to match your project: your lockfile, your build
script if you wrote one, and every configuration file the build reads. If you
leave a file out, changing it restores the old `dist/`.
[Check the script](/guide/scripted#find-an-input-you-forgot) to find what
you missed. The lockfile stands for the installed packages, so install them
before you run the script.

The same pattern works for type checking and code generation. To get ESLint's
findings as data, [run it as a lint target](/guide/graph/linting#use-another-linter).

## Read a pnpm workspace

Struo reads a repository with a `pnpm-workspace.yaml` and finds the `build` and
`test` scripts of every package:

```sh
struo query targets
struo test
```

Struo can't tell which files a build script writes, so `struo build` stops and asks you
to list them. It doesn't know either when a package's tests need another package's build,
so those tests can fail until you say so. Declare both in `struo.star`:

```starlark
pnpm_workspace(
    name = "pnpm",
    build_outputs = {
        "consumer": ["packages/consumer/dist"],
        "provider": ["packages/provider/dist"],
    },
    test_builds = {"consumer": ["provider__build"]},
)
```

`build_outputs` maps each package's name to what its build writes.
`test_builds` names the builds that a package's tests need.

Here Struo installs the packages itself from your lockfile. It can't yet install
packages that ship separate builds for different C libraries on Linux, which
includes esbuild and Rollup. If Struo reports `libc-constrained packages`, use
the test targets and the script from the sections above, with packages installed
by pnpm.

## Read next

- [Run Tests](/guide/graph/testing): read results, run one test, and repeat a
  failure.
- [Connect scripts](/guide/scripted#connect-scripts): run a code generation script before
  the build script that needs it.
- [CI](/guide/ci): share these results with your team.
