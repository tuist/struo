# `bazel_binary`

Resolver-generated [Bazel](https://bazel.build) binary rule materialized as
a Struo graph target.

## Description

`bazel_binary` is created by the
[`bazel_workspace`](/reference/prelude/bazel_workspace) resolver for every
rule whose class ends in `_binary` (for example `rust_binary`, `cc_binary`,
`py_binary`, `go_binary`). Direct authoring in `struo.toml` is rejected: the
resolver must materialize it so the `bazel_label` and `bazel_rule_kind`
attributes stay tied to real Bazel state.

Build selects the default, hidden, and validation output closure from
Bazel's pinned selected-graph analysis bridge. Struo supplies demanded
repositories and executes supported actions without native dependency solving.
Spawns have declared inputs, outputs and environments. Spawn caching requires
complete `toolchain_inputs` on the workspace seed. File writes and supported
aliases use cacheable Struo primitives. Required runfiles-tree actions remain
unsupported. Unknown required action contracts fail explicitly without native
fallback. See the
[Bazel guide](/guide/graph/bazel) for analysis prerequisites and limits.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bazel_label` | string | yes |  | Fully qualified Bazel label of the binary rule, for example `//src:kura`. Set by the resolver. |
| `bazel_rule_kind` | string | yes |  | Bazel rule class, for example `rust_binary`. Set by the resolver. |
| `bazel` | string | no | `bazel` | Bazel executable forwarded from the workspace seed. |
| `env` | map&lt;string,string&gt; | no | `{}` | Declared environment forwarded from the workspace seed. Empty values override inherited host variables; native `aquery` action environments take precedence. |
| `toolchain_inputs` | list&lt;string&gt; | no | `[]` | Complete implicit host toolchain inputs, forwarded from the workspace seed. Required for spawn caching. |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Test runtime environment forwarded from the workspace seed. |

## Providers and verbs

The target emits `bazel_binary` and `bazel_target` and exposes the `build`
and `run` verbs. Graph-owned run execution remains unsupported despite
the declared verb. It does not expose `test`.

## Direct use

```sh
struo build bz_src_kura
```

`struo run` fails for graph-owned Bazel targets. Compatibility-wrapper
`bazel run` calls pass through to native Bazel outside graph-owned execution.

See the [`bazel_workspace`](/reference/prelude/bazel_workspace) reference for
the workspace-level attributes that control graph enumeration.

## Sources

- [Bazel command-line reference](https://bazel.build/reference/command-line-reference)
  describes native build and run semantics.
