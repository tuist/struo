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
a Rust integration test and a unit test of the library's own crate, a custom
rule that writes a file, a macro that declares a library with its test, and a
`release` configuration that turns on a Rust feature. Smaller packages cover
typed flags and condition sets, `select()` on `srcs`, a platform with target
compatibility, generated C sources with private and prefixed headers, and a
macro that uses `native`, `depset` and `glob` options. The same sources carry
both a Bazel description and a Struo description:

| Role | Bazel | Struo |
| --- | --- | --- |
| Workspace root | `MODULE.bazel`, `.bazelrc`, root `BUILD.bazel` | Root `struo.star`, `mise.toml` |
| C library | `cc_library` | `c_library` |
| Rust library, binary, test | `rust_library`, `rust_binary`, `rust_test` from `rules_rust` | Built-in kinds of the same names |
| Custom rule | `rule()` in `defs.bzl` with `ctx.actions.write` | `target_kind()` in `stamp.star` with `write_path` |
| Macro | `rust_crate` in `macros.bzl` | `rust_crate` in `macros.star` |
| Release configuration | `config_setting` plus `build:release --define=mode=release` | `release` token in `select` |
| Typed flags | Skylib `string_flag`, `bool_flag`, `config_setting(flag_values)` | `string_flag`, `bool_flag`, `config_setting(match_all)` |
| Platform | `constraint_value`, `platform`, `target_compatible_with` | `platform`, `target_compatible_with` on tokens |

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

| Case | Bazel | Struo, `struo.star` | Struo, Bazel files |
| --- | --- | --- | --- |
| Custom rule output | `hello 0.1.0` | Same | Same |
| Run the binary | `Hello, world! The answer is 42 (debug).` | Same | Same |
| Run with `release` | `Hello, world! The answer is 42 (release).` | Same | Same |
| Integration test | Passed | Same | Same |
| Crate unit test in a `test_suite` | Passed | Same | The crate test passes; the suite loads as a target that cannot be tested |
| Flag defaults | `fast` | Same | Same |
| `mode=opt` on Linux | `opt-linux` | Same | Same |
| `mode=opt` and `lto` | `opt-linux lto` | Same | Same |
| `select()` on `srcs`, default | `base` | Same | Same |
| `select()` on `srcs` with a target, `mode=opt` and `lto` | `base opt lto` | Same | Same |
| Generated C source, private and prefixed headers | `combined 2142` | Same | Same |
| Macro using `native`, `depset` orders and `glob` options | Same line from each | Same | Same |
| Build everything on the host | Builds the Linux-only target, skips the musl ones | Same | Fails to load the package |
| Build for the `linux_musl` platform | Builds all three | Same | Not run |
| Name an incompatible target | Refused | Same | Not run |

The Bazel-files route takes flags such as `--//features/flags:mode=opt` on the
workspace seed with `native_flags`, not per run. Its `bazel` and `bazelisk`
on `PATH` fail when started, so it did not use the Bazel binary.

### Cases one tool refuses

Each of these small packages is installed on its own, because at least one
tool is expected to refuse it:

| Case | Bazel | Struo, `struo.star` | Struo, Bazel files | Meaning |
| --- | --- | --- | --- | --- |
| Depend on a target that is not visible | Refused | Refused | Built | Same in `struo.star`; the Bazel-files route does not check visibility |
| `glob(allow_empty = False)` that matches nothing | Refused | Refused | Refused | Same |
| Include a library's private header by path | Built | Refused | Built | Struo is stricter: only declared public headers are reachable |
| Rust library whose `srcs` names a generated file | Built | Refused | Built | Not supported in `struo.star` |
| `rust_test(crate = ...)` of a library with a build script | Built | Refused | Built | Not supported in `struo.star` |

Two limits were not run against Bazel because Struo has no way to express
them: aspects and configuration transitions, and triggers that name a typed
flag or a declared platform.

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
| Selecting files and flags | `select()` on `srcs`, `hdrs`, `copts`, `rustc_flags` | `select()` on `srcs`, `deps`, `c_library` headers and flags, and Rust `rustc_flags` and `linker_flags`; other attributes such as `rustc_env` and `data` stay non-configurable. Same result for `srcs`; the others were checked in Struo only | Same result for `srcs` |
| Adding selects | `[...] + select(...)`, `select(...) + select(...)`, also of strings | The same expressions, for lists and strings; each select picks its own branch. Same result | Same result |
| Tests | `bazel test` | `struo test`. Same result | `struo test`. Same result |
| Toolchain version | `rust.toolchain(versions = [...])` downloads that compiler | `mise.toml` pins the compiler; `toolchain()` instances exist only for toolchain families that target kinds define | Runs the compiler found on `PATH`; whether it honors the `MODULE.bazel` pin was not checked |
| Visibility | `//visibility:public`, package groups | `public`, `private`, `package:`, `subtree:`, exact targets; `//visibility:public` and `//visibility:private` are accepted. Building across the boundary fails. Same result | Not checked: the dependency builds |
| Testing a library's crate | `rust_test(crate = ":lib")` | `rust_test(crate = "./lib")` compiles the library's sources, flags and dependencies as a test. Same result; libraries with a build script are refused | Same result |
| C header paths | Includes by workspace path, `include_prefix`, `strip_include_prefix`, `textual_hdrs` | The same attributes on `c_library`. Same result, except that a private header is not reachable by path | Same result |
| Package defaults | `package(default_visibility = ...)` | The same call, before the first target; other `package()` arguments are not supported. Same result | Same result |
| `native` in macros | `native.glob`, `native.existing_rules()`, `native.cc_library` | `native.glob`, `package_name`, `repository_name`, `existing_rules`, `existing_rule`, and `native.<kind>` for every kind. Same result | Same result |
| `depset` and `glob` options | `depset(direct, transitive, order)`, `glob(exclude_directories, allow_empty)` | The same, with `.to_list()` before a depset reaches a target. Same result | Same result |
| External dependencies | `bazel_dep`, module extensions, repository rules | The native ecosystem's lockfile, such as `Cargo.lock`. No Bazel module registry | `MODULE.bazel` with built-in rule sets. Fetching third-party modules was not compared |
| Platforms and constraints | `platform()`, `--platforms`, `target_compatible_with` | `platform(name, os, arch, tokens, flags)` applied with `--config platform=<name>`, refined by later `--config` values; no constraint hierarchy or platform inheritance. Same result | Not compared: the package fails to load |
| Target compatibility | `target_compatible_with`, `@platforms//:incompatible` | `target_compatible_with` on every target, with `select()` and the `incompatible` token; incompatible targets and their dependents are skipped when Struo picks targets and fail when named. Same result | Incompatible targets stop the package from loading |
| Condition sets | `config_setting(flag_values, constraint_values, values)` | `config_setting(name, match_all = [...])` over tokens; a match wins over the tokens it combines. Same result | Same result |
| `genrule` | Built in | `genrule` with `$(location)`, `$(locations)`, `$(execpath)`, `$<`, `$@`, `$(SRCS)`, `$(OUTS)`, `$(RULEDIR)`, `$(@D)` and `$$`; `tools` built for the target configuration. Same result for `$@`, `$<` and `$(SRCS)`; the rest were checked in Struo only | Same result |
| Target outputs as sources | `srcs = [":gen"]` | `srcs = ["./gen"]` on `c_library`, `genrule`, `filegroup` and kinds with a `srcs` role, in `srcs` order; the Rust kinds reject it. Same result | Same result, Rust included |
| `filegroup`, `alias`, `test_suite` | Built in | Built-in kinds of the same names. Same result | Same result, except that `struo test` cannot run a `test_suite` |
| User-defined build settings | Skylib `bool_flag`, `string_flag`, `int_flag`, `--//pkg:flag=value` | The same functions in the root `struo.star`, set with `--config <flag>=<value>` and checked against type and `values`; each adds the token `<flag>=<value>`. Same result for `string_flag` and `bool_flag` | Same result, with the flags set on the workspace seed |
| Aspects, transitions | Built in | No equivalent | Supported by the engine, not compared here |
| Query | `bazel query`, `cquery` | `struo query`, different syntax | `struo query` on generated `bz_` targets |
| Remote cache and execution | Remote Execution API | Struo providers, including a Remote Execution API service. Not compared | Not compared |

## Known gaps

These show up when a Bazel build moves to `struo.star`:

- **Generated sources in Rust.** The Rust kinds read crate sources while the
  graph loads, so `srcs = ["./gen"]` on a Rust target fails validation with
  `unsupported_source_target`. Generate Rust code with a `rust_build_script`
  instead.
- **`rust_test(crate = ...)`** does not support libraries with a build script
  or Cargo-materialized sources, and the dependencies the test inherits from
  the library must be visible to the test's package, which rules_rust does not
  check.
- **Aspects and configuration transitions** have no equivalent.
- **Triggers** take an explicit OS, architecture, and tokens; they cannot name
  a typed flag or a declared `platform`.
- **Private headers.** A dependent cannot include another library's private
  header by path, which Bazel allows with `cc_library`.
- **`genrule` differences.** `tools` are built for the target configuration,
  not a separate host configuration; there is no `cmd_bash`, `cmd_ps`,
  `executable`, `stamp`, or Make variables beyond the ones listed above; and
  `glob()` does not match generated files by pattern, which Bazel's `glob()`
  does not either. `test_suite` lists its tests explicitly and does not
  select tests by `tags`.
- **Editing generated targets.** `struo edit apply` and the MCP edit tool
  rewrite targets declared directly in a `struo.star`, but not targets a
  macro declares; change the macro call instead.

The Bazel-files route has gaps of its own: it selects `.bazelrc`
configurations and flags on the workspace seed instead of per run, does not
check visibility, cannot run a `test_suite` with `struo test`, and fails to
load a package whose targets are incompatible with the host. Its parity was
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
column. The script ends with a table that marks each result `same` or
`differs` from Bazel's. The platform cases assume a Linux x86-64 host.
