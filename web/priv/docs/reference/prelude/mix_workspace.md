# `mix_workspace`

A `mix_workspace` turns a Mix project into targets: its packages, the compiled application, its
tests, and its releases. Struo creates it for a project with a `mix.exs`, so you need no
`struo.star`. Declare one yourself only to change an attribute. The
[Elixir guide](/guide/graph/elixir) starts from a project you already have.

## Example

```starlark
mix_workspace(
    name = "mix",
    srcs = ["mix.exs"],
    resolver_inputs = ["mix.exs", "mix.lock", ".formatter.exs", "config/**/*.exs"],
)
```

To see the targets Struo creates:

```sh
struo query targets
```

Print the complete starter, with its source files:

```sh
struo query example mix_workspace mix-workspace-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `mix_env` | string | no | empty | Default build environment; otherwise follows `MIX_ENV`, then `dev` |
| `manifest` | string | no | `mix.exs` | Package-relative Mix project manifest |
| `lockfile` | string | no | `mix.lock` | Package-relative authoritative lockfile |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Text inputs available while deriving the graph |
| `test_staged_workspace` | bool | no | `false` | Enable a fresh private native `_build` layout for this project's generated test target |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `mix_project`, `mix_workspace` | The application that a build without a target name builds, or a nested project. Struo fills this in |

## Providers and verbs

The target emits `mix_workspace`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

## What Struo creates

Struo evaluates `mix.exs` for development, test, and production, and creates
[`mix_dependencies`](/reference/prelude/mix_dependencies),
[`mix_project`](/reference/prelude/mix_project),
[`elixir_test`](/reference/prelude/elixir_test), and
[`mix_release`](/reference/prelude/mix_release) targets. `mix.exs` and `mix.lock` stay the
source of truth.

`struo build` builds the application in the environment from `mix_env`, then from the `MIX_ENV`
variable, then `dev`.

Every project file outside hidden, build, and dependency directories is an input, so changing a
file that the code embeds rebuilds the application. Struo leaves out `tmp/`, where ExUnit writes
test files, and includes hidden `.ex` and `.exs` files such as `.formatter.exs`. Compiled
results also depend on the location of the checkout, because bytecode can contain paths.

## Fetch dependencies first

A project with external dependencies needs a current `mix.lock` and the sources in `deps`. Fetch
them before you load the graph:

```sh
mix deps.get --check-locked
```

Leave out `--check-locked` only to create or update the lockfile. Struo resolves with private
Mix and Hex home directories and Hex offline. A project with only path dependencies can do
without a lockfile.

## Umbrella projects

At an umbrella root, Struo selects the `mix_workspace` of each child and creates one
`mix_dependencies` target per environment from the root lockfile. A child whose `lockfile` lies
in the umbrella root depends on the root's packages it declares and on its `in_umbrella`
siblings, and declares the root lockfile and configuration as inputs.

## Which project a command uses

In a project directory without a `struo.star`, `struo build`, `struo test`, `struo run`,
`struo lint`, and `--all` act on that Mix project. Inside an umbrella child they act on that
child, and load the root and the siblings it depends on. Path dependencies next to the project
are found up to the root of the Git repository, without extra configuration.

Other kinds of project in the same repository are not loaded unless you name one. In the
repository root, a command without a target keeps ordinary discovery. A `struo.star` above the
directory takes priority.

## Tests

Tests use the paths and aliases that Mix configures. They run on every invocation and inherit
your environment, so database setup and installed tools behave as under `mix test`. The
application and its dependencies are compiled by build actions, not again by the test alias.

Tests get a temporary build directory at the same depth as Mix's `_build`, so relative paths to
fixtures work without touching your own `_build`. For tests that look for `_build/test/lib` from
the working directory, set `test_staged_workspace = True`. The test target then runs in a fresh
private copy of the project with Mix's own build layout. Code compiled with `__DIR__` still
holds the original path, which can differ from that copy. The attribute applies to this project,
not to umbrella children. See [`elixir_test.staged_workspace`](/reference/prelude/elixir_test)
for its input and symbolic link rules.

`struo query affected-tests` selects an application's tests and its dependents' tests when its
`mix.exs` changes. A change to an umbrella's root `mix.exs` selects the tests of the children
that share its lockfile.

## Sources

- [Mix project configuration](https://hexdocs.pm/mix/Mix.Project.html) defines the evaluated
  project metadata.
- [Mix tasks](https://hexdocs.pm/mix/Mix.Task.html) define project task behavior.
