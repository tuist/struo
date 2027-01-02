# `rust_crate`

A `rust_crate` compiles one third-party Cargo package into a library that other Rust targets
use. [`cargo_workspace`](/reference/prelude/cargo_workspace) and
[`cargo_dependencies`](/reference/prelude/cargo_dependencies) create one for each package in
`Cargo.lock`. Declare one yourself only for a package whose source is in your repository and
that Cargo does not resolve.

## Example

```starlark
rust_crate(
    name = "itoa-1.0.14",
    srcs = ["vendor/itoa-1.0.14/src/**/*.rs"],
    checksum = "d75a2a4b1b190afb6f5425f10f6a8f959d2ea0b9c2b1d79553551850539e4674",
    crate_name = "itoa",
    crate_root = "vendor/itoa-1.0.14/src/lib.rs",
    edition = "2021",
    package_name = "itoa",
    source = "registry+https://github.com/rust-lang/crates.io-index",
    version = "1.0.14",
)
```

Print the complete starter, with its source files:

```sh
struo query example rust_crate rust-crate-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package_name` | string | yes |  | Original Cargo package name |
| `version` | string | yes |  | Resolved Cargo package version |
| `crate_name` | string | no | target name | Rust crate name passed to `rustc`; `-` and `.` are rewritten as `_` when omitted |
| `crate_root` | string | no | `src/lib.rs` | Package-relative library root |
| `edition` | string | no | `2021` | Rust edition passed to `rustc` |
| `features` | list&lt;string&gt; | no | `[]` | Cargo feature names passed as `--cfg=feature=...` flags |
| `crate_features` | list&lt;string&gt; | no | `[]` | Bazel-compatible alias for `features` |
| `target` | string | no | host target | Rust target triple passed to `rustc --target` |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables for rustc, matching Buck2's `env` attribute |
| `rustc_env` | map&lt;string, string&gt; | no | `{}` | Bazel-compatible rustc environment variables |
| `rustc_env_files` | list&lt;string&gt; | no | `[]` | Files with `NAME=value` entries merged into the rustc environment before `env` and `rustc_env` |
| `rustc_flags` | list&lt;string&gt; | no | `[]` | Additional `rustc` flags appended after Struo-managed flags |
| `codegen_backend` | string | no | `llvm` | `llvm`, installed `forge`, or an absolute or package-relative plugin path; see [backend selection](/guide/graph/rust/incremental#choose-a-codegen-backend) |
| `frontend_threads` | int | no | `1` | Threads rustc uses to parse, check and analyze one crate. Values above 1 shorten cold builds of large crates and use more CPU time in total |
| `coverage` | bool | no | `false` | Compile with LLVM source coverage and retain unused instrumented functions |
| `cap_lints` | string | no | empty | Optional rustc lint cap passed as `--cap-lints`; generated Cargo dependencies use `allow` |
| `linker` | string | no | empty | Optional linker path passed as `-C linker=...`; defaults to `cc` for host Unix binary-like targets and to the Android NDK clang wrapper for Android targets when available |
| `linker_flags` | list&lt;string&gt; | no | `[]` | Additional linker flags passed as `-C link-arg=...` |
| `native_linkopts` | list&lt;string&gt; | no | `[]` | Shared Rust compatibility attribute for native-producing Rust target kinds |
| `exported_linker_flags` | list&lt;string&gt; | no | `[]` | Buck-compatible alias for native linker flags propagated to downstream native consumers |
| `exported_post_linker_flags` | list&lt;string&gt; | no | `[]` | Buck-compatible propagated linker flags appended after normal exported linker flags |
| `linker_script` | string | no | empty | Package-relative linker script passed to the linker and included in the compile action inputs |
| `android_abi` | string | no | inferred | Android ABI directory for dynamic library outputs, such as `arm64-v8a` |
| `android_api` | int | no | `23` | Android API level used to select the NDK clang wrapper for Android targets |
| `android_ndk` | string | no | `ANDROID_NDK_HOME` | Android NDK root used to find clang wrapper linkers |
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
| `source` | string | no |  | Cargo source identifier |
| `checksum` | string | no |  | Cargo.lock checksum for registry packages |

Struo also declares `default_deps`, `doc_deps`, `doc_env`, `doc_link_style`, `doc_linker_flags`,
`doc_named_deps`, `link_style`, `mapped_srcs`, `rpath`, `runtime_dependency_handling`, and
`rustdoc_flags`, which other tools have, but does not support them: a non-empty value stops the
build. `link_deps` and `proc_macro_deps` are dependency roles. Write them as keys of
`dependencies`, not as attributes.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `rust_crate`, `rust_proc_macro`, `rust_dependency_set`, `c_provider` | Resolved Cargo package dependencies and C providers propagated to final link actions |
| `build_deps` | `rust_crate`, `rust_proc_macro`, `rust_dependency_set`, `c_provider` | Dependencies compiled for this package's Cargo build script |
| `build_script_deps` | `rust_build_script` | At most one target that compiles and runs this target's `build_script` without waiting for its normal dependencies; this target compiles with the script's output |
| `srcs` | `files` | Targets named in `srcs`, such as a `genrule`, whose files are compiled with the crate at their source tree paths. `crate_root` may name one of them |
| `proc_macro_deps` | `rust_proc_macro` | Procedural macros compiled for the execution host and passed to `rustc` through `--extern` |
| `link_deps` | `c_provider` | Native libraries and linker options propagated to final link actions |

In a Cargo workspace, Struo also uses the roles `source_deps`, `resolution_deps`,
`readiness_deps`, and `acquisition_deps` to order downloads and compilation. Don't write them.

## Providers and verbs

The target emits `rust_crate`.

| Verb | Output groups |
| --- | --- |
| `build` | `rlib` |

## Outputs

| Output | Location |
| --- | --- |
| Rust library | `.struo/out/<target>/lib<crate_name>-<metadata>.rlib` |

## Sources

- [Cargo metadata](https://doc.rust-lang.org/stable/cargo/commands/cargo-metadata.html) defines
  the package targets, dependency kinds, features, and source metadata used for generated
  `rust_crate` targets.
- [The Cargo lockfile](https://doc.rust-lang.org/cargo/reference/lockfile.html) defines the
  resolved package versions and checksums attached to those targets.
- [Bazel rules for Rust, Crate Universe](https://bazelbuild.github.io/rules_rust/crate_universe_bzlmod.html)
  documents the upstream pattern of generating one build target per resolved crate while keeping
  dependency roles explicit.
- [Cargo build scripts](https://doc.rust-lang.org/cargo/reference/build-scripts.html) defines
  build dependencies and the directives consumed from build-script output.
