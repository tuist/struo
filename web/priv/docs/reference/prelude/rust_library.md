# `rust_library`

Rust library compiled with `rustc`.

## Description

Compiles a first-party Rust library target. Direct Rust deps are passed
through `--extern`; transitive rlibs are exposed as dependency search
paths for downstream Rust targets. The default output is an rlib. Final
artifact targets may set `crate_type` to `staticlib`, `cdylib`, or
`dylib`. Static libraries expose Apple linkable provider fields, and
Android dynamic libraries expose Android application package
native-library provider fields. Use
[`rust_mobile_library`](/reference/prelude/rust_mobile_library) when one
Rust target should emit both the Apple and Android native outputs.
Use [`rust_test`](/reference/prelude/rust_test) when a Rust crate should run
tests through Struo.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `crate_name` | string | no | target name | Rust crate name passed to `rustc`; `-` and `.` are rewritten as `_` when omitted |
| `crate_root` | string | no | `src/lib.rs` | Package-relative library root |
| `edition` | string | no | `2021` | Rust edition passed to `rustc` |
| `features` | list&lt;string&gt; | no | `[]` | Cargo feature names lowered to `--cfg=feature=...` flags |
| `crate_features` | list&lt;string&gt; | no | `[]` | Bazel-compatible alias for `features` |
| `target` | string | no | host target | Rust target triple passed to `rustc --target` |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables for rustc, matching Buck2's `env` attribute |
| `rustc_env` | map&lt;string, string&gt; | no | `{}` | Bazel-compatible rustc environment variables |
| `rustc_env_files` | list&lt;string&gt; | no | `[]` | Files with `NAME=value` entries merged into the rustc environment before `env` and `rustc_env` |
| `rustc_flags` | list&lt;string&gt; | no | `[]` | Additional `rustc` flags appended after Struo-managed flags |
| `codegen_backend` | string | no | `llvm` | `llvm`, installed `forge`, or an absolute or package-relative plugin path; see [backend selection](/guide/graph/rust/#choose-a-codegen-backend) |
| `frontend_threads` | int | no | `1` | Threads rustc uses to parse, check and analyze one crate. Values above 1 shorten cold builds of large crates and use more CPU time in total |
| `coverage` | bool | no | `false` | Compile with LLVM source coverage and retain unused instrumented functions |
| `cap_lints` | string | no | empty | Optional rustc lint cap passed as `--cap-lints`; generated Cargo dependencies use `allow` |
| `linker` | string | no | empty | Optional linker path passed as `-C linker=...`; defaults to `cc` for host Unix binary-like targets and to the Android Native Development Kit clang wrapper for Android targets when available |
| `linker_flags` | list&lt;string&gt; | no | `[]` | Additional linker flags lowered to `-C link-arg=...` |
| `native_linkopts` | list&lt;string&gt; | no | `[]` | Linker flags propagated to native consumers such as Apple app or framework targets |
| `exported_linker_flags` | list&lt;string&gt; | no | `[]` | Buck-compatible alias for native linker flags propagated to downstream native consumers |
| `exported_post_linker_flags` | list&lt;string&gt; | no | `[]` | Buck-compatible propagated linker flags appended after normal exported linker flags |
| `linker_script` | string | no | empty | Package-relative linker script passed to the linker and included in the compile action inputs |
| `android_abi` | string | no | inferred | Android [Application Binary Interface](https://developer.android.com/ndk/guides/abis) directory for `cdylib` or `dylib` outputs, such as `arm64-v8a` |
| `android_api` | int | no | `23` | Android platform level used to select the Android Native Development Kit clang wrapper for Android targets |
| `android_ndk` | string | no | `ANDROID_NDK_HOME` | Android Native Development Kit root used to find clang wrapper linkers |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data file globs propagated to downstream Rust binaries and tests |
| `compile_data` | list&lt;string&gt; | no | `[]` | Bazel-compatible compile-time data file globs included in the rustc action inputs |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Package-relative globs removed from `srcs`, `compile_data`, and build-script inputs; changed paths that match one do not select this target's tests, and select no tests when no other target claims them |
| `build_script_data` | list&lt;string&gt; | no | `[]` | Package-relative globs of files outside `srcs` that the build script reads; a change reruns it and selects this target's tests |
| `build_script_jobs` | int | no | `4` | `NUM_JOBS` passed to a build script that depends on `cc`, `cmake`, or `autotools`, reserved as CPU slots for its run; other build scripts get one |
| `crate_aliases` | map&lt;string, string&gt; | no | `{}` | Map dependency label, package name, or crate name to the local extern crate name |
| `aliases` | map&lt;string, string&gt; | no | `{}` | Bazel-compatible alias map from dependency label or crate name to local extern crate name |
| `named_deps` | map&lt;string, string&gt; | no | `{}` | Buck-compatible alias map from local extern crate name to dependency label or crate name |
| `cargo_package` | string | no | empty | Cargo package name used to select direct external deps from a `cargo_dependencies` dependency set, and to inherit that package's Cargo compile environment, such as `CARGO_PKG_NAME`, `CARGO_PKG_VERSION`, and `CARGO_MANIFEST_DIR`, below the target's own `rustc_env`. Defaults to `CARGO_PKG_NAME` when present |
| `build_script` | string | no | empty | Package-relative Cargo build script path run before `rustc`; common `cargo:rustc-*` stdout directives are consumed, dependency `cargo:rustc-link-search` outputs are replayed downstream, and direct dependency `links` metadata is consumed |
| `build_script_tools` | list&lt;string&gt; | no | `[]` | Host tool names the build script invokes; each is resolved on the search path during graph loading |
| `cargo_config_env` | map&lt;string, string&gt; | no | `{}` | Environment declared by Cargo configuration, applied below `env` and `rustc_env` |
| `crate_type` | string | no | `rlib` | Rust crate type for the output |
| `llvm_ir_mode` | string | no | empty | Optional LLVM IR orchestration mode: `thin_lto` emits raw Rust bitcode, optionally shards it, and pre-links ThinLTO bitcode for [`llvm_binary`](/reference/prelude/llvm_binary); `partitioned` compiles shards directly to native objects |
| `llvm_ir_partitions` | int | no | `1` | Deterministic LLVM IR shards when `llvm_ir_mode` is set |
| `llvm_opt_level` | string | no | `3` | LLVM optimization level (`0`, `1`, `2`, `3`, `s`, or `z`) when `llvm_ir_mode` is enabled |
| `llvm_bin_dir` | string | no | empty | Optional directory containing matching `clang` and `llvm-ar` executables for `llvm_ir_mode` |
| `clang` | string | no | `clang` on PATH | Override `clang` path for `llvm_ir_mode` |
| `archiver` | string | no | `llvm-ar` or `ar` on PATH | Archiver path when `llvm_ir_mode` is enabled |
| `python` | string | no | `python3` on PATH | Path to Python 3 used by the IR partitioner when `llvm_ir_partitions > 1` |

Accepted but unsupported attributes: `default_deps`, `doc_deps`, `doc_env`, `doc_link_style`,
`doc_linker_flags`, `doc_named_deps`, `link_deps`, `link_style`,
`mapped_srcs`, `proc_macro_deps`, `rpath`, `runtime_dependency_handling`,
and `rustdoc_flags`. Passing a non-empty value fails validation.
Use `link_deps` and `proc_macro_deps` as keys in `dependencies`, not as
top-level attributes.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `rust_crate`, `rust_proc_macro`, `rust_dependency_set`, `c_provider` | Rust crate dependencies consumed through `--extern`; C provider libraries and linker options are propagated to final Rust and native consumers |
| `proc_macro_deps` | `rust_proc_macro` | Procedural macros compiled for the execution host and passed to `rustc` through `--extern` |
| `link_deps` | `c_provider` | Native libraries and linker options consumed by final Rust artifacts |
| `build_script_deps` | `rust_build_script` | At most one target that compiles and runs this target's `build_script` without waiting for its normal dependencies; this target compiles with the script's output |
| `srcs` | `files` | Targets named in `srcs`, such as a `genrule`, whose files are compiled with the crate at their source tree paths. `crate_root` may name one of them |

## Providers

The target emits `rust_crate`, `native_linkable`, `apple_linkable`, and
`android_native_library`. Native provider fields are populated only when
the selected `crate_type` produces a native artifact that the consumer can
use. With `llvm_ir_mode` set, the target also emits `llvm_ir_provider`, which
Zig targets accept as a dependency.

## Provider Record

| Field | Type | Meaning |
| --- | --- | --- |
| `rlib` | string | Rlib output when `crate_type = "rlib"` |
| `staticlib` | string | Static library output when `crate_type = "staticlib"` |
| `dylib` | string | Dynamic library output when `crate_type = "cdylib"` or `"dylib"` |
| `archive` | string | Apple-linkable archive path for `staticlib` outputs |
| `transitive_archives` | list&lt;string&gt; | Archives consumed by Apple link targets |
| `transitive_linkopts` | list&lt;string&gt; | Native linker flags propagated to Apple link targets |
| `transitive_native_link_inputs` | list&lt;string&gt; | Static and dynamic C provider libraries propagated through Rust crate dependencies |
| `transitive_native_linkopts` | list&lt;string&gt; | C provider and Rust native linker options propagated through Rust crate dependencies |
| `transitive_data` | list&lt;string&gt; | Runtime data from this crate and dependency crates |
| `android_abi` | string | Android [Application Binary Interface](https://developer.android.com/ndk/guides/abis) for dynamic library outputs |
| `android_native_libraries` | list&lt;record&gt; | Direct Android native libraries with `abi` and `path` fields |
| `transitive_android_native_libraries` | list&lt;record&gt; | Direct and dependency Android native libraries packaged into Android applications |

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `library` |

## Outputs

| Output | Location |
| --- | --- |
| Rust library | `.struo/out/<target>/lib<crate_name>-<metadata>.rlib` |
| Static library | `.struo/out/<target>/lib<crate_name>.a` or `.lib` |
| Dynamic library | `.struo/out/<target>/lib<crate_name>.dylib` or `.so`, `<crate_name>.dll` on Windows, and `<crate_name>.wasm` on WebAssembly targets |

## Example

```starlark
rust_library(
    name = "hello",
    srcs = ["src/**/*.rs"],
    crate_name = "hello",
    edition = "2021",
)
```

For mobile shared code that needs both Apple and Android artifacts from
one label, use [`rust_mobile_library`](/reference/prelude/rust_mobile_library).
