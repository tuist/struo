# Rust targets

Cargo describes most Rust code, and [Struo reads it from there](/guide/graph/rust). Describe a target
yourself when Cargo doesn't, such as a Rust program that links a C library, or a crate without a
`Cargo.toml`. These targets can sit beside a Cargo project.

## Declare a library, binary, and test

Create these files. `struo.star` goes at the root of your repository:

```text
struo.star
apps/hello/
├── src/
│   ├── lib.rs
│   └── main.rs
└── tests/
    └── greeting_test.rs
```

Add this to `struo.star`:

```starlark
def hello():
    rust_library(
        name = "greeting",
        srcs = ["src/lib.rs"],
        edition = "2021",
    )

    rust_binary(
        name = "hello",
        srcs = ["src/main.rs"],
        deps = ["./greeting"],
        edition = "2021",
    )

    rust_test(
        name = "greeting_tests",
        srcs = ["tests/greeting_test.rs"],
        deps = ["./greeting"],
        crate_root = "tests/greeting_test.rs",
        edition = "2021",
    )

directory("apps/hello", hello)
```

The program and the test use the library as `greeting` in their code. The full
name of a target starts with its directory:

```sh
struo build apps/hello/hello
struo run apps/hello/hello
struo test apps/hello/greeting_tests
```

The test command prints only whether the target passed. The number of tests is in
`.struo/out/apps/hello/greeting_tests/test/test_results.json`.

Name the target when you build. A plain `struo build` doesn't pick up targets like
these, and `struo build --all` builds every one of them.

[`rust_library`](/reference/prelude/rust_library),
[`rust_binary`](/reference/prelude/rust_binary), and
[`rust_test`](/reference/prelude/rust_test) list the settings, including compiler
flags, program arguments, environment variables, data files, and a
`build_script`.

## Use named dependency roles

A procedural macro and a C library are used differently from a Rust crate, so they
have their own lists:

```starlark
rust_binary(
    name = "hello",
    srcs = ["src/main.rs"],
    deps = ["./greeting"],
    dependencies = {
        "proc_macro_deps": ["./derive_greeting"],
        "link_deps": ["./native_support"],
    },
)
```

`proc_macro_deps` takes [`rust_proc_macro`](/reference/prelude/rust_proc_macro)
targets. `link_deps` takes C libraries, such as a
[`c_library`](/guide/graph/c).

## Use crates from targets you declare

Targets you declare can also use crates from crates.io. List the crates in
`Cargo.toml` as usual, and add a `cargo_dependencies` target:

```starlark
cargo_dependencies(name = "dependencies", srcs = ["Cargo.toml"])

rust_binary(
    name = "hello",
    srcs = ["src/main.rs"],
    deps = ["./dependencies"],
    crate_name = "hello",
    cargo_package = "hello",
    edition = "2021",
)
```

`cargo_package` names the package in `Cargo.toml` whose dependencies the target
uses. In a workspace, list every member's `Cargo.toml` in `srcs` too. Run
`struo lock` to [pin the crates](/guide/graph/rust#pin-crate-versions).

## Import a checked dependency snapshot

To build from crate sources kept in the repository, set `metadata_file` on
[`cargo_dependencies`](/reference/prelude/cargo_dependencies#import-a-checked-snapshot).
You have to refresh that file every time `Cargo.toml` or `Cargo.lock` changes, so
prefer `struo lock` when you can.

## Share a library between Apple and Android apps

[`rust_mobile_library`](/reference/prelude/rust_mobile_library) describes one Rust
library that apps for both systems can use:

```starlark
rust_mobile_library(
    name = "SharedRust",
    srcs = ["src/**/*.rs"],
    crate_name = "shared_rust",
    apple_target = "aarch64-apple-ios-sim",
    android_target = "aarch64-linux-android",
    android_abi = "arm64-v8a",
    android_api = 24,
)
```

List it in the `deps` of an [Apple](/guide/graph/apple) or
[Android](/guide/graph/android) target, and build the app. Building the library by
itself compiles nothing, because each app compiles only the version it needs.
`aarch64-apple-ios-sim` is for the iOS Simulator on a Mac with Apple silicon. Use
`aarch64-apple-ios` for a device. Android needs the [Native Development Kit](https://developer.android.com/ndk),
found through `ANDROID_NDK_HOME` or the `android_ndk` setting.

## Read next

- [Syntax](/guide/syntax): load shared functions and write your own target kind.
- [C and C++](/guide/graph/c): build the C library that a Rust program links.
