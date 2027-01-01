# `bazel_target`

Resolver-generated [Bazel](https://bazel.build) library-style rule
materialized as a Struo graph target.

## Description

[`bazel_workspace`](/reference/prelude/bazel_workspace) creates these targets
for build rules such as `cc_library`. Do not declare `bazel_target` in
`struo.star`.

By default, you can build supported rules without installing Bazel. You can
also use `native_tool` to analyze a `MODULE.bazel` workspace with Bazel. In
either case, Struo runs the build steps itself. If a required step is
unsupported, the build fails instead of falling back to `bazel build`.
See the [Bazel guide](/guide/graph/bazel) for prerequisites and limits.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bazel_label` | string | yes |  | Fully qualified Bazel label of the underlying rule, for example `//src:kura_lib`. Set by the resolver. |
| `bazel_rule_kind` | string | yes |  | Bazel rule class reported by `bazel query --output=label_kind`, for example `rust_library`. Set by the resolver. |
| `bazel` | string | no | `bazel` | Bazel executable forwarded from the workspace seed. |
| `env` | map&lt;string,string&gt; | no | `{}` | Environment variables from the workspace. |
| `toolchain_inputs` | list&lt;string&gt; | no | `[]` | Host toolchain paths from the workspace. With `native_tool`, list all implicit toolchain inputs to cache build commands. |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Test runtime environment forwarded from the workspace seed. |

## Providers and verbs

The target emits `bazel_target` and exposes only the `build` verb. Use
[`bazel_test`](/reference/prelude/bazel_test) for test rules and
[`bazel_binary`](/reference/prelude/bazel_binary) for binary rules.

## Direct use

List the targets Struo has discovered:

```sh
struo query targets
```

Build `//src:kura_lib` by its Struo target name:

```sh
struo build bz_src_kura_lib
```

See the [`bazel_workspace`](/reference/prelude/bazel_workspace) reference for
the workspace-level attributes that control graph enumeration.

## Sources

- [Bazel command-line reference](https://bazel.build/reference/command-line-reference)
  describes native build semantics, not a fallback execution path.
