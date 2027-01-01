# `bazel_target`

A `bazel_target` is a rule from a Bazel workspace that is neither a program nor a test, such
as a `cc_library`. [`bazel_workspace`](/reference/prelude/bazel_workspace) creates these
targets. You don't declare them yourself.

## Example

The name is the Bazel label with a `bz_` prefix and `_` for each `/` and `:`, so
`//src:kura_lib` is `bz_src_kura_lib`:

```sh
struo query targets
struo build bz_src_kura_lib
```

Print a workspace that has one:

```sh
struo query example bazel_target bazel-workspace-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bazel_label` | string | yes |  | Fully qualified Bazel label of the underlying rule, for example `//src:kura_lib`. Set by `bazel_workspace`. |
| `bazel_rule_kind` | string | yes |  | Bazel rule class reported by `bazel query --output=label_kind`, for example `rust_library`. Set by `bazel_workspace`. |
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

The target emits `bazel_target` and has one verb, `build`, without named output groups.
[`bazel_test`](/reference/prelude/bazel_test) and
[`bazel_binary`](/reference/prelude/bazel_binary) can also run.

Struo runs the build steps itself, also when `native_tool` on the workspace analyzes the
project with an installed Bazel. A step it doesn't support stops the build. Struo never hands
it to `bazel build`. See the [Bazel page](/guide/graph/bazel) for what you need to install.

## Sources

- [Bazel command-line reference](https://bazel.build/reference/command-line-reference)
  describes what building a label means in Bazel.
