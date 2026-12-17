# Bazel Parity

Struo can express a Bazel-style build in two ways, and they answer different
questions. [Starlark build files](/guide/graph/starlark) (`struo.star`) give
**equivalent behavior**: you write Struo's own Starlark, with its target
kinds and path syntax, and get the build Bazel would produce. The
[Bazel engine](/guide/graph/bazel) gives **syntax compatibility**: Struo reads
an unchanged `MODULE.bazel`, `BUILD.bazel`, and `.bzl` workspace without the
Bazel binary.

This page compares both with Bazel on one workspace and lists what was not
compared. A row marked "Same result" was run with each tool on the
workspace below and produced identical output. Other rows describe the
closest equivalent and say when it was not run.

## The comparison workspace

The workspace has a C library, a Rust library that calls it, a Rust binary,
a Rust integration test, a custom rule that writes a file, a macro that
declares a library with its test, and a `release` configuration that turns
on a Rust feature. The same sources carry both a Bazel description and a
Struo description:

| Role | Bazel | Struo |
| --- | --- | --- |
| Workspace root | `MODULE.bazel`, `.bazelrc`, root `BUILD.bazel` | Root `struo.star`, `mise.toml` |
| C library | `cc_library` | `c_library` |
| Rust library, binary, test | `rust_library`, `rust_binary`, `rust_test` from `rules_rust` | Built-in kinds of the same names |
| Custom rule | `rule()` in `defs.bzl` with `ctx.actions.write` | `target_kind()` in `stamp.star` with `write_path` |
| Macro | `rust_crate` in `macros.bzl` | `rust_crate` in `macros.star` |
| Release configuration | `config_setting` plus `build:release --define=mode=release` | `release` token in `select` |

The Bazel side and the Struo side of the release configuration look like
this:

```python
# Bazel: crates/greeting/BUILD.bazel
crate_features = select({
    "//:release": ["release"],
    "//conditions:default": [],
}),
```

```python
# Struo: crates/greeting/struo.star
crate_features = select({
    "release": ["release"],
    "default": [],
}),
```

Bazel 9.3.3 with `rules_rust` 0.75.0 and `rules_cc` 0.2.31, and Struo, ran
the workspace on Linux x86-64 with Rust 1.100.1:

| Step | Bazel | Struo, `struo.star` | Struo, Bazel files |
| --- | --- | --- | --- |
| Custom rule output | `hello 0.1.0` | `hello 0.1.0` | `hello 0.1.0` |
| Run the binary | `Hello, world! The answer is 42 (debug).` | Same | Same |
| Run with `release` | `Hello, world! The answer is 42 (release).` | Same | Same |
| Run the test | Passed | Passed | Passed |

The Bazel-files run had a `bazel` and `bazelisk` on `PATH` that fail when
started, so it did not use the Bazel binary.

## What each approach can express

| Capability | Bazel | Struo, `struo.star` | Struo, Bazel files |
| --- | --- | --- | --- |
| Per-package build files | `BUILD.bazel` | `struo.star`. Same result | Reads `BUILD.bazel`. Same result |
| Targets from built-in rules | `cc_library`, `rust_*` | Built-in kinds, keyword arguments. Same result | Built-in Starlark versions of common rule sets. Same result |
| Dependencies | Labels such as `//native/answer` | Paths such as `native/answer/answer`. Same result | Labels. Same result |
| Rust depending on C | `deps = [":answer"]` | `deps` on a `c_library`. Same result | Same result |
| Custom rules | `rule()`, `ctx.actions` | `target_kind()`, action globals. Same result | `rule()` evaluated by Struo. Same result |
| Macros | `def` in a `.bzl`, `load()` | `def` in a `.star`, `load()`. Same result | Same result |
| Configuration | `config_setting`, `select`, `.bazelrc` configs | `select` on tokens; `--config token=release` per run. Same result | `.bazelrc` configs, chosen on the workspace seed with `native_flags = ["--config=release"]`, not per run. Same result |
| Selecting files and flags | `select()` on `srcs`, `hdrs`, `copts`, `rustc_flags` | `select()` on `srcs`, `deps`, `c_library` headers and flags, and Rust `rustc_flags` and `linker_flags`; other attributes such as `rustc_env` and `data` stay non-configurable. Checked in Struo, not compared with Bazel | Not compared |
| Adding selects | `[...] + select(...)`, `select(...) + select(...)` | The same expressions; each select picks its own branch. Checked in Struo, not compared with Bazel | Not compared |
| Tests | `bazel test` | `struo test`. Same result | `struo test`. Same result |
| Toolchain version | `rust.toolchain(versions = [...])` downloads that compiler | `mise.toml` pins the compiler; `toolchain()` instances exist only for toolchain families that target kinds define | Runs the compiler found on `PATH`; whether it honors the `MODULE.bazel` pin was not checked |
| Visibility | `//visibility:public`, package groups | `public`, `private`, `package:`, `subtree:`, exact targets; `//visibility:public` and `//visibility:private` are accepted. Not compared | Not compared |
| Testing a library's crate | `rust_test(crate = ":lib")` | `rust_test(crate = "./lib")` compiles the library's sources, flags and dependencies as a test. Checked in Struo, not compared with Bazel | Not compared |
| C header paths | Includes by workspace path, `include_prefix`, `strip_include_prefix`, `textual_hdrs` | The same attributes on `c_library`. Checked in Struo, not compared with Bazel | Not compared |
| Package defaults | `package(default_visibility = ...)` | The same call, before the first target; other `package()` arguments are not supported. Checked in Struo, not compared with Bazel | Not compared |
| `native` in macros | `native.glob`, `native.existing_rules()`, `native.cc_library` | `native.glob`, `package_name`, `repository_name`, `existing_rules`, `existing_rule`, and `native.<kind>` for every kind. Checked in Struo, not compared with Bazel | Not compared |
| `depset` and `glob` options | `depset(direct, transitive, order)`, `glob(exclude_directories, allow_empty)` | The same, with `.to_list()` before a depset reaches a target. Checked in Struo, not compared with Bazel | Not compared |
| External dependencies | `bazel_dep`, module extensions, repository rules | The native ecosystem's lockfile, such as `Cargo.lock`. No Bazel module registry | `MODULE.bazel` with built-in rule sets. Fetching third-party modules was not compared |
| Platforms and constraints | `platform()`, `--platforms`, `target_compatible_with` | `platform(name, os, arch, tokens, flags)` applied with `--config platform=<name>`, refined by later `--config` values; no constraint hierarchy or platform inheritance. Checked in Struo, not compared with Bazel | Not compared |
| Target compatibility | `target_compatible_with`, `@platforms//:incompatible` | `target_compatible_with` on every target, with `select()` and the `incompatible` token; incompatible targets and their dependents are skipped when Struo picks targets and fail when named. Checked in Struo, not compared with Bazel | Not compared |
| Condition sets | `config_setting(flag_values, constraint_values, values)` | `config_setting(name, match_all = [...])` over tokens; a match wins over the tokens it combines. Checked in Struo, not compared with Bazel | Not compared |
| `genrule` | Built in | `genrule` with `$(location)`, `$(locations)`, `$(execpath)`, `$<`, `$@`, `$(SRCS)`, `$(OUTS)`, `$(RULEDIR)`, `$(@D)` and `$$`; `tools` built for the target configuration. Checked in Struo, not compared with Bazel | Supported, not compared here |
| Target outputs as sources | `srcs = [":gen"]` | `srcs = ["./gen"]` on `c_library`, `genrule`, `filegroup` and kinds with a `srcs` role; the Rust kinds reject it. Checked in Struo, not compared with Bazel | Not compared |
| `filegroup`, `alias`, `test_suite` | Built in | Built-in kinds of the same names. Checked in Struo, not compared with Bazel | Not compared |
| User-defined build settings | Skylib `bool_flag`, `string_flag`, `int_flag`, `--//pkg:flag=value` | The same functions in the root `struo.star`, set with `--config <flag>=<value>` and checked against type and `values`; each adds the token `<flag>=<value>`. Checked in Struo, not compared with Bazel | Not compared |
| Aspects, transitions | Built in | No equivalent | Not compared here |
| Query | `bazel query`, `cquery` | `struo query`, different syntax | `struo query` on generated `bz_` targets |
| Remote cache and execution | Remote Execution API | Struo providers, including a Remote Execution API service. Not compared | Not compared |

## Known gaps

These show up when a Bazel build moves to `struo.star`:

- **`rust_test(crate = ...)`** does not support libraries with a build script
  or Cargo-materialized sources, and the dependencies the test inherits from
  the library must be visible to the test's package, which rules_rust does not
  check.
- **C header layering.** Headers in `c_library` `srcs` are private, so a
  dependent cannot include them by file name, but any header stays reachable
  by its full workspace path. Bazel's layering check rejects that; Struo has
  no equivalent.
- **Generated sources in Rust.** The Rust kinds read crate sources while the
  graph loads, so `srcs = ["./gen"]` on a Rust target fails validation with
  `unsupported_source_target`. Generate Rust code with a `rust_build_script`
  instead.
- **`genrule` differences.** `tools` are built for the target configuration,
  not a separate host configuration; there is no `cmd_bash`, `cmd_ps`,
  `executable`, `stamp`, or Make variables beyond the ones listed above; and
  `glob()` does not match generated files by pattern, which Bazel's `glob()`
  does not either. `test_suite` lists its tests explicitly and does not
  select tests by `tags`.
- **Editing generated targets.** `struo edit apply` and the MCP edit tool
  rewrite targets declared directly in a `struo.star`, but not targets a
  macro declares; change the macro call instead.

The Bazel-files route selects a `.bazelrc` configuration on the workspace
seed instead of per invocation, and its parity with the steps above was
checked only on Linux.

## Run the comparison

The [comparison workspace](https://github.com/tuist/struo/tree/main/fixtures/bazel_parity)
in the Struo repository includes a script that runs all three columns. Run it
from that directory with Bazelisk and Struo on `PATH`:

```sh
./compare.sh
```

Each column builds from its own copy of the sources, so the Bazel and Struo
files never mix. Pass `bazel`, `struo-star`, or `zero-bazel` to run one
column.
