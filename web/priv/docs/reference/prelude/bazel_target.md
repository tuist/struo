# `bazel_target`

Resolver-generated [Bazel](https://bazel.build) library-style rule
materialized as a Struo graph target.

## Description

`bazel_target` is created by the
[`bazel_workspace`](/reference/prelude/bazel_workspace) resolver for every
rule whose class does not end in `_test` or `_binary`. Direct authoring of
`bazel_target` in `struo.toml` is rejected: the resolver must materialize it
so the `bazel_label` and `bazel_rule_kind` attributes stay tied to real
Bazel state.

`bazel_target` uses the pinned selected-graph analysis bridge to obtain the
default, hidden, and validation output closure for its label. Struo supplies
demanded repository producers and executes supported actions without native
dependency selection. Owned spawns have explicit environments and declared
inputs and outputs. Spawn caching additionally requires complete
`toolchain_inputs`. File writes and supported aliases use cacheable Struo
primitives. Required runfiles-tree
actions remain unsupported.

Before a spawn executes on a cache miss, Struo removes its declared outputs,
matching Bazel's clean-output contract. Warm hits restore those outputs instead
of rerunning the command.

Unknown required action contracts fail explicitly. Graph-owned execution
does not fall back to `bazel build` or reuse a native output base as a dependency
source. Native analysis remains uncached and requires the prerequisites in the
[Bazel guide](/guide/graph/bazel).

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bazel_label` | string | yes |  | Fully qualified Bazel label of the underlying rule, for example `//src:kura_lib`. Set by the resolver. |
| `bazel_rule_kind` | string | yes |  | Bazel rule class reported by `bazel query --output=label_kind`, for example `rust_library`. Set by the resolver. |
| `bazel` | string | no | `bazel` | Bazel executable forwarded from the workspace seed. |
| `env` | map&lt;string,string&gt; | no | `{}` | Declared environment forwarded from the workspace seed. Empty values override inherited host variables; native `aquery` action environments take precedence. |
| `toolchain_inputs` | list&lt;string&gt; | no | `[]` | Complete implicit host toolchain inputs, forwarded from the workspace seed. Required for spawn caching. |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Test runtime environment forwarded from the workspace seed. |

## Providers and verbs

The target emits `bazel_target` and exposes only the `build` verb. Use
[`bazel_test`](/reference/prelude/bazel_test) for test rules and
[`bazel_binary`](/reference/prelude/bazel_binary) for binary rules.

## Direct use

`bazel_target` is discovered through its workspace seed. Query the initial
graph, which may contain only the seed and deferred promises:

```sh
struo query targets
```

Build one label without leaving the Struo command surface:

```sh
struo build bz_src_kura_lib
```

See the [`bazel_workspace`](/reference/prelude/bazel_workspace) reference for
the workspace-level attributes that control graph enumeration.

## Sources

- [Bazel command-line reference](https://bazel.build/reference/command-line-reference)
  describes native build semantics, not a fallback execution path.
