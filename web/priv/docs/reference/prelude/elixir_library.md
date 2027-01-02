# `elixir_library`

An `elixir_library` compiles Elixir sources into bytecode that other Elixir targets use. Declare
one for each part of your code that should compile on its own. For a whole Mix project, Struo
creates the targets through [`mix_workspace`](/reference/prelude/mix_workspace).

## Example

```starlark
elixir_library(
    name = "greeting",
    srcs = ["lib/**/*.ex"],
    app_name = "greeting",
)
```

Print the complete starter, with its source files:

```sh
struo query example elixir_library elixir-library-minimal
```

To test the library, add an [`elixir_test`](/reference/prelude/elixir_test) and a second library
target with `mix_env = "test"`.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `app_name` | string | no | target name | Elixir application name; `-` and `.` are rewritten as `_` when omitted |
| `mix_env` | string | no | `prod` | Mix environment exported while compiling and testing, such as `prod`, `test`, or `dev` |
| `mix_config` | string | no | empty | Optional package-relative Mix project file that compilation depends on |
| `version` | string | no | `0.1.0` | Application version written to generated metadata |
| `description` | string | no | `""` | Application description written to generated metadata |
| `app_description` | string | no | `""` | Another name for `description`, as in Bazel |
| `applications` | list&lt;string&gt; | no | `["kernel", "stdlib", "elixir"]` | Runtime applications written to generated metadata |
| `extra_apps` | list&lt;string&gt; | no | `[]` | Runtime applications appended to `applications` |
| `included_applications` | list&lt;string&gt; | no | `[]` | Included applications written to generated metadata |
| `registered` | list&lt;string&gt; | no | `[]` | Registered process names written to generated metadata |
| `consolidate_protocols` | bool | no | `true` | Consolidate protocols after compilation and stage consolidated protocol bytecode into the application |
| `config` | list&lt;string&gt; | no | `["config/**/*.exs"]` | Config file globs that compilation depends on |
| `config_files` | list&lt;string&gt; | no | `[]` | Another name for `config`, as in Buck2: config file globs |
| `data` | list&lt;string&gt; | no | `[]` | Data file globs available during compile |
| `priv` | list&lt;string&gt; | no | `[]` | Priv file globs copied into the application priv output |
| `resources` | list&lt;string&gt; | no | `[]` | Another name for `priv`, as in Buck2: globs copied into the application priv output |
| `include` | list&lt;string&gt; | no | `["include/**/*.hrl"]` | Erlang header globs that compilation depends on |
| `docs` | list&lt;string&gt; | no | `[]` | Documentation file globs that compilation depends on |
| `os_env` | map&lt;string, string&gt; | no | `{}` | Another name for `env`, as in Buck2: variables exported before Elixir compile and test commands |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variable names inherited before explicit `env` values |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables exported before running Elixir compile and test commands |
| `compile_args` | list&lt;string&gt; | no | `[]` | Additional arguments appended to `elixirc` |
| `elixirc_opts` | list&lt;string&gt; | no | `[]` | Another name for `compile_args`, as in Bazel |

Declared but unsupported attributes: `app_src`, `app_src_vsn`, `appup_src`,
`erl_opts`, `ez_deps`,
`extra_includes`, `extra_properties`, `include_src`, `mod`, `shell_configs`,
and `shell_libs`. Setting one stops the build, even to its default.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `elixir_app` | Elixir applications available on the compile path |

## Providers

The target emits `elixir_app`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `bytecode` |

## How sources are compiled

Struo compiles all sources of the target together, so macros, structs, and protocols can refer to
each other. Changing one file compiles the whole target again. Code that other targets need while
they compile, such as a macro, belongs in its own `elixir_library`. That also keeps a large
project, such as a Phoenix application, from compiling as one piece.

Struo doesn't use Mix here and needs no `mix.exs`. It loads the files in `config` before it
compiles, so `Application.compile_env` returns the right values. List libraries in `deps` and not
as built directories in `compile_args`, because Struo can't build or cache those.

Use [`mix_dependencies`](/reference/prelude/mix_dependencies) for third-party
packages selected by `mix.exs` and pinned by `mix.lock`. It emits `elixir_app`, so
list it in `deps` like any other library.

## Inputs found while compiling

Some inputs are known only after compiling: external resources, environment variables and settings read at
compile time, modules with `__mix_recompile__?/0`, and protocols with their implementations. Struo records
them with the bytecode and checks them before it reuses a result. A change to one compiles the target
again, even when no source changed.

The first build after you add one of these may ignore the remote cache, because Struo learns about
the input only by compiling.

## Provider Record

| Field | Type | Meaning |
| --- | --- | --- |
| `app_name` | string | Elixir application name |
| `mix_env` | string | Mix environment exported during compilation and tests |
| `ebin_dir` | string | Directory containing compiled application bytecode and the generated application file |
| `priv_dir` | string | Directory containing copied priv files |
| `include_dir` | string | Directory containing copied Erlang header files |
| `compile_metadata` | string | File containing dynamic compile metadata used for cache invalidation |
| `compile_warnings` | string | File containing persisted compiler warning diagnostics |
| `transitive_elixir_apps` | list&lt;record&gt; | This application plus dependency applications available to downstream Elixir targets |
| `transitive_sources` | list&lt;string&gt; | Source files from this target and Elixir dependencies |
