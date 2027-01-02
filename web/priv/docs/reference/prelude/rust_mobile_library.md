# `rust_mobile_library`

A `rust_mobile_library` is one Rust library for both Apple and Android apps. Declare one for the
Rust code your apps share, and list it in their `deps`. Each app compiles only the variant it
needs, so an Android build needs no Apple Rust target, and an Apple build needs no Android
linker.

## Example

```starlark
rust_mobile_library(
    name = "SharedRust",
    deps = ["./SharedCore"],
    srcs = ["shared/src/**/*.rs"],
    crate_name = "shared",
    crate_root = "shared/src/lib.rs",
    edition = "2021",
    apple_target = "aarch64-apple-ios-sim",
    android_target = "aarch64-linux-android",
    android_abi = "arm64-v8a",
    android_api = 24,
)

rust_mobile_library(
    name = "SharedCore",
    srcs = ["core/src/**/*.rs"],
    crate_name = "shared_core",
    crate_root = "core/src/lib.rs",
    apple_target = "aarch64-apple-ios-sim",
    android_target = "aarch64-linux-android",
    android_abi = "arm64-v8a",
)
```

An Apple or Android app that lists `SharedRust` also gets `SharedCore`.

Print the complete starter, with its source files:

```sh
struo query example rust_mobile_library rust-native-mobile-library
```

A second starter has an iOS and an Android app that share Rust, Swift, and Kotlin code:

```sh
struo query example rust_mobile_library native-mobile-shared-code-e2e
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `crate_name` | string | no | target name | Rust crate name passed to `rustc`; `-` and `.` are rewritten as `_` when omitted |
| `crate_root` | string | no | `src/lib.rs` | Package-relative library root |
| `edition` | string | no | `2021` | Rust edition passed to `rustc` |
| `features` | list&lt;string&gt; | no | `[]` | Cargo feature names passed as `--cfg=feature=...` flags |
| `crate_features` | list&lt;string&gt; | no | `[]` | Bazel-compatible alias for `features` |
| `apple_target` | string | yes |  | Rust target triple for the Apple static library compile, such as `aarch64-apple-ios` for a device or `aarch64-apple-ios-sim` for the simulator |
| `android_target` | string | yes |  | Rust target triple for the Android shared library compile |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables for `rustc`, matching Buck2's `env` attribute |
| `rustc_env` | map&lt;string, string&gt; | no | `{}` | Bazel-compatible `rustc` environment variables |
| `rustc_env_files` | list&lt;string&gt; | no | `[]` | Files with `NAME=value` entries merged into the rustc environment before `env` and `rustc_env` |
| `rustc_flags` | list&lt;string&gt; | no | `[]` | Additional `rustc` flags appended after Struo-managed flags |
| `cap_lints` | string | no | empty | Optional `rustc` lint cap passed as `--cap-lints`; generated Cargo dependencies use `allow` |
| `linker_flags` | list&lt;string&gt; | no | `[]` | Additional linker flags passed as `-C link-arg=...` |
| `native_linkopts` | list&lt;string&gt; | no | `[]` | Linker flags propagated to Apple app or framework targets |
| `exported_linker_flags` | list&lt;string&gt; | no | `[]` | Buck-compatible alias for native linker flags propagated to downstream native consumers |
| `exported_post_linker_flags` | list&lt;string&gt; | no | `[]` | Buck-compatible propagated linker flags appended after normal exported linker flags |
| `linker_script` | string | no | empty | Package-relative linker script passed to each platform linker and included in compile action inputs |
| `android_abi` | string | no | inferred | Android [Application Binary Interface](https://developer.android.com/ndk/guides/abis) directory for the Android shared library output, such as `arm64-v8a` |
| `android_api` | int | no | `23` | Android platform level used to select the Android Native Development Kit clang wrapper |
| `android_ndk` | string | no | `ANDROID_NDK_HOME` | Android Native Development Kit root used to find clang wrapper linkers |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data file globs propagated through each materialized platform provider |
| `compile_data` | list&lt;string&gt; | no | `[]` | Bazel-compatible compile-time data file globs included in each platform rustc action input set |
| `build_script` | string | no | empty | Package-relative Cargo build script path run before each platform compile |
| `build_script_tools` | list&lt;string&gt; | no | `[]` | Host tool names the build script invokes; each is resolved on the search path during graph loading |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `rust_mobile_crate` | Rust mobile crate dependencies compiled recursively for the same Apple or Android target as the consumer |

## Providers and verbs

The target emits `rust_mobile_crate`, `native_linkable`, `apple_linkable`, and
`android_native_library`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

`struo build` on this target compiles nothing. The app that uses it does.

## Provider Record

| Field | Type | Meaning |
| --- | --- | --- |
| `label_id` | string | Original target label id |
| `mobile_deps` | list&lt;record&gt; | Deferred Rust mobile dependency providers materialized for the requesting platform |
| `transitive_sources` | list&lt;string&gt; | Rust sources from this target and its mobile crate dependencies |
| `transitive_data` | list&lt;string&gt; | Runtime data propagated from this target and its mobile crate dependencies |

Apple consumers materialize `archive`, `staticlib`, `transitive_archives`, and
`transitive_linkopts` while collecting their link inputs. Android consumers materialize
`android_abi`, `dylib`, `android_native_libraries`, and `transitive_android_native_libraries`
while collecting native libraries.

## Outputs

| Output | Location |
| --- | --- |
| Apple static library | `.struo/out/<consumer>/rust-mobile/<target>/apple/lib<crate_name>.a` or `.lib` |
| Android shared library | `.struo/out/<consumer>/rust-mobile/<target>/android/lib<crate_name>.so` |

## How apps use it

An Apple app compiles it as a `staticlib` and an Android app as a `cdylib`, together with every
`rust_mobile_library` it depends on. Another `rust_mobile_library` can depend on it, but a
[`rust_library`](/reference/prelude/rust_library) cannot, because there is no single compiled
library to use.
