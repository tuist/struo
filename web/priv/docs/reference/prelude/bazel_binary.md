# `bazel_binary`

Resolver-generated [Bazel](https://bazel.build) binary rule materialized as
a Struo graph target.

## Description

[`bazel_workspace`](/reference/prelude/bazel_workspace) creates these targets
for rule classes ending in `_binary`, such as `cc_binary`. By default, Struo
also treats an executable `genrule` as a `bazel_binary`. Do not declare
`bazel_binary` in `struo.star`.

By default, you can build and run supported binaries without installing Bazel.
If you use `native_tool` to analyze a `MODULE.bazel` workspace, you can build
the binary but cannot run it with `struo run`.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bazel_label` | string | yes |  | Fully qualified Bazel label of the binary rule, for example `//src:kura`. Set by the resolver. |
| `bazel_rule_kind` | string | yes |  | Bazel rule class, for example `rust_binary`. Set by the resolver. |
| `bazel` | string | no | `bazel` | Bazel executable forwarded from the workspace seed. |
| `env` | map&lt;string,string&gt; | no | `{}` | Environment variables from the workspace. |
| `toolchain_inputs` | list&lt;string&gt; | no | `[]` | Host toolchain paths from the workspace. With `native_tool`, list all implicit toolchain inputs to cache build commands. |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Test runtime environment forwarded from the workspace seed. |

## Providers and verbs

The target provides `bazel_binary` and `bazel_target` and supports `build`
and `run` by default.

## Direct use

```sh
struo build bz_src_kura
struo run bz_src_kura
```

See the [Bazel guide](/guide/graph/bazel) for how to find runfiles and when
`struo bazel` passes commands to an installed Bazel.

## Sources

- [Bazel command-line reference](https://bazel.build/reference/command-line-reference)
  describes native build and run semantics.
