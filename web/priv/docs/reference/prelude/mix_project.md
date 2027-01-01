# `mix_project`

A `mix_project` compiles your own Mix project with the compilers that `mix.exs` registers, and
can run its Mix tasks. Declare one when you write Elixir targets yourself and the project needs
Mix's compilers. [`elixir_library`](/reference/prelude/elixir_library) is enough for plain
Elixir code, and [`mix_workspace`](/reference/prelude/mix_workspace) creates this target for you
in a plain Mix project.

## Example

```starlark
mix_project(
    name = "application",
    srcs = ["lib/**/*"],
    deps = ["./mix_dependencies"],
    app_name = "greeting",
    mix_env = "dev",
    manifest = "mix.exs",
    run_task = "phx.server",
)
```

`struo build application` compiles the project, and `struo run application` starts the Phoenix
server.

Print the complete starter, with its source files:

```sh
struo query example mix_project mix-project-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `app_name` | string | no | target name | Mix application name |
| `mix_env` | string | no | `prod` | Mix environment used for compilation and run tasks |
| `manifest` | string | no | `mix.exs` | Package-relative Mix project manifest |
| `lockfile` | string | no | `mix.lock` | Package-relative lockfile staged when present |
| `config` | list&lt;string&gt; | no | `["config/**/*.exs"]` | Configuration file globs included in the build |
| `config_files` | list&lt;string&gt; | no | `[]` | Additional configuration file globs |
| `data` | list&lt;string&gt; | no | `[]` | Data file globs available to project compilers |
| `priv` | list&lt;string&gt; | no | `[]` | Private application files copied into the application output |
| `resources` | list&lt;string&gt; | no | `[]` | Additional private application files |
| `include` | list&lt;string&gt; | no | `["include/**/*.hrl"]` | Erlang header files copied into the application output |
| `tools` | list&lt;string&gt; | no | `[]` | Workspace files read or executed by custom project compilers |
| `os_env` | map&lt;string, string&gt; | no | `{}` | Environment values exported during build and run actions |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment names inherited by build and run actions |
| `env` | map&lt;string, string&gt; | no | `{}` | Explicit environment values exported during build and run actions |
| `compile_args` | list&lt;string&gt; | no | `[]` | Additional arguments for the compiler pipeline |
| `run_task` | string | no | empty | Mix task exposed through `struo run`; when empty, the caller may supply the task after `--` |
| `run_tasks` | list&lt;list&lt;string&gt;&gt; | no | `[]` | Ordered Mix tasks and their exact arguments; mutually exclusive with `run_task` |
| `run_no_compile` | bool | no | `true` | Pass `--no-compile` to the run task |
| `run_no_deps_check` | bool | no | `true` | Pass `--no-deps-check` to the run task |
| `run_args` | list&lt;string&gt; | no | `[]` | Arguments passed before caller-supplied arguments |
| `run_cacheable` | bool | no | `false` | Whether a successful run action can be restored from the action cache; uncached runs inherit their parent environment |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `elixir_app` | Compiled applications loaded before the project compiler pipeline |

## Providers and verbs

The target emits `elixir_app` and `mix_project`.

| Verb | Output groups | Needs |
| --- | --- | --- |
| `build` | `bytecode` |  |
| `run` | `default` | `bytecode` |

The provider includes `app_name`, `mix_env`, `mix_config`, `source_root`, `source_inputs`,
`build_env_dir`, `app_dir`, `ebin_dir`, `priv_dir`, `include_dir`, `compile_metadata`,
`compile_warnings`, `transitive_elixir_apps`, and `transitive_sources`.

## What a build does

Dependencies are compiled by their own targets and loaded before the project compiles. Struo
puts their sources at the same relative paths as in your workspace, so compile-time macros and
path dependencies find them.

The output is the project's own Mix environment: the application directory, the compiler
manifests, consolidated protocols, and whatever the registered compilers write. Declared
sources, configuration, data, private files, headers, and tools are part of the cache key.

## Run Mix tasks

Choose the task in one of three ways:

- Set `run_task`. Arguments after `--` are added to the task.
- Leave it empty and name the task on the command line: `struo run application -- phx.server`.
- Set `run_tasks` to a list of tasks with their exact arguments, run in order. Such a target
  rejects arguments on the command line, because Struo cannot tell which task they are for.

```starlark
run_tasks = [
    ["deps.unlock", "--check-unused"],
    ["format", "--check-formatted"],
    ["credo"],
],
run_cacheable = True,
```

Runs are uncached by default, which suits servers and interactive tasks. They inherit your
environment, so the application can start installed tools and read your configuration. Values in
`env` and `os_env` win. `run_cacheable = True` caches a successful run. It then sees only the
compiler's `PATH` and a scratch home directory.

Set `run_no_compile = False` or `run_no_deps_check = False` only when the task rejects those
switches or must do its own checks.

## Sources

- [Mix compilation](https://hexdocs.pm/mix/Mix.Tasks.Compile.html) defines the registered
  compiler pipeline.
- [Mix project configuration](https://hexdocs.pm/mix/Mix.Project.html) documents application
  metadata, environments, and build paths.
