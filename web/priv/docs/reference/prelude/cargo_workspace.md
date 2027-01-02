# `cargo_workspace`

A `cargo_workspace` turns an existing Cargo project into targets, one for each library, program,
test, and external crate. Struo finds a `Cargo.toml` at the root of your workspace on its own, so
declare this target only to change one of the settings below. The
[Rust page](/guide/graph/rust) shows how to use it.

## Example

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

This is the target that Struo creates for you. Build the project and list what it found:

```sh
struo build
struo query targets
```

Print a complete starter, with its source files:

```sh
struo query example cargo_workspace cargo-workspace-native-project
struo query example cargo_workspace rust-binary-with-crate
```

You can declare other targets beside it, for example to put a program in a container image.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `Cargo.toml` | Package-relative Cargo manifest |
| `lockfile` | string | no | `Cargo.lock` | Path of the lockfile |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Manifests and configuration files to read |
| `metadata_file` | string | no |  | Saved output of `cargo metadata`, in the format that [`cargo_dependencies`](/reference/prelude/cargo_dependencies#import-a-checked-snapshot) describes |
| `host_metadata_file` | string | no |  | The same for the computer that builds, when `target` is set |
| `metadata_refresh` | string | no | `retained-v1` | Change this value to look up the registry and Git dependencies again instead of reusing saved results |
| `vendor_dir` | string | no | Struo-managed | Optional package-relative pre-vendored external sources |
| `build_script_sources` | map&lt;string, map&lt;string, string&gt;&gt; | no | `{}` | External consumer selector to sibling destination to locked package source file; see [sibling sources](/guide/graph/rust/build-scripts#build-scripts-that-read-sibling-packages) |
| `build_script_data` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Workspace package name to globs, relative to the Cargo workspace root, of files outside the package that its build script reads, added to the paths Struo finds in the script itself; needed for sandboxed and remote runs and test selection only; see [build scripts that read files outside their package](/guide/graph/rust/build-scripts#build-scripts-that-read-files-outside-their-package) |
| `features` | list&lt;string&gt; | no | `[]` | Selected Cargo features |
| `all_features` | bool | no | `false` | Select every Cargo feature |
| `no_default_features` | bool | no | `false` | Disable default Cargo features |
| `target` | string | no | host | Destination Rust target triple |
| `dep_rustc_flags` | list&lt;string&gt; | no | `[]` | Additional flags for external packages |
| `codegen_backend` | string | no | `llvm` | Backend for generated product crates: `llvm`, installed `forge`, or a plugin path relative to this seed or absolute; host tools keep LLVM; see [backend selection](/guide/graph/rust/incremental#choose-a-codegen-backend) |
| `frontend_threads` | int | no | `1` | Threads rustc uses to parse, check and analyze one crate. Values above 1 shorten cold builds of large crates and use more CPU time in total |
| `codegen_backend_overrides` | map&lt;string, string&gt; | no | `{}` | Package name or `name@version` to backend overrides; version-specific entries take precedence |
| `build_script_jobs` | int | no | `4` | `NUM_JOBS` for package build scripts that depend on `cc`, `cmake`, or `autotools`; local Unix runs share idle cores through the jobserver, while Windows and remote workers reserve `build_script_jobs` CPU slots; other build scripts get one |
| `build_script_tools` | list&lt;string&gt; | no | `cmake`, `nasm`, `perl`, `pkg-config`, `protoc`, `python3` | Host tool names package build scripts may invoke; each is resolved on the search path during graph loading |
| `toolchain` | string | no | installed Rust | [System dependency](/guide/graph/rust#build-without-installing-rust) target that provides the compiler, Cargo and linker. Relative to the project root, or to this package with `./`. Every Cargo workspace built together must use the same one |
| `bind` | map&lt;string, map&lt;string, string&gt;&gt; | no | `{}` | Cargo package name, from the workspace or any locked dependency, to environment variable to a [system dependency](/guide/tools) target. Only the build scripts of packages with that name see the dependency. A name outside the resolved graph is an error that lists the nearest names; a package without a build script is an error when it is built |
| `test_env` | map&lt;string, string&gt; | no | `{}` | Environment variables for the tests. They win over inherited ones |
| `test_env_inherit` | list&lt;string&gt; | no | `[]` | Environment variables of your computer that the tests see |
| `test_cacheable` | bool | no | `true` | Reuse passing results. Turn it off for tests that use programs or settings Struo can't see |
| `coverage_per_test` | bool | no | `false` | Measure which code each test runs |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Source files to measure |
| `llvm_cov` | string | no | compiler llvm-tools | `llvm-cov` of the same version as the compiler |
| `llvm_profdata` | string | no | compiler llvm-tools | `llvm-profdata` of the same version as the compiler |

With `coverage_per_test`, a change to the crate that holds a test always selects that test,
because the change may add or remove tests. Keep the code you measure in other crates. See [coverage selection](/guide/graph/test-selection#coverage-assisted-selection).

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `rust_crate`, `rust_proc_macro`, `rust_binary` | Set by Struo to the targets it created |

## Providers

The target emits `cargo_workspace`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | none |

## Targets it creates

Packages of the workspace become `rust_library`, `rust_binary`, `rust_test`, or
`rust_proc_macro` targets. Each external crate is a target of its own. Cargo's list of workspace
members decides what belongs to the workspace, so a local path dependency outside that list
counts as external.

Each package's sources are its directory without the local packages Cargo
resolved inside it, its `target` directory, Cargo's configured target
directory, and, for a package at the workspace root, `.git`. A crate inside the
package that no manifest refers to, such as a test fixture, stays a source.

A library that declares several crate types gets one target for each. Library names have to be
valid Rust identifiers, so Struo replaces other characters, as Cargo does. Programs keep the
name in the manifest.

Struo compiles a crate a second time for your own computer only when the result would differ:
when `target` names another platform, when `dep_rustc_flags` sets a panic strategy that
procedural macros and build scripts must not get, or when another codegen backend needs its own
libraries. Forge can share them on x86-64 and Arm64 macOS and on Linux with glibc.

## Versions and downloads

Struo resolves versions itself and doesn't run Cargo. It uses only the pins of `struo lock`
when there are any, and ignores `Cargo.lock` then. See
[pin crate versions](/guide/graph/rust#pin-crate-versions). Otherwise it keeps the versions in
`Cargo.lock` that still fit, including lockfiles in an older format, and selects the rest. It
never changes your manifests or lockfile. To update `Cargo.lock`, use
[`cargo_lockfile`](/reference/prelude/cargo_lockfile).

Workspace membership, features, renamed dependencies, and build scripts work as in Cargo. A
crate from a registry needs a checksum.

When Cargo's configuration replaces a registry with a directory, Struo reads the crates from
there and keeps their versions and registry. It compares the manifest and every declared file
that is present with the checksums before it compiles the crate. The directory has to be inside
the workspace and can't contain symbolic links. Hidden directories in it are ignored, as in
Cargo. To import a directory of vendored crates through `vendor_dir`, add a
[checked snapshot](/reference/prelude/cargo_dependencies#import-a-checked-snapshot) with
`metadata_file`.

On Linux and macOS, set `STRUO_CARGO_CACHE=1` to reuse the crates.io index and
crate archives that Cargo already downloaded to `CARGO_HOME`, or `~/.cargo`:

```sh
STRUO_CARGO_CACHE=1 struo build
```

This needs a `Cargo.lock` and the default `metadata_refresh`. Struo downloads
what the Cargo cache doesn't have. Use it only with a Cargo cache you trust.

## Profiles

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

## Tests

Tests, benchmarks, and examples get the dev-dependencies of their package. Targets whose
`required-features` are off are left out, as in Cargo. Each test runs in the directory of its
package and gets a `CARGO_BIN_EXE_<name>` variable for every program of the package. Variables
in the `[env]` table of Cargo's configuration reach the compiler, build scripts, tests, and
`struo run`.

Each library and procedural macro whose documentation examples Cargo would test gets a
`<library>_doc_tests` target, which `struo test` runs too. Libraries that only build a `cdylib`
or `staticlib` have none, as in Cargo. Struo runs these only when it builds for your own
platform, while Cargo also runs them when it compiles for another one. `RUSTDOCFLAGS` and
`build.rustdocflags` don't apply to them.

`struo query affected-tests` selects the workspace's tests for changes to its
root manifest, lockfile, Cargo configuration, or Rust toolchain files. Changes
to a member manifest select that member's tests and dependent tests instead.

### Host-dependent tests

Tests see only a few environment variables. When your tests run Cargo or another program from
your computer, pass on the variables they need:

```starlark
test_env_inherit = ["PATH", "CARGO_HOME", "RUSTUP_HOME"],
test_cacheable = False,
```

`test_env` sets a variable to a value and wins over an inherited one. Struo doesn't notice when a program
found through `PATH` changes, so keep `test_cacheable = False` for such tests. Compiling them is still
cached. These settings apply to unit tests and integration tests.

## Sources

- [Cargo metadata](https://doc.rust-lang.org/stable/cargo/commands/cargo-metadata.html)
  defines the optional snapshot import format.
- [The Cargo lockfile](https://doc.rust-lang.org/cargo/reference/lockfile.html)
  defines resolved versions and checksums.
