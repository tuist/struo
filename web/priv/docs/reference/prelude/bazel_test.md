# `bazel_test`

A `bazel_test` is a test from a Bazel workspace.
[`bazel_workspace`](/reference/prelude/bazel_workspace) creates one for each rule whose class
ends in `_test`, such as `cc_test`. You don't declare it yourself.

## Example

The name is the Bazel label with a `bz_` prefix and `_` for each `/` and `:`. This runs
`//src:kura_lib_test`:

```sh
struo test bz_src_kura_lib_test
```

`struo build bz_src_kura_lib_test` builds the test without running it. Print a workspace that
has one:

```sh
struo query example bazel_test bazel-workspace-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bazel_label` | string | yes |  | Full Bazel label of the test, such as `//src:kura_lib_test`. Set by `bazel_workspace`. |
| `bazel_rule_kind` | string | yes |  | Bazel rule class, such as `cc_test`. Set by `bazel_workspace`. |
| `bazel` | string | no | `bazel` | Bazel executable from the workspace. |
| `env` | map&lt;string,string&gt; | no | `{}` | Environment variables from the workspace. |
| `toolchain_inputs` | list&lt;string&gt; | no | `[]` | Host toolchain paths from the workspace. With `native_tool`, list all implicit toolchain inputs to cache build commands. |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Extra environment variables for tests. |
| `coverage_per_test` | bool | no | `false` | Kept for compatibility. Struo does not collect per-test coverage for Bazel targets. |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Source patterns kept for compatibility. Setting them does not enable coverage. |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `bazel_target`, `bazel_module_metadata` | The Bazel rules this one uses |

## Providers and verbs

The target emits `bazel_test`, `bazel_target`, and `struo_test_info`.

| Verb | Output groups |
| --- | --- |
| `build` | none |
| `test` | none |
| `test-discovery` | `test_inventory` |

Running tests needs Python 3, and no Bazel. When `native_tool` on the workspace analyzes a
`MODULE.bazel` project, `struo test` doesn't work on its tests.

See the [Bazel page](/guide/graph/bazel) for how to select affected tests
and when `struo bazel` passes commands to an installed Bazel.

## Sources

- [Bazel command-line reference](https://bazel.build/reference/command-line-reference)
  describes what testing a label means in Bazel.
