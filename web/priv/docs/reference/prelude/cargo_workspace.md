# `cargo_workspace`

Native Cargo project seed.

## Description

`cargo_workspace` reads native Cargo manifests and resolves supported
dependencies through Struo graph actions, without invoking Cargo's dependency
resolver. Struo retains compatible pins from an existing `Cargo.lock` and
resolves dependencies without creating a lockfile when one is absent.
When `struo lock` has pinned the workspace, Struo uses only those pins and
ignores `Cargo.lock`. See [pin crate versions](/guide/graph/rust#pin-crate-versions).
First-party packages become `rust_library`, `rust_binary`, `rust_test`, or
`rust_proc_macro` targets. External packages compile as separate Rust targets.

Struo applies Cargo's manifest semantics for workspace membership, targets,
features, renamed dependencies, and build scripts. Registry metadata and
checksum-pinned source acquisition run as graph actions. Dependency resolution
leaves native manifests and lockfiles unchanged. Use `cargo_lockfile` to generate
a native lockfile proposal, then apply it with `struo edit sources`.
Importing a pre-existing vendor directory through `vendor_dir` requires a
provenance-bound `metadata_file` snapshot. Configured directory source
replacement for registry packages uses graph-owned manifest discovery and
per-package source snapshots. Struo preserves the original registry identity
and compatible lockfile pins. Before compilation, it validates the captured
manifest and checksum metadata against the selection and checks declared file
checksums for files present in the snapshot. Directory sources must stay inside
the workspace and cannot contain symlinks. Hidden package directories do not
participate in selection, matching Cargo.
Legacy lockfiles retain their checksum metadata without requiring a lockfile
format upgrade. Registry source acquisition requires a package checksum.
Feature resolution ignores Cargo terminal coloring, so presentation settings
do not change the imported feature set or action keys.
Targets whose `required-features` are not selected are omitted, matching
Cargo's target selection. Generated tests, benchmarks, and examples include
development dependencies. Procedural-macro unit tests retain access to the
compiler-provided `proc_macro` crate. Each library and procedural macro that
Cargo would doctest gets a `<library>_doc_tests` target that runs its
documentation examples, as `cargo test --doc` does, and the default test set
includes it. As in Cargo, libraries that only build a `cdylib` or `staticlib`
get none. Struo runs doctests only when the workspace builds for the host,
while Cargo also runs them when cross-compiling. `RUSTDOCFLAGS` and
`build.rustdocflags` do not apply to them.
Each generated test runs from its own package root
and receives a `CARGO_BIN_EXE_<name>` entry for every binary in its package,
matching what Cargo gives an integration test. Entries in the `[env]` table of
Cargo configuration reach the compiler, the build scripts, the test processes,
and `struo run`.

`struo query affected-tests` selects the workspace's tests for changes to its
root manifest, lockfile, Cargo configuration, or Rust toolchain files. Changes
to a member manifest select that member's tests and dependent tests instead.

Each package's sources are its directory without the local packages Cargo
resolved inside it, its `target` directory, Cargo's configured target
directory, and, for a package at the workspace root, `.git`. A crate inside the
package that no manifest refers to, such as a test fixture, stays a source.

Packages are compiled with Cargo's `dev` profile, and test targets with the
`test` profile, read from the root manifest and Cargo configuration. Overrides
apply as in Cargo: `build-override` for procedural macros and the crates built
for the execution host, then `[profile.dev.package."*"]` for packages outside
the workspace, then `[profile.dev.package.<name>]` and
`[profile.dev.package."<name>@<version>"]`. The `opt-level`, `debug`,
`debug-assertions`, `overflow-checks`, and `codegen-units` settings become
compiler flags. Build scripts see the matching `OPT_LEVEL`, `DEBUG`, and
`CARGO_CFG_DEBUG_ASSERTIONS`, and, as in Cargo, profile settings stay out of
`CARGO_ENCODED_RUSTFLAGS`.

Packages are compiled once for the execution host. A second, host-only build
of a package appears only when it would differ: when `target` names something
other than the host, or when `dep_rustc_flags` carries a panic strategy that
compiler plugins and build scripts must not inherit, or when an external
codegen backend requires separate host libraries. Native Forge builds can
share compatible libraries on x86-64 and Arm64 macOS and glibc Linux.
Cargo target names are
normalized to valid Rust crate identifiers while binary names retain their
manifest spelling. Multi-output
libraries emit one target per declared Rust library crate type. Cargo's
workspace member list determines which packages are first-party, so local path
dependencies outside that list remain ordinary dependency targets.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `Cargo.toml` | Package-relative Cargo manifest |
| `lockfile` | string | no | `Cargo.lock` | Package-relative authoritative lockfile |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Text inputs available while deriving the graph |
| `metadata_file` | string | no |  | Optional checked Cargo metadata snapshot |
| `host_metadata_file` | string | no |  | Optional host metadata snapshot for cross-compilation |
| `metadata_refresh` | string | no | `retained-v1` | Change this value to look up the registry and Git dependencies again instead of reusing saved results |
| `vendor_dir` | string | no | Struo-managed | Optional package-relative pre-vendored external sources |
| `build_script_sources` | map&lt;string, map&lt;string, string&gt;&gt; | no | `{}` | External consumer selector to sibling destination to locked package source file; see [sibling sources](/guide/graph/rust/#build-scripts-that-read-sibling-packages) |
| `build_script_data` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Workspace package name to globs, relative to the Cargo workspace root, of files outside the package that its build script reads, added to the paths Struo finds in the script itself; needed for sandboxed and remote runs and test selection only; see [build scripts that read files outside their package](/guide/graph/rust/#build-scripts-that-read-files-outside-their-package) |
| `features` | list&lt;string&gt; | no | `[]` | Selected Cargo features |
| `all_features` | bool | no | `false` | Select every Cargo feature |
| `no_default_features` | bool | no | `false` | Disable default Cargo features |
| `target` | string | no | host | Destination Rust target triple |
| `dep_rustc_flags` | list&lt;string&gt; | no | `[]` | Additional flags for external packages |
| `codegen_backend` | string | no | `llvm` | Backend for generated product crates: `llvm`, installed `forge`, or a plugin path relative to this seed or absolute; host tools keep LLVM; see [backend selection](/guide/graph/rust/#choose-a-codegen-backend) |
| `frontend_threads` | int | no | `1` | Threads rustc uses to parse, check and analyze one crate. Values above 1 shorten cold builds of large crates and use more CPU time in total |
| `codegen_backend_overrides` | map&lt;string, string&gt; | no | `{}` | Package name or `name@version` to backend overrides; version-specific entries take precedence |
| `build_script_jobs` | int | no | `4` | `NUM_JOBS` for package build scripts that depend on `cc`, `cmake`, or `autotools`; local Unix runs share idle cores through the jobserver, while Windows and remote workers reserve `build_script_jobs` CPU slots; other build scripts get one |
| `build_script_tools` | list&lt;string&gt; | no | `cmake`, `nasm`, `perl`, `pkg-config`, `protoc`, `python3` | Host tool names package build scripts may invoke; each is resolved on the search path during graph loading |
| `toolchain` | string | no | installed Rust | [System dependency](/guide/graph/system-dependencies/#build-without-installing-rust) target that provides the compiler, Cargo and linker. Relative to the project root, or to this package with `./`. Every Cargo workspace built together must use the same one |
| `bind` | map&lt;string, map&lt;string, string&gt;&gt; | no | `{}` | Cargo package name, from the workspace or any locked dependency, to environment variable to a [system dependency](/guide/graph/system-dependencies/) target. Only the build scripts of packages with that name see the dependency. A name outside the resolved graph is an error that lists the nearest names; a package without a build script is an error when it is built |
| `test_env` | map&lt;string, string&gt; | no | `{}` | Environment variables applied to generated tests after inherited variables |
| `test_env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variable names explicitly inherited by generated tests |
| `test_cacheable` | bool | no | `true` | Cache successful generated test results; disable for tests depending on undeclared host tools or configuration |
| `coverage_per_test` | bool | no | `false` | Instrument first-party products and enable isolated coverage on generated tests with declared product sources |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Product Rust source globs forwarded to generated test targets |
| `llvm_cov` | string | no | compiler llvm-tools | Compiler-matching coverage exporter |
| `llvm_profdata` | string | no | compiler llvm-tools | Compiler-matching profile merger |

Coverage selection is opt-in and approximate. Keep product dependency sources
separate from test-registration inputs. A generated test's own crate sources
remain compatibility inputs, including product code declared beside its tests.
Changing those files retains work rather than assuming that coverage can prove
test registration unchanged. See [coverage selection](/guide/graph/test-selection#coverage-assisted-selection).

## Providers

The target emits `cargo_workspace`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | none |

## Direct Use

On a fresh clone, build the workspace to execute missing registry metadata
and source acquisition actions. Struo uses compatible lockfile pins when
selecting dependencies and stores acquired sources in graph outputs.

On Linux and macOS, set `STRUO_CARGO_CACHE=1` to reuse the crates.io index and
crate archives that Cargo already downloaded to `CARGO_HOME`, or `~/.cargo`:

```sh
STRUO_CARGO_CACHE=1 struo build
```

This needs a `Cargo.lock` and the default `metadata_refresh`. Struo downloads
what the Cargo cache doesn't have. Use it only with a Cargo cache you trust.

Build and inspect the automatically derived graph:

```sh
struo build
struo query workspace
struo query targets
```

No `struo.star` is required. To configure the resolver explicitly, author a
target equivalent to:

```starlark
cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml"],
    resolver_inputs = [
        "Cargo.toml",
        "Cargo.lock",
        "**/Cargo.toml",
        ".cargo/config",
        ".cargo/config.toml",
    ],
)
```

Keep this seed as the only Struo target while the Cargo manifests describe the
complete build. Add explicit targets beside it for exceptional cross-language
or packaging boundaries. Use a project Starlark module only when those
exceptions share reusable behavior that the built-in target kinds cannot
express.

### Host-dependent tests

Generated tests use a restricted environment by default. Tests that invoke
Cargo or other host tools can opt into the required environment on the seed:

```starlark
test_env_inherit = ["PATH", "CARGO_HOME", "RUSTUP_HOME"],
test_cacheable = False,
```

Use `test_env` for explicit values, which take precedence over inherited
variables. Inheriting a tool search path does not declare the tools or their
external state as inputs, so keep test-result caching disabled for these
host-dependent suites. Compilation remains cacheable. These settings apply
to both integration tests and generated unit tests.

## Sources

- [Cargo metadata](https://doc.rust-lang.org/stable/cargo/commands/cargo-metadata.html)
  defines the optional snapshot import format.
- [The Cargo lockfile](https://doc.rust-lang.org/cargo/reference/lockfile.html)
  defines resolved versions and checksums.
