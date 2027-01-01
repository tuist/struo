# `rust_build_script`

A `rust_build_script` compiles a Cargo build script, usually `build.rs`, and runs it. The Rust
target it belongs to names it under `build_script_deps` and compiles with the script's `OUT_DIR`
and the `cargo:` lines it printed. Declare one when a script's own dependencies, or a chain of
scripts, slow a build down. Otherwise set `build_script` on the Rust target, which then runs the
script itself.

## Example

```starlark
rust_library(
    name = "hello",
    srcs = ["src/**/*.rs", "build.rs"],
    dependencies = {"build_script_deps": ["./hello-build-script"]},
    crate_name = "hello",
    build_script = "build.rs",
)

rust_build_script(
    name = "hello-build-script",
    srcs = ["src/**/*.rs", "build.rs"],
    crate_name = "hello",
    build_script = "build.rs",
)
```

Print the complete starter, with its source files:

```sh
struo query example rust_build_script rust-build-script-minimal
```

## Attributes

It takes the [attributes of `rust_crate`](/reference/prelude/rust_crate#attributes). Here
`package_name` and `version` are optional. `build_script` names the script, and must be the same
as in the target it belongs to. Give both targets the same features, edition, flags, and
environment.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `build_deps` | `rust_crate`, `rust_proc_macro`, `rust_dependency_set`, `c_provider` | Dependencies compiled for the build script |
| `source_deps` | `cargo_source` | Content-pinned Cargo source producers retained as compile inputs |
| `acquisition_deps` | `cargo_source_set` | Locked Cargo sources acquired while dependency selection is still being solved |
| `links_deps` | `rust_build_script` | Build scripts of dependencies that declare `links`; each runs first, and its metadata reaches this script as `DEP_*` variables |
| `artifact_tools` | `artifact` | Directories of tools for the script, such as a [`system_dependency`](/reference/prelude/system_dependency) |

Struo uses `source_deps` and `acquisition_deps` in a Cargo workspace. Don't write them.

## Providers and verbs

The target emits `rust_build_script`.

| Verb | Output groups |
| --- | --- |
| `build` | `build_script` |

## Outputs

| Output | Location |
| --- | --- |
| Build script executable | `.struo/out/<target>/build-script` |
| Build script `OUT_DIR` | `.struo/out/<target>/build` |
| Build script standard output | `.struo/out/<target>/build-script.stdout` |

## Why a separate target

Cargo compiles a build script as soon as the script's own dependencies are ready. It runs the
script once the scripts of dependencies with `links` have run, and doesn't wait for the
package's other dependencies. A target of its own gives Struo the same order, so the scripts of
a chain of packages don't run one after another, and each crate starts to compile as soon as the
metadata of its dependencies is ready.

[`cargo_workspace`](/reference/prelude/cargo_workspace) creates one for every target with a
build script, and adds `-build-script` to the name.
