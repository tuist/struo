# `bazel_test`

Resolver-generated [Bazel](https://bazel.build) test rule materialized as a
Struo graph target.

## Description

[`bazel_workspace`](/reference/prelude/bazel_workspace) creates these targets
for rule classes ending in `_test`, such as `cc_test`. Do not declare
`bazel_test` in `struo.star`.

By default, you can build and run supported tests without installing Bazel.
You need Python 3 to run the tests. If you use `native_tool` to analyze a
`MODULE.bazel` workspace, you can build the test executable but cannot run
it with `struo test`.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bazel_label` | string | yes |  | Resolver-owned native test label, for example `//src:kura_lib_test`. |
| `bazel_rule_kind` | string | yes |  | Resolver-owned native rule class, for example `cc_test`. |
| `bazel` | string | no | `bazel` | Legacy executable setting forwarded from the seed; not a native-solving fallback. |
| `env` | map&lt;string,string&gt; | no | `{}` | Environment variables from the workspace. |
| `toolchain_inputs` | list&lt;string&gt; | no | `[]` | Host toolchain paths from the workspace. With `native_tool`, list all implicit toolchain inputs to cache build commands. |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Extra environment variables for tests. |
| `coverage_per_test` | bool | no | `false` | Kept for compatibility. Struo does not collect per-test coverage for Bazel targets. |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Source patterns kept for compatibility. Setting them does not enable coverage. |

## Providers and verbs

The target provides `bazel_test`, `bazel_target`, and `struo_test_info` and
supports `build`, `test`, and `test-discovery` by default.

## Direct use

Build the test executable without running it:

```sh
struo build bz_src_kura_lib_test
```

Run the tests:

```sh
struo test bz_src_kura_lib_test
```

See the [Bazel guide](/guide/graph/bazel) for how to select affected tests
and when `struo bazel` passes commands to an installed Bazel.

## Sources

- [Bazel command-line reference](https://bazel.build/reference/command-line-reference)
  describes native test semantics.
