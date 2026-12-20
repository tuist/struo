# `bazel_workspace`

Experimental [Bazel](https://bazel.build) MODULE workspace seed.

## Description

`bazel_workspace` selects modules in Struo's graph and creates demanded
repository producers for supported local modules, registry archives, direct
repository rules, and regular module extensions. A pinned Bazel 9.3.3 analysis
bridge loads the selected graph and supplies rule enumeration and per-target
action analysis. It cannot invoke native module selection.

Configure the installation, compiled bridge, driver, and real Python interpreter
through `native_tool` or its environment defaults. Native evaluation runs
uncached under OS-enforced read-only-workspace confinement with denied network;
unsupported executors reject it. Ordinary Bazel or Bazelisk installation alone
is insufficient. See the [Bazel guide](/guide/graph/bazel) for prerequisites,
environment variables, explicit configuration, and current limits.

Struo discovers `MODULE.bazel` without writing a manifest when discovery tools
and analysis prerequisites are available. WORKSPACE-only seeds fail with
`bazel_workspace_resolution_unsupported` before native discovery or resolution.
Migrate declarations to `MODULE.bazel` and include it in `resolver_inputs`.
Include existing lockfiles and each local module's declaration too.

For selected outputs, Struo executes supported actions with declared inputs,
outputs, and environments. Complete `toolchain_inputs` enable spawn caching;
they must cover implicit host dependencies such as system headers, compiler
subprocesses, and link libraries. Without that declaration, spawns run uncached.
File writes and supported aliases use cacheable primitives. Required
runfiles-tree actions remain unsupported.
Unsupported required action contracts fail explicitly, without native fallback.

Graph-owned test, run, and coverage execution remain unsupported, including
when `coverage_per_test` is enabled. Declared verbs and test selection
metadata do not certify execution support. Native analysis remains uncached,
affected selection remains conservative, and builds never write the native
source lockfile. These contracts do not provide hermetic remote execution,
cross-host cache portability, or portable graph replay.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `native_tool` | map&lt;string,string&gt; | no | `{}` | Pinned Bazel 9.3.3 `install_base`, compiled `bridge`, `driver`, and real `python`. Environment defaults can fill missing entries. Required for analysis. |
| `native_flags` | list&lt;string&gt; | no | `[]` | Explicit allowlisted analysis flags, applied after workspace `.bazelrc` options. Output protocol overrides are unsupported. |
| `bazel` | string | no | `bazel` | Legacy executable setting. It does not replace `native_tool` or authorize native solving. |
| `env` | map&lt;string,string&gt; | no | `{}` | Declared analysis and execution environment. Native action environments take precedence. Inherited `--repo_env=NAME` reads this map, not ambient host values. |
| `toolchain_inputs` | list&lt;string&gt; | no | `[]` | Absolute host files and trees covering implicit toolchain inputs. Required for spawn caching, not a remote execution declaration. |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Retained runtime configuration; graph-owned tests remain unsupported. |
| `coverage_per_test` | bool | no | `false` | Legacy coverage setting; does not enable graph-owned coverage. |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Retained coverage source configuration; does not enable graph-owned coverage. |
| `query` | string | no | `kind("rule", //...)` | Rule enumeration query. |
| `test_query` | string | no | All enumerated test rules | Test-root selection metadata; does not enable graph-owned test execution. |
| `exclude_packages` | list&lt;string&gt; | no | `[]` | Package prefixes to strip from the default query. |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Package-relative text globs for MODULE declarations and existing native lockfile. |

## Workspace `.bazelrc`

Supported options in unconditional `common`, `build`, and `test` entries:

- Package loading: `--incompatible_disallow_empty_glob`.
- Java configuration: `--java_language_version`, `--java_runtime_version`,
  `--tool_java_language_version`, `--tool_java_runtime_version`, and `--javacopt`.
- C++ configuration: `--cxxopt`, `--host_cxxopt`, and `--interface_shared_objects`.
- Java runtime module flags: `--incompatible_java_info_merge_runtime_module_flags`.

Discovery uses loading options from `common` then `build`, so it sees the same
packages as build analysis. Build analysis and its configured-output lookup use
the same `common` and `build` configuration. Native repository and extension
evaluation also inherit `test`,
as Bazel's fetch command does. This does not enable graph-owned test execution.
Entries within a section retain file order. Imports, named configs, startup
options, and other options are rejected. System and home rc files are not read.

## Providers and verbs

The seed emits `bazel_workspace` and exposes `build`. Deferred resolution
materializes library-style `bazel_target`, binary `bazel_binary`, and test
`bazel_test` rules. Generated names fold label separators into underscores with
a `bz_` prefix, for example `//src:kura` becomes `bz_src_kura`. Fresh selectors
can demand deferred discovery; the initial query need not list all rules.

## Direct use

With analysis tools configured, declare an explicit seed:

```toml
[[target]]
name = "bazel"
kind = "bazel_workspace"

[target.attrs]
resolver_inputs = ["MODULE.bazel", "MODULE.bazel.lock", "**/MODULE.bazel"]
native_flags = ["--compilation_mode=fastbuild"]
```

Omit the lockfile input only when no lockfile exists. Then request a supported
rule build:

```sh
struo query targets
struo build bz_src_kura
```

The [Bazel guide](/guide/graph/bazel) distinguishes compatibility-wrapper
passthrough from graph execution. A graph failure does not delegate to Bazel.

## Sources

- [Bazel query language](https://bazel.build/query/language) describes rule enumeration.
- [Bazel action queries](https://bazel.build/query/aquery) describe action analysis.
