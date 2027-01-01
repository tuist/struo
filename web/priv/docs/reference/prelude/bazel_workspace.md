# `bazel_workspace`

A `bazel_workspace` reads an existing [Bazel](https://bazel.build) project and adds one target
for each of its rules. Struo finds the project at the root of your workspace on its own, so
declare this target only to change one of the settings below. It is experimental. The
[Bazel page](/guide/graph/bazel) shows how to use it.

## Example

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

Print the complete starter, with its source files:

```sh
struo query example bazel_workspace bazel-workspace-native-project
```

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

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `bazel_target` | Set by Struo to the targets it found |

## Providers and verbs

The workspace target emits `bazel_workspace` and has one verb, `build`. Each rule becomes a
target of its own. The class of the rule decides its kind, so `cc_test(name = "checks")`
creates a `bazel_test`.

| Bazel rule | Kind | Verbs |
| --- | --- | --- |
| Rule class ends in `_test` | `bazel_test` | `build`, `test` |
| Rule class ends in `_binary` or executable `genrule` | `bazel_binary` | `build`, `run` |
| Other build rules | `bazel_target` | `build` |

If you use `native_tool` to analyze a `MODULE.bazel` workspace, you can build
these targets but cannot use `struo test` or `struo run` on them.

A target's name is the label with a `bz_` prefix and `_` for each `/` and `:`.
`//src:server` becomes `bz_src_server`.

## What Struo reads and runs

Struo reads `MODULE.bazel`, `WORKSPACE`, or `WORKSPACE.bazel` with the `BUILD` and `.bzl`
files. Bazel doesn't need to be installed.

Struo runs the build steps itself and reuses their results. A rule, repository, or
step it doesn't support stops the build with an error, and Struo doesn't hand the
work to Bazel. It never writes `MODULE.bazel.lock`.

## Workspace `.bazelrc`

Struo reads the `.bazelrc` in the workspace, with its `import` and `try-import`
lines and named configurations. It doesn't read the files in your home or system
directories. It ignores a flag it doesn't know, without a warning, so check the
ones you rely on.

With `native_tool`, a flag that isn't supported stops the build instead.

## Sources

- [Bazel query language](https://bazel.build/query/language) describes the language of `query` and `test_query`.
- [Bazel action queries](https://bazel.build/query/aquery) describe action analysis.
