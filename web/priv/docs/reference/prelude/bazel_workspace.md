# `bazel_workspace`

A [Bazel](https://bazel.build) workspace that Struo reads and builds itself.
Experimental.

## Description

`bazel_workspace` reads the workspace's `MODULE.bazel`, `WORKSPACE`, or
`WORKSPACE.bazel` with its `BUILD` and `.bzl` files, and adds one target for each
rule. Bazel doesn't need to be installed. Struo finds such a workspace without a
manifest; declare this target only to change a setting below. The
[Bazel page](/guide/graph/bazel) shows how to use it.

Struo runs the build steps itself and reuses their results. A rule, repository, or
step it doesn't support stops the build with an error, and Struo doesn't hand the
work to Bazel. It never writes `MODULE.bazel.lock`.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `native_flags` | list&lt;string&gt; | no | `[]` | Bazel flags for the whole workspace, applied after `.bazelrc`, such as `--config=ci`. |
| `query` | string | no | `kind("rule", //...)` | A Bazel query that selects the rules to add as targets. |
| `test_query` | string | no | every test rule | A Bazel query that selects the tests `struo test` runs without a name. |
| `exclude_packages` | list&lt;string&gt; | no | `[]` | Packages to leave out, with everything below them. |
| `env` | map&lt;string,string&gt; | no | `{}` | Environment variables for build steps and tests. |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Extra environment variables for tests. |
| `toolchain_inputs` | list&lt;string&gt; | no | `[]` | Absolute paths of compilers, headers, and libraries on the computer. A change to one of them runs the build steps again. |
| `coverage_per_test` | bool | no | `false` | Kept for compatibility. Struo does not collect per-test coverage for Bazel targets. |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Source patterns kept for compatibility. Setting them does not enable coverage. |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Patterns for the workspace files to read. |
| `native_tool` | map&lt;string,string&gt; | no | `{}` | Analyze a `MODULE.bazel` workspace with a Bazel 9.3.3 installation instead. Needs `install_base`, `bridge`, `driver`, and `python`. |
| `native_tool_env` | map&lt;string,string&gt; | no | `{}` | Environment variables for that installation. |
| `bazel` | string | no | `bazel` | The Bazel executable that `native_tool` uses. |

## Workspace `.bazelrc`

Struo reads the `.bazelrc` in the workspace, with its `import` and `try-import`
lines and named configurations. It doesn't read the files in your home or system
directories. It ignores a flag it doesn't know, without a warning, so check the
ones you rely on.

With `native_tool`, a flag that isn't supported stops the build instead.

## Providers and verbs

The workspace target provides `bazel_workspace` and supports `build`. By default,
Struo uses the Bazel rule class, not the target name, to choose the target kind.
For example, `cc_test(name = "checks")` creates a `bazel_test`.

| Bazel rule | Kind | Verbs |
| --- | --- | --- |
| Rule class ends in `_test` | `bazel_test` | `build`, `test` |
| Rule class ends in `_binary` or executable `genrule` | `bazel_binary` | `build`, `run` |
| Other build rules | `bazel_target` | `build` |

If you use `native_tool` to analyze a `MODULE.bazel` workspace, you can build
these targets but cannot use `struo test` or `struo run` on them.

A target's name is the label with a `bz_` prefix and `_` for each `/` and `:`.
`//src:server` becomes `bz_src_server`.

## Direct use

```starlark
bazel_workspace(
    name = "bazel",
    srcs = ["MODULE.bazel"],
    native_flags = ["--compilation_mode=opt"],
    exclude_packages = ["third_party"],
)
```

```sh
struo query targets
struo build bz_src_server
```

## Sources

- [Bazel query language](https://bazel.build/query/language) describes rule enumeration.
- [Bazel action queries](https://bazel.build/query/aquery) describe action analysis.
