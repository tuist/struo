# Rust and Cargo

Build, run, test, and cache Rust projects with Struo, straight from an existing
`Cargo.toml` or from Rust targets declared in `struo.toml`.

Struo reads a Cargo workspace without any configuration and caches each
workspace package and locked dependency separately. Hand-authored targets add
standalone crates, cross-language links, and native mobile libraries.

If a crate needs a tool in `build.rs`, [declare a system dependency for that
crate](/guide/graph/system-dependencies#cargo) in `struo.toml`.

This guide covers Struo, the build system at [struo.run](https://struo.run).
The `struo` crates on [crates.io](https://crates.io/crates/struo) belong to an
unrelated logic-synthesis project. Struo is installed as a command-line tool,
not added as a Cargo dependency.

## Prerequisites

On x86_64 Linux, you can [declare Rust as a system dependency](/guide/graph/system-dependencies#build-without-installing-rust).
Struo can provision Rust 1.82.0, Cargo and the linker for local builds before
loading the workspace. This requires Bubblewrap and user namespaces.

For an installed toolchain, follow the checks below.

Struo invokes `rustc` from the selected toolchain. It resolves supported Cargo
dependencies without invoking Cargo's resolver. Confirm that the Rust compiler
the project expects is available:

```sh
rustc --version
```

If the repository pins its toolchain with [mise](https://mise.jdx.dev/), install
that configuration first:

```sh
mise install
mise exec -- rustc --version
```

Host binaries and tests also need the platform linker that the Rust compiler
selects. Cross-compiled and mobile outputs need the linker and Rust target
support for their destination platform.

## Start from an existing Cargo project

From the directory that contains the root `Cargo.toml`, build and test the
workspace without creating `struo.toml`:

```sh
struo build
struo query targets
struo test
```

The build reports independently cached package and dependency actions as it
runs. Targetless `struo test` runs first-party tests and skips test targets
that belong only to external crates. Use `struo test --all` to run every test
target in the resolved graph.

Struo reads Cargo manifests and resolves supported registry and Git dependencies
through graph actions. It retains compatible pins from an existing `Cargo.lock`.
With a lockfile, Struo requests the registry index of every locked package
together and reads only the pinned versions. If those versions do not satisfy
the manifests, it reads the complete indexes and resolves again.
Without a lockfile, Struo resolves dependencies without creating one. Dependency
resolution leaves native manifests and lockfiles unchanged. To make every build
use the same versions, [pin them with `struo lock`](#pin-crate-versions). To
keep a native lockfile instead, declare a `cargo_lockfile` target, build its
proposal, and apply it with `struo edit sources`.

Registry metadata and source acquisition can access the network during a build.
A cold read-only query reports an incomplete graph when it needs metadata
actions; build the required targets to settle their definitions before querying
them. Importing a pre-existing vendor directory through `vendor_dir` requires a
provenance-bound `metadata_file` snapshot. Configured directory source replacement
for registry packages also works through graph resolution. Struo reads each
requested package's manifests from the configured directory, retains its
registry identity, and checks the captured sources against native checksum
metadata before compiling them. Directory sources must stay inside the workspace
and cannot contain symlinks.

### Pin crate versions

Run `struo lock` to choose a version for every crate and commit the result:

```sh
struo lock
git add struo.lock
```

Struo writes one small file per crate, such as `struo.lock/crates/serde.toml`:

```toml
["1.0.230"]
sha256 = "8437a8b4601ee770ce0c773480d21c760ee62f8fd64acfa662c4ab70a984f7a9"
```

Branches that change different crates touch different files, so they do not
conflict in Git. A crate pinned at two versions has both in its file. A Cargo
workspace in `tools/cli` keeps its own pins in `struo.lock/crates/tools/cli/`.

The first run imports the versions in `Cargo.lock`. From then on Struo ignores
`Cargo.lock` for that workspace, so delete it once nobody runs Cargo directly.
If you keep both files, `cargo` commands can pick different versions than Struo.

A build uses only pinned versions and never writes them. When you add a
crate or change a requirement that the pins no longer satisfy, the build stops
and asks you to run `struo lock`.

| Command | What it does |
| --- | --- |
| `struo lock` | Adds missing crates, removes unused ones and those of deleted projects, and moves a pin only when a manifest or another crate rejects it |
| `struo lock --update` | Moves every crate to the newest version that the manifests and the other crates accept |
| `struo lock --update serde` | Moves `serde`, and other crates only when it needs them to move |
| `struo lock --update serde@1.0.228` | Moves `serde` to that version |
| `struo lock --check` | Writes nothing and fails when the pins are out of date, for continuous integration |

Every command prints the versions it moved. When two branches move
the same crate, Git reports a conflict in that crate's file: keep the versions
from both sides and run `struo lock`, which removes the ones you do not need.

`struo lock` does not support workspaces that set `metadata_file` or
`vendor_dir`, or one crate version pinned from two sources. Bots that update
`Cargo.lock` do not update `struo.lock`, so `struo lock --check` fails on their
changes until someone runs `struo lock`.

### Inspect the derived graph

Narrow the graph by target kind to see the first-party targets:

```sh
struo query workspace
struo query targets --kind rust_binary
struo query targets --kind rust_library
struo query targets --kind rust_test
```

These commands do not write a manifest. Discovery emits first-party libraries,
binaries, procedural macros, unit and integration tests, build-script edges,
and selected external packages. Struo applies Cargo's native manifest semantics
for workspace membership, default members, features, and dependency requirements.

Struo does not auto-discover independent projects under the top-level `tests/`
directory of a discovered Cargo root, including a virtual workspace root.
This does not cover `tests/` under workspace members. If a project in a root
test fixture needs its own build, declare its targets in `struo.toml`.

The identifiers printed by `struo query targets` are the source of truth. They
carry the package and the Cargo target role: for a package named `hello` with a
binary also named `hello`, discovery normally derives `cargo_hello_bin_hello`
and `cargo_hello_bin_hello_unit_tests`.

Targets gated by Cargo `required-features` appear only when every required
feature is selected.

Libraries and binaries compile with the features and dependencies that
`cargo build` selects, which leaves development dependencies out. Tests and
examples use the selection of `cargo test`, which folds them in, and building
the `cargo` target leaves examples out, as `cargo build` does. When a
development dependency turns on extra features of a package, that package also
gets a `-dev` target, such as `cargo_core-dev`, that only tests and examples
link, so building the workspace never compiles what only its tests need.

### Build, run, and test

Use a generated identifier to build, run, or test one target:

```sh
struo build cargo_hello_bin_hello
struo run cargo_hello_bin_hello
struo test cargo_hello_bin_hello_unit_tests
```

Ask Struo what a target supports when its role is not obvious:

```sh
struo query verbs cargo_hello_bin_hello
```

Outputs are materialized under `.struo/out/<target>/`. Generated tests run
from their package root, receive a `CARGO_BIN_EXE_<name>` entry for every
binary in their package, and see the package's `CARGO_*` variables. Entries in
the `[env]` table of Cargo configuration reach the compiler, build scripts,
tests, and `struo run`.

### Cargo compiler flags

Generated Cargo targets read compiler flags from the resolver's
`.cargo/config.toml`, or `.cargo/config` when both exist. Include that file in
`resolver_inputs` when you declare an explicit Cargo seed with restricted inputs.
Struo selects flags in Cargo's precedence order:

1. `CARGO_ENCODED_RUSTFLAGS`, when set, split on the unit separator (`\x1f`).
2. `RUSTFLAGS`, when set, split on spaces without shell quoting.
3. `target.<triple>.rustflags`, followed by flags from matching
   `target.'cfg(...)'.rustflags` tables in sorted key order.
4. `build.rustflags`, when the target tables contribute no flags.

Configuration accepts arrays of arguments or whitespace-separated strings.
An explicitly empty `CARGO_ENCODED_RUSTFLAGS` or `RUSTFLAGS` selects no flags
and suppresses lower-precedence configuration, matching Cargo.
`CARGO_TARGET_<TRIPLE>_RUSTFLAGS` and `CARGO_BUILD_RUSTFLAGS` append to their
corresponding configuration lists. Struo evaluates nested `all`, `any`, and
`not` predicates against the selected compiler's `--print cfg` output,
including bare predicates such as `unix` and key/value predicates such as
`target_os = "linux"`.

Without an explicit target, these flags reach workspace products, tests,
dependencies, procedural macros, and build-script compilation. With an explicit
target, including the host triple, they apply to target artifacts only;
build scripts and other host tools do not inherit them. Build scripts receive
the consuming crate's flags in `CARGO_ENCODED_RUSTFLAGS`. Profile-derived flags
stay out of that variable. Explicit `dep_rustc_flags` on a Cargo seed remain
additional dependency-only flags after the configured flags.

This support does not merge ancestor or Cargo-home configuration files, process
Cargo `--config` overrides, or implement unstable `[host]` and
`target-applies-to-host` settings.

### Choose a codegen backend

LLVM remains the default. To try [Forge](https://forge.prismsdk.dev/) for local
development builds, install it separately with a backend matching your exact
Rust compiler, then select it on a Cargo seed:

```toml
[[target]]
name = "cargo"
kind = "cargo_workspace"
srcs = ["Cargo.toml", "Cargo.lock", "src/**"]

[target.attrs]
codegen_backend = "forge"
codegen_backend_overrides = { unsupported_package = "llvm" }
```

Struo uses the installed code generator directly. Struo still resolves the
graph, schedules compiler actions, and caches their outputs. It does not run
the Forge CLI or use Forge's store. Plugin contents participate in compiler
identity, keeping cached LLVM and Forge outputs separate. LLVM still compiles
build scripts and procedural macros. On native x86-64 and Arm64 builds for
macOS and glibc Linux, they can link the same Forge libraries as the app
when their features and compiler settings agree.

For a large workspace crate, try `FORGE_CODEGEN_THREADS=4 struo build <target>`.
Each workspace Forge action reserves four CPU slots and 2 GiB in this example.
For optimized workspace libraries (`rlib`), Struo also requests four rustc
frontend threads unless you specify your own thread or job flags.
The default is one worker. External packages keep one worker so independent
dependencies can compile in parallel. Higher values can delay other work or
exceed your build budget, so compare cold builds and edits separately.

`codegen_backend` also accepts a plugin path, absolute or relative to the
declaring package. Forge discovery uses `FORGE_BACKEND` when set; otherwise it
checks the plugins and version markers under `$FORGE_HOME/backend` (default
`~/.forge/backend`). Struo never changes the selected Rust compiler to match a
plugin. External plugins use rustc's unstable backend interface, with
`RUSTC_BOOTSTRAP=1` scoped to those compiler actions.

This is experimental. External backends currently require local execution and
reject LLVM coverage and LTO. Forge's own whole-program LTO is disabled. Named
Forge builds support the same opt-in [local incremental state](#local-incremental-compilation)
as LLVM; arbitrary plugin paths remain stateless. Managed state keeps stateful
results workspace-local, while pure prerequisites remain shareable. With state
disabled, Forge outputs use the normal shared action cache. Unlike the Forge
CLI, Struo does not retry failed crates with LLVM:
set an override by package name or `name@version` when needed. Forge's target
support, generated-code correctness, and limited debugging information remain
upstream constraints. Keep LLVM for release and debugging workflows until you
have validated your project.

### Confirm caching

Run the same build twice without changing an input:

```sh
struo build cargo_hello_bin_hello
struo build cargo_hello_bin_hello
```

The second invocation restores unchanged actions from the configured cache.
Changing a locked dependency invalidates that package and its consumers.
Changing a workspace package invalidates that package and its dependants.
Changing only a test file reruns the affected test without recompiling an
unchanged library. Generated files and `cargo:` directives from a build
script that embed timestamps or other changing bytes still invalidate their
consumers. On macOS and Linux, other lines a build script prints, such as a
parallel `make` log or `cargo:warning` lines, do not.

Cache keys do not depend on where the repository is checked out, so two
clones at different paths share cached results. The compiler records the
checkout as `.` in the paths it embeds. On macOS and Linux, build-script
output is stored with the checkout replaced by a placeholder that each reader
resolves, and build scripts receive Cargo's `CARGO_TRIM_PATHS_SCOPE` and
`CARGO_TRIM_PATHS_REMAP`, which recent releases of the `cc` crate use to remap
the paths they compile into C and C++ objects when the C compiler supports
`-ffile-prefix-map`. Earlier releases ignore those variables, so a build
script that depends on `cc`, `cmake`, or `autotools` and compiles for the host
also receives the flag through `CFLAGS_<target>` and `CXXFLAGS_<target>`, the
target-specific variables those crates read. Struo sets each one only when the
host compiler accepts the flag and the script's environment sets no flags for
that language. A build script that writes the checkout path into a file by
other means still makes its consumers' keys differ between clones.

A crate that reads a path through `env!` may write that path into its output.
When it compiles locally without a sandbox, Struo decides from the path
whether another clone can reuse the cached result:

- A path to a source location, such as `env!("CARGO_MANIFEST_DIR")` in a
  workspace crate, keeps the result in the checkout that built it. Another
  clone compiles its own copy instead of one that names files in the first.
- A path below the build output directory, such as `env!("OUT_DIR")` or
  `env!("CARGO_BIN_EXE_<name>")`, keeps the result in that checkout only when
  one of the action's outputs contains the checkout path. A library that
  includes generated code with
  `include!(concat!(env!("OUT_DIR"), "/generated.rs"))` contains none of it,
  and every clone shares its result.

A path a procedural macro reads from the environment, or one a build script
writes into a generated file, is not detected, and the other clone reuses it.

Continue with [Caching](/guide/scripted/caching) to configure a shared remote
cache.

### Keep Cargo commands

Struo can sit behind the `cargo` command for one Cargo project or workspace.
Add this mise wrapper, run `mise reshim`, and activate mise in the shell that
starts the build:

```toml
[wrappers.cargo]
command = "struo"
args = ["cargo", "--"]
```

Struo then routes the default debug build and test forms into the graph:

```sh
cargo build
cargo test
```

`cargo build` builds the workspace and its resolved products. `cargo test`
runs each first-party test target once through Struo. `-q` or `--quiet`,
`--locked`, `--offline`, `--frozen`, and `--manifest-path Cargo.toml` are also
supported.

Without mise, call the compatibility surface directly and put the separator
before the Cargo arguments:

```sh
struo cargo -- test
```

Every other request, including release builds, feature or package selection,
cross-compilation targets, `cargo check`, `cargo run`, `cargo clippy`, and a
manifest path outside the workspace root, runs the system `cargo` with its
original arguments and exit status. See [`struo cargo`](/reference/cli/cargo).

### Build with the release profile

Pass the `release` configuration token to build with Cargo's `release`
profile, as `cargo build --release` does:

```sh
struo build --config token=release cargo
```

Libraries, binaries, and tests then take the `release` profile's settings
from `Cargo.toml` and Cargo configuration over Cargo's built-in release
defaults, and build scripts see `PROFILE=release`. Release outputs live apart
from development outputs, so switching between the two reuses both.
`struo cargo build --release` still runs the system `cargo`.

### Select features or a compilation target

Declare an explicit `cargo_workspace` seed in `struo.toml` to select Cargo
features or a destination target without copying the package graph into the
manifest:

```toml
[[target]]
name = "cargo"
kind = "cargo_workspace"

[target.attrs]
features = ["workspace-package/feature-name"]
target = "aarch64-unknown-linux-gnu"
```

The [`cargo_workspace` reference](/reference/prelude/cargo_workspace) lists
every seed attribute, including `vendor_dir`, `build_script_tools`, and
`test_env_inherit`.

### Build scripts that read sibling packages

An external package's build script sometimes reads another package's source
instead of linking its compiled library. Declare those files on the
`cargo_workspace` or `cargo_dependencies` seed:

```toml
[[target]]
name = "cargo"
kind = "cargo_workspace"

[target.attrs.build_script_sources."shader-backend@0.1.0"]
"../graphics/src/scene.rs" = "graphics@0.2.2/src/scene.rs"
"../graphics/src/color.rs" = "graphics@0.2.2/src/color.rs"
```

The outer key selects an external package with a build script, as `name` or
`name@version`. Each entry maps a destination relative to that package's
`CARGO_MANIFEST_DIR` to a file in a resolved Cargo package:

- Selectors must match exactly one resolved package. Snapshot imports use
  Cargo.lock; local path-only selection can resolve these identities without
  creating a lockfile. Ambiguous versions or origins are rejected, and unknown consumer selectors fail. A
  mapping for a consumer that is inactive on the current platform is skipped.
- The consumer must be an external package. The source package can be a
  workspace member.
- Destinations have the form `../sibling/path`, using ASCII letters, digits,
  `.`, `_`, and `-`. Further traversal, absolute paths, backslashes, Windows
  device names such as `NUL`, and destinations that collide after case
  normalization are rejected.
- Sources have the form `package@version/path`, without traversal. Declare
  individual files, not directories or globs.

Each mapped file is an action input, so editing it reruns the build script
even on a warm build. These declarations do not change features, dependency
aliases, or linking edges, and neither Cargo's source cache nor a vendor tree
is modified.

### What rebuilds a crate

Like Cargo, Struo rebuilds a workspace crate when a file the compiler read
changes, not when any file in its package does. The compiler reports what it
read, including files embedded with `include_str!` or `include_bytes!`, and
each cached result keeps that list with the digest of every file on it.
Editing `docs/` or CI files in a package at the workspace root leaves its
crate cached; editing a file the crate embeds rebuilds it.

A build script reruns when a path it prints with `rerun-if-changed` changes,
inside its package or anywhere else in the workspace, such as shared protobuf
definitions, `.git/HEAD`, or a sibling crate's directory. A script that prints
no `rerun-if-changed` or `rerun-if-env-changed` depends on its whole package,
as in Cargo.

This applies to local runs without a sandbox. A sandboxed or remote run keys
every file in the package, since only declared files are staged for it.

### Build scripts that read files outside their package

A build script that reads files outside its package needs them staged when it
runs in a sandbox or remotely, and `struo query affected-tests` needs to know
about them to select the right tests. Struo finds such paths in the script's
string literals: a `../` path such as `"../../proto"`, or a name joined onto
one, as in `manifest_dir.join("../../..").join("proto")`. When a script builds
a path another way, declare it on the seed, with paths relative to the Cargo
workspace root:

```toml
[[target]]
name = "cargo"
kind = "cargo_workspace"

[target.attrs]
build_script_data = { "api-types" = ["proto/**"] }
```

`struo query affected-tests` treats these files as inputs of the package
whose build script reads them, so changing one selects the tests of that
package and of every package that depends on it.

### Which files select a package's tests

`struo query affected-tests` selects a Cargo package's tests, and those of the
packages that depend on it, when one of these changes:

- a Rust file anywhere in the package;
- a file in a directory that holds one of its targets, such as `src/`,
  `tests/`, `benches/`, or `examples/`, which covers snapshots and fixtures
  kept beside the code;
- its `Cargo.toml`, `Cargo.lock`, `.cargo/` configuration, or
  `rust-toolchain` file.

The root `Cargo.toml` of a virtual workspace, which belongs to no package,
selects the tests of every workspace member.
An individual member's manifest selects that package and its dependents,
without selecting unrelated workspace members.
Observed manifests of nonmember path dependencies and their inherited
workspaces conservatively select every workspace member's tests.

Any other file selects a target's tests only when that target's Rust files
name it: its path, relative to the workspace, the package, or a directory
above the package, as `include_str!("../dev/example.toml")` or a test opening
`"docs/reference/cli.md"` does, or a directory it lies in, written as a path,
such as `"docs/reference"`, `"./migrations"`, or `"fixtures/**/*.json"`. A
path only one integration test names selects that test alone; a helper the
tests share should live in a file that is no target's root, such as
`tests/common/mod.rs`, so that every test sees what it names. For a package
at the workspace root, editing `docs/`, `README.md`, or a script in `dev/`
that no Rust file names leaves its tests out of the selection. A package with
a build script, or with a target whose source file sits at the package root,
keeps its whole directory, since either may read any file in it.

A file reached through a name the code never writes as a path is not seen: a
directory a procedural macro reads by convention with no argument, or a bare
name joined at run time, such as `dir.join("fixtures").join(name)`. Keep such
files in a directory that holds a target, such as `tests/`, or write the
directory as a path.

### Profiles and native build parallelism

Struo reads Cargo's `dev` profile, and the `test` profile for test targets,
including per-package overrides and `build-override`, and passes the
optimization level, debug info, debug assertions, overflow checks, and codegen
units to the compiler. A package built with `opt-level = 3` gets the same
setting under Struo, and its build script sees `OPT_LEVEL=3`. Procedural macros
stay unoptimized unless `build-override` or a per-package override says
otherwise, as in Cargo.

Struo also applies explicit profile `strip` settings: `true` strips symbols,
`"debuginfo"` strips debug information, and `false` or `"none"` disables
stripping. Without an explicit setting, Struo follows Cargo and adds
`-C strip=debuginfo` only when the unit and its immediate dependencies disable
profile debug information. This removes debug symbols from the standard
library. A debug-enabled dependency prevents implicit stripping, as does a
compiler flag that requests debug information. Explicit compiler `strip` flags
take precedence.

A build script that depends on `cc`, `cmake`, or `autotools` receives
`NUM_JOBS=4`, which those crates use for parallel native compiles, and its run
reserves four CPU slots. Other build scripts get one job and one slot. Set
`build_script_jobs` on the seed to change the count, for example when remote
workers have fewer CPUs.

## Choose how much configuration to own

Native discovery, manifests, and Starlark modules are composable layers. A
project does not need to migrate away from `Cargo.toml` to gain more control.

| Layer | Repository change | Use it when |
| --- | --- | --- |
| Native Cargo project | None | The graph derived from `Cargo.toml` already describes the build. |
| Explicit native seed | One `cargo_workspace` target in `struo.toml` | The repository should configure features, target selection, caching, or execution infrastructure. |
| Explicit typed targets | Additional targets in `struo.toml` | A package needs a custom boundary, cross-language dependency, mobile artifact, or operation that Cargo metadata does not describe. |
| Project Starlark module | A registered reusable target kind | Several targets need the same new behavior and an existing target kind cannot express it. |

Start with native discovery and stop there when it is sufficient. An explicit
seed can live beside additional targets, so Cargo keeps owning its package
graph while Struo owns only the exceptional edges. Do not restate generated
Cargo packages in `struo.toml`. The [Modules reference](/reference/modules/)
covers authoring a custom target kind.

## Declare targets

Hand-authored targets suit a standalone Rust library without Cargo,
cross-language links, native mobile outputs, or a boundary that should be
cached independently.

### Declare a library, binary, and test

Create `apps/hello/struo.toml`:

```toml
[[target]]
name = "greeting"
kind = "rust_library"
srcs = ["src/lib.rs"]

[target.attrs]
crate_name = "greeting"
edition = "2021"

[[target]]
name = "hello"
kind = "rust_binary"
srcs = ["src/main.rs"]
deps = ["./greeting"]

[target.attrs]
crate_name = "hello"
edition = "2021"

[[target]]
name = "greeting_tests"
kind = "rust_test"
srcs = ["tests/greeting_test.rs"]
deps = ["./greeting"]

[target.attrs]
crate_name = "greeting_tests"
crate_root = "tests/greeting_test.rs"
edition = "2021"
labels = ["unit"]
```

Use this source layout:

```text
apps/hello/
├── struo.toml
├── src/
│   ├── lib.rs
│   └── main.rs
└── tests/
    └── greeting_test.rs
```

The binary and test refer to the library as `greeting` in Rust source; their
`./greeting` dependency supplies the built crate.

### Query before building

Inspect the targets and their verbs:

```sh
struo query targets --kind rust_library
struo query verbs apps/hello/greeting
struo query verbs apps/hello/hello
struo query verbs apps/hello/greeting_tests
struo query schema rust_binary
```

The library exposes `build`, the binary exposes `build` and `run`, and the test
target exposes `build` and `test`.

### Build, run, and test targets

Build the binary. Struo builds `greeting` first because the binary depends on
it:

```sh
struo build apps/hello/hello
```

Run the binary and the tests:

```sh
struo run apps/hello/hello
struo test apps/hello/greeting_tests
```

The [`rust_binary`](/reference/prelude/rust_binary) and
[`rust_test`](/reference/prelude/rust_test) references list their outputs.
`rust_binary` accepts `args`, `run_env`, and `env_inherit` for runtime
configuration. `data` files are run inputs, while `compile_data` files affect
compilation.

## Manage dependencies

Skip this section when the native `cargo_workspace` graph is sufficient; it
already resolves supported dependencies as graph actions.

### Import a checked dependency snapshot

Use `cargo_dependencies` when hand-authored Rust targets should consume
an existing vendored dependency set with a provenance-bound metadata snapshot.
Keep requirements in `Cargo.toml` and exact versions in `Cargo.lock`:

```toml
[[target]]
name = "cargo_dependencies"
kind = "cargo_dependencies"
srcs = [
  "Cargo.toml",
  "Cargo.lock",
  ".cargo/config.toml",
  "cargo-metadata.json",
  "apps/*/Cargo.toml",
]

[target.attrs]
manifest = "Cargo.toml"
lockfile = "Cargo.lock"
resolver_inputs = [
  "Cargo.toml",
  "Cargo.lock",
  ".cargo/config.toml",
  "cargo-metadata.json",
  "apps/*/Cargo.toml",
]
metadata_file = "cargo-metadata.json"
vendor_dir = "third_party/rust/vendor"
packages = ["itoa"]
```

Add that target to a first-party Rust target:

```toml
[[target]]
name = "hello"
kind = "rust_binary"
srcs = ["src/main.rs"]
deps = ["./greeting", "cargo_dependencies"]

[target.attrs]
crate_name = "hello"
edition = "2021"

[target.attrs.rustc_env]
CARGO_MANIFEST_DIR = "apps/hello"
CARGO_PKG_NAME = "hello"
CARGO_PKG_VERSION = "0.0.0"
```

Struo reads the checked snapshot without invoking Cargo's resolver. Registry
and Git package sources come from the vendor directory. When preparing the
snapshot with Cargo, configure it to use the same sources and keep that
configuration in `resolver_inputs`:

```toml
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "third_party/rust/vendor"
```

Each resolved package becomes a `rust_crate` or `rust_proc_macro` target that
builds independently. Workspace and path packages stay first-party targets.
Inspect the imported packages, then build and run the consumer:

```sh
struo query targets --kind rust_crate
struo query targets --kind rust_proc_macro
struo build apps/hello/hello
struo run apps/hello/hello
```

Prepare a metadata snapshot with Cargo before importing it into Struo. Refresh
it when dependency inputs change:

```sh
cargo metadata --format-version 1 --locked --offline > cargo-metadata.json
```

A raw Cargo metadata object is not sufficient: add `struo_snapshot` provenance
before importing it. A cross-compiled snapshot
also needs a host snapshot in `host_metadata_file`. Stale snapshots are
rejected during graph loading. The
[`cargo_dependencies` reference](/reference/prelude/cargo_dependencies)
documents the snapshot format and the feature and target filters.

### Use named dependency roles

Use named roles when a dependency has compile-time semantics that differ from
an ordinary Rust crate:

```toml
[[target]]
name = "hello"
kind = "rust_binary"
srcs = ["src/main.rs"]
deps = ["./greeting"]

[target.dependencies]
proc_macro_deps = ["./derive_greeting"]
link_deps = ["./native_support"]
```

`proc_macro_deps` accepts procedural macros built for the execution host.
`link_deps` accepts C providers such as [`c_library`](/reference/prelude/c_library)
and applies their libraries and linker options to final artifacts. Named roles
let Struo report a provider in the wrong role before analysis.

### Use build scripts and compiler settings

Rust targets can set `build_script` to compile and run a Cargo-style build
script before the main crate. Struo provides `OUT_DIR` and applies the
compiler configuration, environment, and linking directives the script prints.

Compiler flags, environment files, linker settings, crate aliases, and feature
selection are documented in each target kind reference. Query the schema before
choosing an attribute:

```sh
struo query schema rust_library
```

## Produce native mobile libraries

Use [`rust_mobile_library`](/reference/prelude/rust_mobile_library) when the
same sources feed both Apple and Android consumers:

```toml
[[target]]
name = "SharedRust"
kind = "rust_mobile_library"
deps = ["./SharedCore"]
srcs = ["src/shared/**/*.rs"]

[target.attrs]
crate_name = "shared_rust"
apple_target = "aarch64-apple-ios"
android_target = "aarch64-linux-android"
android_abi = "arm64-v8a"
android_api = 24

[[target]]
name = "SharedCore"
kind = "rust_mobile_library"
srcs = ["src/core/**/*.rs"]

[target.attrs]
crate_name = "shared_core"
apple_target = "aarch64-apple-ios"
android_target = "aarch64-linux-android"
android_abi = "arm64-v8a"
```

An Apple consumer requests a static library. An Android consumer requests a
shared library packaged for the configured
[Application Binary Interface](https://developer.android.com/ndk/guides/abis).
Android linking requires the
[Android Native Development Kit](https://developer.android.com/ndk), found
through `ANDROID_NDK_HOME` or `android_ndk`. Dependencies between
`rust_mobile_library` targets compile for whichever platform the consumer
requests.

## Troubleshooting

- If Cargo cannot resolve or download a source, fix the Cargo error and retry
  the Struo command.
- If a binary or example is absent, check its `required-features` and select
  those features on an explicit seed.
- A build script that invokes a host tool needs that tool in
  `build_script_tools`. The default list covers the tools that `-sys` packages
  conventionally use. When the tool on the search path is a mise shim, Struo
  passes the binary mise would run, since the shim does not work in the build
  script's cleared environment. A tool mise does not select for the workspace
  is left out.
- Tests and `struo run` start with a cleared environment and a private `HOME`.
  Name host variables a generated test needs in `test_env_inherit`, or in
  `env_inherit` on an explicit target.
- A test that reads `CARGO_BIN_EXE_<name>` or `CARGO_MANIFEST_DIR` with the
  `env!` macro pins the path at compile time, which breaks under sandboxing or
  remote execution. Read the variable at run time instead.
- Cargo configuration files take part in graph resolution. Keep the
  repository's source replacement and target configuration available when
  loading the graph.

## Limitations

- Graph resolution applies `path` and `git` entries of the workspace root's
  `[patch.crates-io]`, `[patch.<registry>]`, and URL-keyed `[patch]` tables,
  as Cargo does: a patched package replaces the original release wherever its
  version matches the requirement, including in dependencies of registry
  packages. `[replace]` and lockfile proposals for patched workspaces are not
  implemented. Import a provenance-bound metadata snapshot for these projects;
  Struo never invokes Cargo to substitute a native graph automatically.
- Dependency declarations with `artifact`, including inherited workspace
  declarations and combinations with `lib` or `target`, fail with
  `cargo.artifact_dependency`. Artifact compilation units are not approximated
  as ordinary library dependencies. Ordinary target-specific dependency tables
  remain supported.
- Nonempty `paths` and `[patch]` overrides in the captured `.cargo/config` or
  `.cargo/config.toml` fail with `cargo.config_override`. Remove those overrides
  or import a provenance-bound metadata snapshot rather than silently resolving
  a different dependency graph.
- Rust tests run only host-target executables. A cross-target test can be
  built, but running it needs a platform runner that the target kinds do not
  provide.
- `struo query affected-tests` selects tests from the directories a package's
  targets live in and the paths its Rust files name, not from what the
  compiler reported reading. A file a procedural macro or a test reaches
  through a path it never writes out in full selects nothing unless it sits
  in one of those directories.
- Only the `dev`, `test`, and `release` profiles are read. Custom profiles,
  `panic`, and `lto` settings are not applied. As in Cargo,
  objects leave out LLVM bitcode unless the profile enables `lto`, which keeps
  build outputs and the cache roughly half the size.
- Build scripts themselves compile without profile settings, so
  `build-override` reaches procedural macros and host crates but not the
  build script binaries.
- Compatibility attributes listed as unsupported in a target kind reference
  fail validation when set to a non-empty value.

## Local incremental compilation

Opt into managed workspace-local incremental state in the root `struo.toml`:

```toml
[local_execution_state]
enabled = true
max_size = "16GiB"
```

Choose a disk budget that fits the compiler state of the crates you rebuild
together. The 16 GiB above is an example. Editing a shared library can rebuild
dozens of crates. If their state exceeds the budget, Struo can evict one
crate's state to make room for another and leave nothing to reuse on the
next edit. Look for `evicting local execution state` with reason `disk_budget`
in the session log before increasing the budget.

Without this table, Struo keeps the stateless compiler command. Enabling the
feature requires a positive `max_size` and adds rustc's `-C incremental` option
to eligible compile actions before response-file generation.

The initial subset includes workspace `rlib` and binary compilation at any
optimization level, as Cargo's development profile does, without LTO or a
`release` configuration token. Both LLVM and the named `forge` backend support
this mode; arbitrary plugin paths remain stateless. Backend identity and plugin
contents participate in compatibility, so LLVM and Forge never reuse each
other's compiler state. Incremental state can reduce repeated compilation but
also adds cold-build and disk costs; measure your project's edit cycle.
Downloaded or materialized dependency sources, test compilation, proc macros,
other crate types and coverage stay stateless. Of the unstable `-Z` options,
only `next-solver`, `threads`, `share-generics`, `macro-backtrace`,
`track-diagnostics` and `unstable-options` keep a crate eligible, and their
values join the state's compatibility. Any other `-Z` option keeps the crate
stateless, because Struo cannot tell whether it changes how rustc manages
incremental state. Eligible
crates can consume proc-macro dependencies and build-script directives. Struo
includes the exact build-script stdout input digests in state compatibility
to track dynamic compiler options and environment. The Cargo resolver marks LTO
profiles ineligible even when it omits LTO from the emitted compiler flags.

Keep unmanaged incremental options out of `rustc_flags` when enabling this
mode. Struo rejects `-C incremental=...`, `-Cincremental=...`,
`--codegen incremental=...`, `--codegen=incremental=...`, and equivalent
spellings, including empty values. Opaque user response files also fail this
check because they could hide a conflicting option. Remove those flags and
configure `[local_execution_state]` instead.

Source edits and dependency artifact byte changes retain the same state
family. Struo fingerprints compiler identity and driver libraries,
profile flags, features, environment, dependency identities and paths, and
the compiler argument shape to detect incompatible configuration changes.
Only the explicit compiler environment contributes; unrelated inherited log,
state and cache directory variables do not reset managed state. Compiler
identity uses cached file probes rather than hashing the entire sysroot tree.
Source and dependency artifact content digests remain ordinary action inputs,
outside the state compatibility fingerprint. Rustc validates which internal
incremental work it can reuse.

Mutable state stays private to each checkout. Struo keeps successful stateful
results and their dependent targets in the machine's local cache and never
publishes them to a remote cache; it can still retrieve or publish pure
prerequisites through the shared cache. Another checkout of the project on the
same machine, such as a Git worktree or a fresh clone, reuses those results for
the same sources instead of compiling them, and so do the targets that depend
on them.

On `rustc 1.98` and later, stateful workspace compiles remap the working
directory with `-Z remap-cwd-prefix=.` instead of embedding the checkout path
in `--remap-path-prefix`, and mark their incremental state portable. On
non-nightly toolchains where `RUSTC_BOOTSTRAP` is not already set, Struo sets
`RUSTC_BOOTSTRAP` for that crate together with `-Z allow-features=` so crate
sources still cannot enable unstable `#![feature(...)]` attributes. When a new
checkout makes its first edit to a crate that has no local incremental state
yet, Struo clones the incremental state from an idle compatible checkout on the
same machine (using copy-on-write reflinks when the filesystem supports them,
falling back to file copies and never sharing mutable files across checkouts).
If no idle compatible checkout is available, or on `rustc` older than 1.98,
that first edit compiles from empty state and writes local state for later
edits. Dependents wait for successful execution and
input validation rather than consuming provisional compiler metadata. Stable
regular-file outputs can then release eligible consumers while Struo captures
them into the local cache. The producer keeps its output locks and resource
reservation through capture, and Struo rechecks digests and inputs before
publishing its result. Executables can consume completed library outputs before
the library target finishes sealing its cache results. Stable generated
directories become available after their producing action finishes, with
cached directories restored before use. Independent crates still compile
concurrently within the resource pool. A stateful output that no other action
in the build consumes, such as a final executable, is stored in the local cache
uncompressed. This takes more disk than a compressed copy but finishes sooner
after each edit, and Struo still restores the file if it is deleted or changed.

This mode requires local execution on Linux or macOS and a supported sandbox
policy. Compiler descendants must preserve inherited lease descriptors and
finish writing before reporting success. Leases prevent a later invocation
from reusing state while a surviving compiler still writes after the CLI exits.
This is a cooperative command contract, not isolation from hostile commands.
Unsupported combinations fail closed. If private producer outputs are evicted
before safe recovery, Struo asks you to run the build again rather than reuse
unverified results. The disk budget controls reservations and retention, not
a hard quota on compiler writes. See the
[configuration reference](/reference/manifest#local-execution-state).
Warm-edit performance parity with Cargo has not been established.

## Target kinds

- [`cargo_workspace`](/reference/prelude/cargo_workspace)
- [`cargo_dependencies`](/reference/prelude/cargo_dependencies)
- [`rust_library`](/reference/prelude/rust_library)
- [`rust_binary`](/reference/prelude/rust_binary)
- [`rust_test`](/reference/prelude/rust_test)
- [`rust_proc_macro`](/reference/prelude/rust_proc_macro)
- [`rust_crate`](/reference/prelude/rust_crate)
- [`rust_mobile_library`](/reference/prelude/rust_mobile_library)

## Next steps

- [Caching](/guide/scripted/caching): share build results across machines
  with a remote cache.
- [Testing and Scheduling](/guide/graph/testing): select and schedule tests
  across the graph.
- [Android](/guide/graph/android) or [Apple Apps and Libraries](/guide/graph/apple):
  consume a Rust library from a mobile application once that app builds on
  its own.
- [Memory](/guide/memory/): inspect the durable context Struo records for
  builds and tests.
