# JavaScript and TypeScript

Skip a repeat test run when the files your suite reads haven't changed. For example, tell Struo which source files and tests Vitest uses so you can reuse a previous result. You can also [cache a build script](/guide/scripted/) without changing package managers.

::: cards
- checkup_list [Cache a JavaScript test target](/reference/prelude/vitest_test): Run one suite twice and check whether your runner supports reuse.

  Help me run this project's JavaScript or TypeScript tests with Struo. Read https://struo.run/docs-markdown/guide/graph/javascript for the exact steps. Check for Nx, Turborepo, or a pnpm workspace before adding manual targets.

  Use the existing test runner and installed packages. If needed, declare one test target with its sources and tests. Run it twice, show test totals and whether the second run used cached results, and explain any runner-specific limit. Preserve package scripts and the lockfile.

  Keep changes local. Inspect scripts before running them. Do not publish packages, deploy, push, or change shared infrastructure. Show the diff and anything unverified.
:::

<!-- reference -->

If your repository uses [Nx](/guide/graph/nx) or
[Turborepo](/guide/graph/turborepo), Struo reads it as it is, so start with that
page. For a pnpm workspace, go to [Read a pnpm workspace](#read-a-pnpm-workspace).

In any other project, you describe your tests to Struo and run them with
`struo test`, and you wrap your build in a script that you run directly. You
don't need `struo build`.

## Run your tests

Install your packages as usual, then add a `struo.star` next to `package.json`:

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

To have `struo test` list and report each test instead, declare one target per
test file. This needs Node.js 24 or later:

```starlark
node_test(
    name = "greeting",
    srcs = ["src/**/*.mjs"],
    entry = "test/greeting.test.mjs",
)
```

These targets run every time, even when nothing has changed.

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
[Check the script](/reference/checks#find-an-input-you-forgot) to find what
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

Struo can't tell which files a build script writes, so `struo build` asks you to
list them. Declare the workspace in `struo.star`:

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

## Next steps

- [Run Tests](/guide/graph/testing): read results, run one test, and repeat a
  failure.
- [Connecting Scripts](/guide/scripted/connecting): connect a build script to
  a code generation script.
- [Use Struo in CI](/guide/ci): share these results with your team.
- [React Native](/guide/graph/react-native): build a mobile app.
