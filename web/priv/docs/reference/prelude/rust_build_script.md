# `rust_build_script`

Cargo build script compiled from its build-dependencies and run before the
crate it belongs to.

## Description

Compiles a package's `build_script` into a host executable and runs it. A
Rust target that names it under `build_script_deps` compiles with the
script's `OUT_DIR` and the `cargo:` directives it printed, instead of
compiling and running the script itself.

Cargo compiles a build script as soon as its build-dependencies are built,
and runs it once the build scripts of the dependencies that declare `links`
have run, without waiting for the package's other dependencies. Keeping the
script in its own target gives Struo the same ordering, so a chain of
packages with build scripts no longer runs those scripts one after another,
and each crate starts compiling as soon as its dependencies' metadata is
ready.

Targets lowered from Cargo get one `rust_build_script` target per target that
has a build script, named after it with a `-build-script` suffix. Its
attributes match the consuming target's shared Rust attributes, so the script
compiles and runs with the same features, edition, flags, and environment.

## Attributes

It takes the shared Rust attributes documented for
[`rust_library`](/reference/prelude/rust_library), plus the Cargo package
attributes of [`rust_crate`](/reference/prelude/rust_crate): `package_name`,
`version`, `source`, and `checksum`. `build_script` names the script to
compile and must match the consuming target's.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `build_deps` | `rust_crate`, `rust_proc_macro`, `rust_dependency_set`, `c_provider` | Dependencies compiled for the build script |
| `source_deps` | `cargo_source` | Content-pinned Cargo source producers retained as compile inputs |
| `acquisition_deps` | `cargo_source_set` | Locked Cargo sources acquired while dependency selection is still being solved |
| `links_deps` | `rust_build_script` | Build scripts of dependencies that declare `links`; each runs first, and its metadata reaches this script as `DEP_*` variables |

## Providers

The target emits `rust_build_script`.

## Capabilities

| Capability | Output groups |
| --- | --- |
| `build` | `build_script` |

## Outputs

| Output | Location |
| --- | --- |
| Build script executable | `.struo/out/<target>/build-script` |
| Build script `OUT_DIR` | `.struo/out/<target>/build` |
| Build script standard output | `.struo/out/<target>/build-script.stdout` |

## Example

```toml
[[target]]
name = "hello"
kind = "rust_library"
srcs = ["src/**/*.rs", "build.rs"]

[target.attrs]
crate_name = "hello"
build_script = "build.rs"

[target.dependencies]
build_script_deps = ["./hello-build-script"]

[[target]]
name = "hello-build-script"
kind = "rust_build_script"
srcs = ["src/**/*.rs", "build.rs"]

[target.attrs]
crate_name = "hello"
build_script = "build.rs"
```
