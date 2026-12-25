# `cargo_dependencies`

Cargo dependency graph consumed by Rust targets.

## Description

Struo resolves the external packages of a Cargo workspace for Rust targets that
you declare yourself. It reads the manifests, follows the pins that
[`struo lock`](/guide/graph/rust#pin-crate-versions) writes, and downloads the
sources, without running Cargo. Without pins it follows a declared `Cargo.lock`,
and without either it selects versions during the build. To have Struo derive the
first-party targets as well, use
[`cargo_workspace`](/reference/prelude/cargo_workspace).

Every registry or Git package becomes a synthetic
`rust_crate` or `rust_proc_macro` target. Normal dependencies remain `deps`,
while packages needed by Cargo build scripts use the `build_deps` role.

Each generated package is compiled with Cargo's `dev` profile from the root
manifest and Cargo configuration, including `build-override`,
`[profile.dev.package."*"]`, and per-package overrides, as
[`cargo_workspace`](/reference/prelude/cargo_workspace) describes.

The `cargo_dependencies` target does not compile those packages itself. It
aggregates the providers from the generated target graph, so independent
packages can compile concurrently and Cargo's dependency topology remains
visible to queries, validation, caching, and scheduling.

Declare `Cargo.toml` and the manifests of every workspace member in `srcs`, or
in `resolver_inputs` when `srcs` holds large files. Include
`.cargo/config.toml` when the workspace has one. First-party Rust targets
depend on this aggregate target and identify their Cargo package via
`CARGO_PKG_NAME` or the `cargo_package` attribute. Struo then exposes only the
direct external dependencies that package declares.
A `rust_test` for that package also links the package's direct external
dev-dependencies, and a first-party target that declares a `build_script`
links the package's direct external build-dependencies into that script, so
authored test and build-script targets resolve the same crates Cargo would.

Generated target names include the destination target triple when `target` is
set. Native and cross-compiled dependency graphs can therefore coexist in one
package without synthetic target collisions.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `Cargo.toml` | Package-relative Cargo manifest path |
| `lockfile` | string | no | `Cargo.lock` | Package-relative Cargo lockfile path, read when the workspace has no pins under `struo.lock` |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Package-relative text globs supplied to the resolver |
| `metadata_file` | string | no |  | Checked-in [JavaScript Object Notation](https://www.json.org/json-en.html) output from Cargo metadata with `struo_snapshot` input and selection provenance |
| `host_metadata_file` | string | no |  | Cargo metadata snapshot with host selection provenance for the execution host. Required when `metadata_file` is combined with an explicit `target` |
| `vendor_dir` | string | no |  | Package-relative directory containing vendored crate sources, `third_party/rust/vendor` when only `metadata_file` is set. External packages then require `metadata_file`; omit both so Struo resolves and downloads them |
| `build_script_sources` | map&lt;string, map&lt;string, string&gt;&gt; | no | `{}` | External consumer selector to sibling destination to locked package source file; see [sibling sources](/guide/graph/rust/#build-scripts-that-read-sibling-packages) |
| `packages` | list&lt;string&gt; | no | `[]` | Optional package names to expose from this dependency set. Defaults to all resolved external packages |
| `features` | list&lt;string&gt; | no | `[]` | Cargo workspace features to enable |
| `all_features` | bool | no | `false` | Enable all Cargo workspace features |
| `no_default_features` | bool | no | `false` | Disable default Cargo workspace features |
| `target` | string | no | host target | Destination Rust target triple |
| `dep_rustc_flags` | list&lt;string&gt; | no | `[]` | Additional rustc flags applied to resolved crate builds. Procedural macro and host-tool crates do not take the panic strategy, optimization level, codegen units or link-time optimization from them, so they keep the compiler's unwind strategy and compile quickly |
| `codegen_backend` | string | no | `llvm` | Backend for generated product crates: `llvm`, installed `forge`, or a plugin path relative to this seed or absolute; host tools keep LLVM; see [backend selection](/guide/graph/rust/#choose-a-codegen-backend) |
| `frontend_threads` | int | no | `1` | Threads rustc uses to parse, check and analyze one crate. Values above 1 shorten cold builds of large crates and use more CPU time in total |
| `codegen_backend_overrides` | map&lt;string, string&gt; | no | `{}` | Package name or `name@version` to backend overrides; version-specific entries take precedence |
| `build_script_jobs` | int | no | `4` | `NUM_JOBS` for package build scripts that depend on `cc`, `cmake`, or `autotools`, reserved as CPU slots for their runs; other build scripts get one |
| `build_script_tools` | list&lt;string&gt; | no | `cmake`, `nasm`, `perl`, `pkg-config`, `protoc`, `python3` | Host tool names package build scripts may invoke; each is resolved on the search path during graph loading |
| `_cargo_resolved` | bool | resolver-owned | `false` | Marks an owner whose locked packages were expanded into graph targets |
| `_cargo_workspace_deps` | map&lt;string, list&lt;string&gt;&gt; | resolver-owned | `{}` | Records generated direct dependency target names by workspace package |
| `_cargo_workspace_dev_deps` | map&lt;string, list&lt;string&gt;&gt; | resolver-owned | `{}` | Records generated direct dev-dependency target names by workspace package, excluding packages that are also normal dependencies. Only `rust_test` targets link them |
| `_cargo_workspace_build_deps` | map&lt;string, list&lt;string&gt;&gt; | resolver-owned | `{}` | Records generated execution-host build-dependency target names by workspace package. Only targets that declare a `build_script` link them |
| `_cargo_workspace_dep_aliases` | map&lt;string, map&lt;string, string&gt;&gt; | resolver-owned | `{}` | Records Cargo dependency renames by workspace package and generated target |
| `_cargo_workspace_dev_dep_aliases` | map&lt;string, map&lt;string, string&gt;&gt; | resolver-owned | `{}` | Records Cargo dev-dependency renames by workspace package and generated target |
| `_cargo_workspace_build_dep_aliases` | map&lt;string, map&lt;string, string&gt;&gt; | resolver-owned | `{}` | Records Cargo build-dependency renames by workspace package and generated target |
| `_cargo_workspace_package_env` | map&lt;string, map&lt;string, string&gt;&gt; | resolver-owned | `{}` | Records each workspace package's Cargo compile environment, such as `CARGO_PKG_NAME`, `CARGO_PKG_VERSION`, and a workspace-relative `CARGO_MANIFEST_DIR`. Targets that set `cargo_package` inherit it below their own `rustc_env` |

The underscore-prefixed attributes are part of the typed resolver contract.
They are produced by Struo and should not be set in `struo.star`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `rust_crate`, `rust_proc_macro`, `rust_dependency_set` | Packages emitted by the resolver, directly from a snapshot or as one [`cargo_dependency_set`](/reference/prelude/cargo_dependency_set) |

## Providers

The target emits `rust_dependency_set`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | none |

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

## Import a checked snapshot

To build from vendored sources without resolving anything, import a
compiler-host-specific Cargo metadata snapshot with `metadata_file`. The snapshot
binds every other resolver input, the selected features and target, and the
compiler host triple, and graph loading rejects any mismatch. Such a target has
no pins under `struo.lock`:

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

The optional `packages` filter limits what the aggregate provider exposes. It
does not alter Cargo's version or feature resolution. Transitive dependencies
remain ordinary generated graph edges of the selected package.

Regenerate the snapshot with the same features and target selection used by
the Struo target whenever `Cargo.toml` or `Cargo.lock` changes. When a snapshot target sets
`target`, also provide `host_metadata_file` so procedural
macros and build dependencies use the execution-host graph.

Augment each checked-in Cargo metadata object with an `struo_snapshot` object:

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

The input keys and contents must match every `resolver_inputs` file except the
target and host metadata snapshots. Set `host` to `true` only in
`host_metadata_file`. Set `target` to the target attribute value, including an
empty string when the target uses the execution host. Set `host_triple` to the
exact host reported by the selected Rust compiler for a native snapshot and for
every host metadata snapshot. Use an empty string for destination metadata when
`target` is explicit. This makes a manifest, configuration, feature, target, or
compiler host change fail during graph loading instead of silently reusing stale
metadata.

Every generated package declares its complete source tree as an input.
This covers files read through Rust source inclusion macros as well as Rust
sources, manifests, build scripts, licenses, and package data.

## Sources

- [Cargo metadata](https://doc.rust-lang.org/stable/cargo/commands/cargo-metadata.html)
  defines the snapshot's native package graph format.
- [The Cargo lockfile](https://doc.rust-lang.org/cargo/reference/lockfile.html)
  defines the resolved package versions and checksums Struo preserves.
- [Bazel rules for Rust, Crate Universe](https://bazelbuild.github.io/rules_rust/crate_universe_bzlmod.html)
  documents the upstream pattern of translating a Cargo manifest and lockfile
  into generated build targets with distinct normal, procedural macro, and
  build-script dependencies.
