# `bazel_binary`

A `bazel_binary` is a program from a Bazel workspace.
[`bazel_workspace`](/reference/prelude/bazel_workspace) creates one for each rule whose class
ends in `_binary`, such as `cc_binary`, and for each executable `genrule`. You don't declare
it yourself.

## Example

The name is the Bazel label with a `bz_` prefix and `_` for each `/` and `:`, so
`//src:server` is `bz_src_server`:

```sh
struo build bz_src_server
struo run bz_src_server
```

Print a workspace that has one:

```sh
struo query example bazel_binary bazel-workspace-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bazel_label` | string | yes |  | Fully qualified Bazel label of the binary rule, for example `//src:kura`. Set by `bazel_workspace`. |
| `bazel_rule_kind` | string | yes |  | Bazel rule class, for example `rust_binary`. Set by `bazel_workspace`. |
| `bazel` | string | no | `bazel` | Bazel executable from the workspace. |
| `env` | map&lt;string,string&gt; | no | `{}` | Environment variables from the workspace. |
| `toolchain_inputs` | list&lt;string&gt; | no | `[]` | Host toolchain paths from the workspace. With `native_tool`, list all implicit toolchain inputs to cache build commands. |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Test environment variables from the workspace. |
| `coverage_per_test` | bool | no | `false` | Kept for compatibility. Struo does not collect per-test coverage for Bazel targets. |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Source patterns kept for compatibility. Setting them does not enable coverage. |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `bazel_target`, `bazel_module_metadata` | The Bazel rules this one uses |

## Providers and verbs

The target emits `bazel_binary` and `bazel_target` and has the `build` and `run` verbs, without
named output groups. Neither needs Bazel on your computer. When `native_tool` on the
workspace analyzes a `MODULE.bazel` project, `struo run` doesn't work on its programs.

See the [Bazel page](/guide/graph/bazel) for how to find runfiles and when
`struo bazel` passes commands to an installed Bazel.

## Sources

- [Bazel command-line reference](https://bazel.build/reference/command-line-reference)
  describes what building and running a label mean in Bazel.
