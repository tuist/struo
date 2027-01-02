# `cargo_dependencies`

A `cargo_dependencies` target resolves the external crates of a Cargo workspace for Rust targets
that you declare yourself, without running Cargo. To have Struo create the targets of your own
packages too, use [`cargo_workspace`](/reference/prelude/cargo_workspace).

## Example

```starlark
cargo_dependencies(name = "dependencies", srcs = ["Cargo.toml"])

rust_binary(
    name = "hello",
    srcs = ["src/main.rs"],
    deps = ["dependencies"],
    crate_name = "hello",
    cargo_package = "hello",
    edition = "2021",
)
```

Run `struo lock` once to pin the crates, then `struo build hello`.

Print a complete starter, with its source files:

```sh
struo query example cargo_dependencies cargo-path-dependencies
struo query example cargo_dependencies cargo-dependencies-with-crate
```

List `Cargo.toml`, the manifest of every workspace member, and `.cargo/config.toml` if you have
one in `srcs`, or in `resolver_inputs` when `srcs` holds large files.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `Cargo.toml` | Package-relative Cargo manifest path |
| `lockfile` | string | no | `Cargo.lock` | Package-relative Cargo lockfile path, read when the workspace has no pins under `struo.lock` |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Manifests and configuration files to read |
| `metadata_file` | string | no |  | Saved output of `cargo metadata`. See [import a checked snapshot](#import-a-checked-snapshot) |
| `host_metadata_file` | string | no |  | The same for the computer that builds. Required when `metadata_file` is combined with an explicit `target` |
| `vendor_dir` | string | no |  | Package-relative directory containing vendored crate sources, `third_party/rust/vendor` when only `metadata_file` is set. External packages then require `metadata_file`; omit both so Struo resolves and downloads them |
| `build_script_sources` | map&lt;string, map&lt;string, string&gt;&gt; | no | `{}` | External consumer selector to sibling destination to locked package source file; see [sibling sources](/guide/graph/rust/build-scripts#build-scripts-that-read-sibling-packages) |
| `packages` | list&lt;string&gt; | no | `[]` | Optional package names to expose from this dependency set. Defaults to all resolved external packages |
| `features` | list&lt;string&gt; | no | `[]` | Cargo workspace features to enable |
| `all_features` | bool | no | `false` | Enable all Cargo workspace features |
| `no_default_features` | bool | no | `false` | Disable default Cargo workspace features |
| `target` | string | no | host target | Destination Rust target triple |
| `dep_rustc_flags` | list&lt;string&gt; | no | `[]` | Additional rustc flags applied to resolved crate builds. Procedural macro and host-tool crates do not take the panic strategy, optimization level, codegen units or link-time optimization from them, so they keep the compiler's unwind strategy and compile quickly |
| `codegen_backend` | string | no | `llvm` | Backend for generated product crates: `llvm`, installed `forge`, or a plugin path relative to this seed or absolute; host tools keep LLVM; see [backend selection](/guide/graph/rust/incremental#choose-a-codegen-backend) |
| `frontend_threads` | int | no | `1` | Threads rustc uses to parse, check and analyze one crate. Values above 1 shorten cold builds of large crates and use more CPU time in total |
| `codegen_backend_overrides` | map&lt;string, string&gt; | no | `{}` | Package name or `name@version` to backend overrides; version-specific entries take precedence |
| `build_script_jobs` | int | no | `4` | `NUM_JOBS` for package build scripts that depend on `cc`, `cmake`, or `autotools`, reserved as CPU slots for their runs; other build scripts get one |
| `build_script_tools` | list&lt;string&gt; | no | `cmake`, `nasm`, `perl`, `pkg-config`, `protoc`, `python3` | Host tool names package build scripts may invoke; each is resolved on the search path during graph loading |
| `_cargo_resolved` | bool | set by Struo | `false` | Whether the crates have become targets |
| `_cargo_workspace_deps` | map&lt;string, list&lt;string&gt;&gt; | set by Struo | `{}` | Targets of the dependencies of each workspace package |
| `_cargo_workspace_dev_deps` | map&lt;string, list&lt;string&gt;&gt; | set by Struo | `{}` | Targets of its dev-dependencies, without those that are also normal dependencies. Only `rust_test` targets link them |
| `_cargo_workspace_build_deps` | map&lt;string, list&lt;string&gt;&gt; | set by Struo | `{}` | Targets of its build-dependencies. Only targets with a `build_script` use them |
| `_cargo_workspace_dep_aliases` | map&lt;string, map&lt;string, string&gt;&gt; | set by Struo | `{}` | Renamed dependencies, by workspace package and target |
| `_cargo_workspace_dev_dep_aliases` | map&lt;string, map&lt;string, string&gt;&gt; | set by Struo | `{}` | Renamed dev-dependencies |
| `_cargo_workspace_build_dep_aliases` | map&lt;string, map&lt;string, string&gt;&gt; | set by Struo | `{}` | Renamed build-dependencies |
| `_cargo_workspace_package_env` | map&lt;string, map&lt;string, string&gt;&gt; | set by Struo | `{}` | Variables Cargo sets when it compiles each workspace package, such as `CARGO_PKG_NAME`, `CARGO_PKG_VERSION`, and a workspace-relative `CARGO_MANIFEST_DIR`. Targets that set `cargo_package` inherit it below their own `rustc_env` |

Don't set the attributes that start with an underscore.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `rust_crate`, `rust_proc_macro`, `rust_dependency_set` | Set by Struo to the crates, directly or as one [`cargo_dependency_set`](/reference/prelude/cargo_dependency_set) |

## Providers

The target emits `rust_dependency_set`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | none |

## How crates are resolved

Struo reads the manifests and follows the versions that
[`struo lock`](/guide/graph/rust#pin-crate-versions) pinned. Without pins it follows a declared
`Cargo.lock`, and without either it selects versions during the build.

Each crate becomes a `rust_crate` or `rust_proc_macro` target of its own, so crates that don't
need each other compile at the same time. The `cargo_dependencies` target compiles nothing. It
hands the results to the targets that depend on it. Crates that only a Cargo build script
needs are in the `build_deps` role.

A Rust target says which Cargo package it belongs to with `cargo_package` or with
`CARGO_PKG_NAME` in `rustc_env`, and then sees only the external crates that this package
declares. A `rust_test` also gets the package's dev-dependencies. A target with a
`build_script` gets its build-dependencies in that script.

Each generated package is compiled with Cargo's `dev` profile from the root
manifest and Cargo configuration, including `build-override`,
`[profile.dev.package."*"]`, and per-package overrides, as
[`cargo_workspace`](/reference/prelude/cargo_workspace) describes.

The sources of a crate are its complete directory, so files that the code reads with
`include_str!` and similar macros count too.

When `target` is set, the names of the crate targets contain it, so you can build for your own computer
and for another platform in one package.

## Import a checked snapshot

To build from vendored sources without choosing versions, save the output of `cargo metadata` and name it
in `metadata_file`. Struo compares the snapshot with the other files in `resolver_inputs`, the features, the
target, and the platform of the compiler, and fails when one differs. Such a target has no pins under
`struo.lock`:

```starlark
cargo_dependencies(
    name = "cargo_dependencies",
    srcs = [
        "Cargo.toml",
        "Cargo.lock",
        ".cargo/config.toml",
        "cargo-metadata.json",
        "apps/*/Cargo.toml",
    ],
    manifest = "Cargo.toml",
    lockfile = "Cargo.lock",
    resolver_inputs = [
        "Cargo.toml",
        "Cargo.lock",
        ".cargo/config.toml",
        "cargo-metadata.json",
        "apps/*/Cargo.toml",
    ],
    metadata_file = "cargo-metadata.json",
    vendor_dir = "third_party/rust/vendor",
    packages = ["itoa"],
)

rust_binary(
    name = "hello",
    deps = ["cargo_dependencies"],
    srcs = ["src/**/*.rs"],
    crate_name = "hello",
    rustc_env = {
        "CARGO_MANIFEST_DIR": "apps/hello",
        "CARGO_PKG_NAME": "hello",
        "CARGO_PKG_VERSION": "0.0.0",
    },
)
```

`packages` limits which crates other targets can use. It doesn't change the versions or features that Cargo
chose, and the crates those need are still built.

Make a new snapshot, with the same features and target, whenever `Cargo.toml` or `Cargo.lock` changes. With
`target`, also set `host_metadata_file`, which procedural macros and build dependencies use.

Add a `struo_snapshot` object to the JSON in each file:

```json
{
  "struo_snapshot": {
    "inputs": {
      "Cargo.toml": "exact manifest text",
      "Cargo.lock": "exact lockfile text",
      ".cargo/config.toml": "exact Cargo configuration text",
      "apps/hello/Cargo.toml": "exact workspace member manifest text"
    },
    "selection": {
      "features": [],
      "all_features": false,
      "no_default_features": false,
      "target": "",
      "host": false,
      "host_triple": "x86_64-unknown-linux-gnu"
    }
  }
}
```

`inputs` needs the exact text of every file in `resolver_inputs`, except the two snapshots. `target` is the
value of the `target` attribute, or empty without one. `host` is `true` only in `host_metadata_file`.
`host_triple` is the platform that the Rust compiler reports, for a build for your own computer and in
`host_metadata_file`. In `metadata_file`, it is empty when `target` is set.

## Sources

- [Cargo metadata](https://doc.rust-lang.org/stable/cargo/commands/cargo-metadata.html)
  describes the format of the snapshot.
- [The Cargo lockfile](https://doc.rust-lang.org/cargo/reference/lockfile.html)
  holds the versions and checksums.
- [Bazel rules for Rust, Crate Universe](https://bazelbuild.github.io/rules_rust/crate_universe_bzlmod.html)
  documents the upstream pattern of translating a Cargo manifest and lockfile
  into generated build targets with distinct normal, procedural macro, and
  build-script dependencies.
