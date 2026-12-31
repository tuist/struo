# Elixir and Mix

After you edit your Elixir app, you can reuse the dependencies you've compiled. Fetch the versions in `mix.lock` with Mix, then build and test with Struo using your existing `mix.exs`.

::: cards
- checkup_list [Try a Mix project](/reference/prelude/mix_workspace): Run a local test and see which parts of the app Struo can reuse.

  Help me try Struo on this Mix project. Read https://struo.run/docs-markdown/guide/graph/elixir for the exact steps. Check Elixir, Erlang, and Linux confinement prerequisites, and inspect mix.exs and mix.lock before running project code.

  Use the existing locked dependencies; ask before fetching anything missing. Build, list the discovered targets, and run a safe local test target. Repeat the build and report which dependency and application steps reused results. Show test totals and explain any host limitation.

  Keep changes local and leave mix.lock unchanged. Do not run releases, publish, deploy, push, or change shared infrastructure. Ask before setup scripts or installations and show any diff.
:::

<!-- reference -->

## Prerequisites

[Install Struo](/guide/getting-started#installation).
You also need Elixir, and Erlang 27 or newer:

```sh
elixir --version
```

On Linux, Struo reads `mix.exs` with the kernel's Landlock protection turned on, so
that your project files can't be changed while they are read. If a command stops
with `requires Landlock ABI 1`, use a kernel that has Landlock enabled, version 5.13
or newer. Some containers and sandboxes don't have it.

## Start from an existing Mix project

Fetch your dependencies as usual, then run Struo next to `mix.exs`:

```sh
mix local.hex --force
mix local.rebar --force
mix deps.get --check-locked
struo build
struo query targets
```

Struo doesn't fetch dependencies or change `mix.lock`. If `--check-locked` reports
a problem, run `mix deps.get` once and commit the new lockfile. A project without
external dependencies doesn't need one.

`struo query targets` lists the [targets](/guide/concepts#target) Struo found:

| Target | What it does |
| --- | --- |
| `mix` | Builds the application for development |
| `mix_application_dev`, `mix_application_test`, `mix_application_prod` | Build the application in one environment |
| `mix_tests` | Runs your tests, if the project has files under `test/` |
| `mix_lint` | Checks formatting and unused dependencies |
| `mix_release` | Builds a production release |

Run the tests:

```sh
struo test
```

Tests run every time, even when nothing changed, and they see the variables in your
shell. A suite that needs a database works as it does with `mix test`, so start the
database first. The compiled code is still reused.

Run a Mix task in the development environment:

```sh
struo run mix_application_dev -- phx.server
```

The arguments after `--` are the task and its options. The task runs every time.
When it ends, Struo prints a summary and the task's output.

### Confirm caching

Build twice:

```sh
struo build
struo build
```

The second build says `cached`. If you change one dependency, Struo compiles that
package and the code that uses it. If you change your own code, Struo compiles your
application.

Struo also compiles again when another file in the project changes, such as a
version file, because your code might read it. Files under `tmp/` don't count.

`struo build` follows `MIX_ENV` and uses `dev` when it isn't set. `struo test` always
uses `test`.

## Work with one target

```sh
struo build mix_application_prod
struo test mix_tests
struo run mix_lint
```

`mix_lint` runs `mix deps.unlock --check-unused` and
`mix format --check-formatted`. [Declare a target](#lint-and-release) to add your
own checks, such as Credo.

### Umbrellas, nested projects, and path dependencies

In an umbrella, run `mix deps.get --check-locked` once at the root. Each child gets
its own targets, whose names start with its directory:

```sh
struo test apps/accounts/mix_tests
```

You can also run Struo inside a child's directory to work on that child. In an
umbrella, only the root checks for unused dependencies.

To also run the tests of separate Mix projects in subdirectories, which `mix test`
doesn't do, [name their directories](/guide/graph/ecosystems#name-projects-in-subdirectories).
Fetch the dependencies of each one first,
and start any service its tests need.

A `path:` dependency has to be in the same Git repository. Without Git, it has to be
inside the directory where you run Struo.

## Manage dependencies

Change dependencies with Mix, then build:

```sh
mix deps.get
struo build
```

Struo compiles each package on its own, so an upgrade affects only that package and
the code that uses it. Hex and Git packages built with Mix or Rebar 3 work. A package
that needs Make or a custom compile command stops the build with an error, so keep
building that project with Mix.

## Build a release

```sh
struo build mix_release
```

This works for a project that supports `mix release`. It doesn't build web assets. If
your release needs a step such as `assets.deploy`, [declare it](#lint-and-release)
with `pre_tasks`.

## Declare targets

Declare a target yourself to add checks or release steps, to set up a database before
tests, or to build Elixir code that has no `mix.exs`.

### Declare a standalone library and test

Create these files. `struo.star` goes at the root of your repository:

```text
struo.star
apps/greeting/
├── lib/
│   └── greeting.ex
└── test/
    ├── test_helper.exs
    └── greeting_test.exs
```

Add this to `struo.star`:

```starlark
def greeting():
    elixir_library(
        name = "greeting",
        srcs = ["lib/**/*.ex"],
        app_name = "greeting",
        mix_env = "test",
    )

    elixir_test(
        name = "greeting_test",
        srcs = ["test/**/*.exs"],
        deps = ["./greeting"],
    )

directory("apps/greeting", greeting)
```

```sh
struo build apps/greeting/greeting
struo test apps/greeting/greeting_test
```

The library needs `mix_env = "test"` because a test uses code compiled for the test
environment. Unlike `mix_tests`, a test you declare is reused when nothing changed.
Its log is at `.struo/out/apps/greeting/greeting_test/test/elixir-test.log`.

Name the target when you build. A plain `struo build` doesn't pick up targets like
these.

### Compile with the project's Mix compilers

Use `mix_project` for an application with a `mix.exs`. This example creates and
migrates a database before the tests:

```starlark
mix_dependencies(
    name = "dependencies_test",
    srcs = ["mix.exs", "mix.lock"],
    resolver_inputs = ["mix.exs", "mix.lock", "deps/*/mix.exs", "deps/*/rebar.config"],
    mix_env = "test",
    target_prefix = "mix-test",
)

mix_project(
    name = "application_test",
    srcs = ["lib/**/*", "test/support/**/*"],
    deps = ["./dependencies_test"],
    app_name = "greeting",
    mix_env = "test",
    manifest = "mix.exs",
    compile_args = ["--warnings-as-errors"],
)

elixir_test(
    name = "tests",
    srcs = ["test/**/*.exs"],
    deps = ["./application_test"],
    cacheable = False,
    setup_tasks = [
        ["ecto.create", "--quiet", "--no-compile", "--no-deps-check"],
        ["ecto.migrate", "--quiet", "--no-compile", "--no-deps-check"],
    ],
    data = ["priv/repo/migrations/**/*"],
)
```

```sh
mix deps.get --check-locked
struo test tests
```

Keep `cacheable = false` for tests that use a database or another service. Without
it, Struo reuses an earlier pass and doesn't contact the service.

### Import locked Hex packages

`mix_dependencies` gives your targets the packages in `mix.lock`. Declare one for each
environment you build, with its own `mix_env` and `target_prefix`.

If `mix.exs` has `path:` dependencies, name the target that builds each one:

```starlark
path_dependencies = {"local_helper": "./local_helper"},
```

If a package reads your configuration while it compiles, list every configuration file
and the one to start from:

```starlark
config = ["config/**/*.exs"],
config_entry = "config/config.exs",
```

The [`mix_dependencies` reference](/reference/prelude/mix_dependencies) covers the
other settings.

## Lint and release

Add your own checks to a `mix_project` target, then start them with `struo run`:

```starlark
run_tasks = [
    ["deps.unlock", "--check-unused"],
    ["format", "--check-formatted"],
    ["credo"],
],
run_cacheable = True,
```

`run_cacheable = true` reuses a passing result. Leave it out for a task that contacts a
service.

A release starts from an application compiled for production:

```starlark
mix_project(
    name = "application_prod",
    srcs = ["lib/**/*"],
    deps = ["./dependencies_prod"],
    app_name = "greeting",
    mix_env = "prod",
)

mix_release(
    name = "release",
    srcs = ["mix.exs"],
    deps = ["./application_prod"],
    manifest = "mix.exs",
    config = ["config/**/*.exs"],
)
```

`dependencies_prod` is a `mix_dependencies` target with `mix_env = "prod"`. To prepare
assets first, add `pre_tasks` to the release. List the files and programs those tasks
use in `data` and `tools`, or Struo won't notice when they change. See
[`mix_release`](/reference/prelude/mix_release).

## Build remotely

`struo build --remote` compiles on another machine. The worker image needs Erlang,
Elixir, Hex, and Rebar, for Linux on `x86_64` or `arm64`. You also need the same tools
and the fetched dependencies on your computer.

Tell Struo where the tools are in the image. Replace these paths with yours:

```starlark
use_infrastructure(
    execution = {
        "provider": "workers",
        "properties": {
            "elixir": {
                "schema_version": 1,
                "os": "linux",
                "arch": "x86_64",
                "elixir_bin": "/opt/elixir/bin",
                "erlang_bin": "/opt/erlang/bin",
                "mix_home": "/opt/mix",
                "rebar3": "/opt/mix/rebar3",
            },
        },
    },
)
```

Add `environment` with the image name to stop the build when the image is a different
one. `struo test` for Mix projects runs on your computer only. See
[Remote Execution](/guide/infrastructure/remote-execution) to set up a provider.

## Troubleshooting

- If a lockfile or dependency is missing, run `mix deps.get`, then
  `mix deps.get --check-locked`.
- If there is no `mix_tests` target, check that the project has files under `test/`.
- If the error comes from `mix.exs`, look at the code in it. Struo runs the file to
  read your settings, for up to 30 seconds. Ordinary Elixir code works. Calling
  `Mix.Project.config/0`, starting a Mix task, or defining a module with the name of
  one of Mix's own doesn't, so move that code out of `mix.exs`.
- If the error is about `apps` or `apps_path`, use the same values in every
  environment.
- If the error comes from `mix.lock`, let Mix write the file again. Struo reads it as
  data and doesn't run code in it.

## Next steps

- [Run Tests](/guide/graph/testing): read failures and repeat a test.
- [Use Struo in CI](/guide/ci): share results between CI and your team.
- [Linting](/guide/graph/linting): get findings from Credo and other tools as data.
- [Remote Execution](/guide/infrastructure/remote-execution): choose where builds run.
