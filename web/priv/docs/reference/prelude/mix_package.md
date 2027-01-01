# `mix_package`

A `mix_package` compiles one Hex, Git, or path dependency of a Mix project.
[`mix_dependencies`](/reference/prelude/mix_dependencies) creates one for each package, with the
version, source, and checksums from `mix.lock`. You don't declare it yourself, but you see it in
queries and build output.

Print a starter that creates one:

```sh
struo query example mix_package elixir-library-with-mix-dependency
```

## Attributes

The target has the attributes of [`elixir_library`](/reference/prelude/elixir_library), such as
`app_name`, `version`, and `mix_env`. Struo also sets `srcs_exclude` to the build, dependency,
and `node_modules` directories that Mix, Rebar, and asset tools leave inside a fetched package,
so a change there selects no tests.

Struo sets these from the lockfile and the project:

| Attribute | Type | Meaning |
| --- | --- | --- |
| `_mix_locked` | bool | Proves the target was generated with locked identity data |
| `_mix_package_name` | string | Hex registry package name |
| `_mix_source` | string | Stable Hex or Git source identity |
| `_mix_checksum` | string | Hex package checksum |
| `_mix_outer_checksum` | string | Hex registry checksum |
| `_mix_revision` | string | Locked Git revision |
| `_mix_repository` | string | Hex repository or Git repository identity |
| `_mix_managers` | list&lt;string&gt; | Build managers reported by Mix and the lockfile |
| `_mix_custom_compile` | bool | Whether the dependency overrides its compile command |
| `_mix_source_root` | string | Package-relative vendored source root |
| `_mix_manifest` | string | Root Mix manifest used during resolution |
| `_mix_lockfile` | string | Root authoritative lockfile |
| `_mix_root_config_entry` | string | Root configuration entry loaded before package compilation |
| `_mix_root_config_env` | string | Root graph environment used to read configuration |
| `_mix_root_config_target` | string | Root Mix target used to read configuration |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `elixir_app` | Locked package dependencies reported by Mix |
| `source` | `mix_source` | The downloaded source of the package |

## Providers and verbs

The target emits `elixir_app`.

| Verb | Output groups |
| --- | --- |
| `build` | `bytecode` |

## Provider Record

| Field | Type | Meaning |
| --- | --- | --- |
| `app_name` | string | Mix application name |
| `package_name` | string | Registry package name |
| `version` | string | Locked package version or Git revision |
| `source` | string | Stable locked source identity |
| `checksum` | string | Hex package checksum when present |
| `outer_checksum` | string | Hex registry checksum when present |
| `revision` | string | Git revision when present |
| `repository` | string | Hex repository or Git repository |
| `managers` | list&lt;string&gt; | Native build manager metadata |
| `ebin_dir` | string | Compiled application bytecode directory |
| `priv_dir` | string | Private application output directory |
| `include_dir` | string | Erlang include output directory |
| `compile_metadata` | string | Rebar application validation marker when Rebar is used |
| `compile_warnings` | string | Persisted compiler warning diagnostics |
| `transitive_elixir_apps` | list&lt;record&gt; | This package plus reachable package applications |
| `transitive_sources` | list&lt;string&gt; | Vendored sources for this package and its dependencies |

## How a package compiles

The manager in `mix.lock` decides how the package compiles. Either way, Hex is offline, the
dependencies are declared inputs, and the bytecode, private files, and headers go to the
target's own outputs. Cached results include Mix's compiler manifests.

- **Mix** runs the compilers that the package registers. When the project declares a
  configuration, the package reads it first in the project's environment, then compiles in its
  own.
- **Rebar 3** runs directly on a private copy of the source with a cleaned-up configuration.
  Files that compile hooks write to the application's `priv` directory, such as libraries built
  by a Makefile, are kept beside the package's own `priv` files. Struo checks application
  metadata that the source provides after compilation.

Rebar results are cached per checkout, because Erlang bytecode can contain the absolute source
path. The Rebar configuration is too when the package has a `rebar.config.script`, which Mix
evaluates in the dependency's directory. For a dependency inside your checkout the script runs
in that directory, and Struo keeps the files it generates and restores them on a cache hit. For
a downloaded package it runs in a private copy.

A package that only builds with Make, or that overrides its compile command, fails before
anything runs.

## Sources

- [Mix compilation](https://hexdocs.pm/mix/Mix.Tasks.Compile.html) defines the registered
  compiler pipeline used by Mix projects.
- [Mix project configuration](https://hexdocs.pm/mix/Mix.Project.html) documents build paths,
  dependency paths, lockfiles, and project compilers.
- [Rebar 3](https://rebar3.org/) documents Erlang application compilation.
