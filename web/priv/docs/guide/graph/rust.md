# Rust and Cargo

Struo reads `Cargo.toml` and turns each library, program and test suite in your workspace into a target of its own. You can build and test them without extra configuration, and an edit to one crate recompiles only that crate and the ones that depend on it. You keep adding dependencies with Cargo.

## Prerequisites

[Install Struo](/guide/getting-started#installation),
and the Rust compiler your project uses. The `struo` crate on crates.io is an
unrelated project, so don't add it to `Cargo.toml`.

```sh
rustc --version
```

Programs and tests also need the linker you already use with Cargo. On x86_64
Linux, Struo can
[download Rust for you](#build-without-installing-rust).

## Start from an existing Cargo project

The examples use a package named `wordcount` with a library, a program, and one
test. Run the commands next to your root `Cargo.toml`:

```sh
struo build
struo query targets
```

The build compiles your crates and their dependencies. The second command lists
the [targets](/guide/concepts#target) Struo found:

```text
targets:
  cargo (cargo_workspace) [build]
    tool rust: rustc
  cargo_wordcount (rust_library) [build]
    tool rust: rustc
  cargo_wordcount_unit_tests (rust_test) [build, test, test-discovery]
    tool rust: rustc
  cargo_wordcount_doc_tests (rust_test) [build, test, test-discovery]
    tool rust: rustc
  cargo_wordcount_bin_wordcount (rust_binary) [build, run]
    tool rust: rustc
  cargo_wordcount_bin_wordcount_unit_tests (rust_test) [build, test, test-discovery]
    tool rust: rustc
```

Each target has a name, a kind, and the commands it accepts. The `tool` lines name the
programs Struo calls to build it.

Build first. When a project has dependencies, Struo learns its targets during the
first build, and a query before that asks you to build.

Run the tests, including the examples in your documentation:

```sh
struo test
```

```text
struo: ran 3 test batches across 3 local workers, 3 passed, 0 failed, 530 ms
  cargo_wordcount_bin_wordcount_unit_tests: 0 passed, 0 failed, 0 skipped (0 total)
  cargo_wordcount_unit_tests: 1 passed, 0 failed, 0 skipped (1 total)
  cargo_wordcount_doc_tests: 1 passed, 0 failed, 0 skipped (1 total)
```

Run the program by its target name:

```sh
struo run cargo_wordcount_bin_wordcount
```

Struo prints a summary, then what the program printed. If the program fails,
Struo quotes its output and gives the path of the log. The program starts again
on every run.

### Confirm caching

Build again without changing anything:

```sh
struo build
```

Look for `cached` beside each crate. Change a source file and Struo can still
reuse crates that don't depend on it.

### Share a Rust build cache with CI

To reuse a crate that CI compiled, [share a cache](/guide/infrastructure#share-results-across-machines)
and run `struo build` on both machines with the same inputs and platform.
Struo can reuse a passing test result too. You don't need to copy Cargo's
`target` directory between machines.

Copies of the repository in other directories share these results. One case needs
care: if a procedural macro or a build script puts the absolute path of your
checkout into the code it generates, another copy can reuse a result that names
the first one. Read such paths when the program runs instead.

[CI](/guide/ci) shows how to share results with your team.

## Work with one target

Copy a name from `struo query targets`. Names contain the package and the kind of
Cargo target, so a program is `cargo_<package>_bin_<program>`:

```sh
struo build cargo_wordcount_bin_wordcount
struo test cargo_wordcount_unit_tests
struo run cargo_wordcount_bin_wordcount -- "some text"
```

Everything after `--` goes to the program. The built program is at
`.struo/out/cargo_wordcount_bin_wordcount/wordcount`.

To list one kind, add `--kind`:

```sh
struo query targets --kind rust_binary
```

`struo test` runs the tests of your own packages. Add `--all` to include the
tests of dependencies. A separate Cargo project under the root `tests/`
directory, such as a fixture, isn't picked up. Declare a target for it if it
needs its own build.

A program with `required-features` appears only when you
[select those features](#select-features-or-a-compilation-target).

## Manage dependencies

Add a dependency with Cargo, then build:

```sh
cargo add itoa
struo build
```

Struo uses the versions in your `Cargo.lock` as long as they fit your
`Cargo.toml`, and downloads the crates itself. It never changes your `Cargo.toml` or `Cargo.lock`. Without a lockfile,
Struo chooses versions for each build and doesn't write them down. To make every
build use the same ones, [pin them with `struo lock`](#pin-crate-versions).

The first build after a change can use the network. `path` dependencies, Git
dependencies, and `[patch]` tables in the root `Cargo.toml` work as they do in
Cargo. Three less common settings stop the build with an error:

- `[replace]`. Use `[patch]` instead.
- `paths` or `[patch]` in `.cargo/config.toml`. Move the patch to the root
  `Cargo.toml`.
- Dependencies that set `artifact`. Keep building those packages with Cargo.

If your crates come from a directory configured with
[source replacement](https://doc.rust-lang.org/cargo/reference/source-replacement.html),
keep it inside the project and free of symbolic links.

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

The first run imports the versions in `Cargo.lock`. After that, Struo reads
`struo.lock` for that workspace. Keep `Cargo.lock` if you still use Cargo.
The two tools can choose different versions.

A build uses only pinned versions and never writes them. When you add a
crate or change a requirement that the pins no longer satisfy, the build stops
and asks you to run `struo lock`.

| Command | What it does |
| --- | --- |
| `struo lock` | Adds missing crates, removes unused ones and those of deleted projects, and moves a pin only when a manifest or another crate rejects it |
| `struo lock --update` | Moves every crate to the newest version that the manifests and the other crates accept |
| `struo lock --update serde` | Moves `serde`, and other crates only when it needs them to move |
| `struo lock --update serde@1.0.228` | Moves `serde` to that version |
| `struo lock --check` | Writes nothing and fails when the pins are out of date, for CI |

Every command prints the versions it moved. When two branches move
the same crate, Git reports a conflict in that crate's file: keep the versions
from both sides and run `struo lock`, which removes the ones you do not need.

If a bot changes only `Cargo.lock`, `struo lock --check` won't flag the
difference. To update a crate in Struo too, run `struo lock --update serde`,
replacing `serde` with the crate's name.

Keep using `Cargo.lock` if your workspace sets `metadata_file` or `vendor_dir`,
or takes one crate version from two sources. `struo lock` can't pin those. A
`cargo_dependencies` target that sets either keeps the versions of its snapshot.

## Build with the release profile

To build an optimized program, use `--config token=release`. Struo applies the
settings it supports from Cargo's `release` profile:

```sh
struo build --config token=release
struo run --config token=release cargo_wordcount_bin_wordcount
```

Struo keeps development and release results separate, so it can reuse earlier
builds when you switch back.

### Profiles and native build parallelism

Struo reads the `dev`, `test`, and `release` profiles, with their per-package
overrides. It applies `opt-level`, `debug`, `debug-assertions`,
`overflow-checks`, `codegen-units`, and `strip`.

Struo doesn't apply custom profiles or the `panic` setting. Setting `lto`
can change what the compiler saves, but doesn't enable Cargo's link-time
optimization. If you need those settings, use `cargo build --release` or
`cargo build --profile <name>` for a custom profile.

`build-override` applies to procedural macros and the crates they use, not to
build scripts.

A build script that uses `cc`, `cmake`, or `autotools` compiles with four jobs at
a time. Set `build_script_jobs` in the
[Cargo settings](#select-features-or-a-compilation-target) to change that.

## Choose how much configuration to own

Everything so far works without a Struo file. Add one only when you need it, and
stop at the first step that is enough:

1. Declare the `cargo` target to choose features, a platform, or how tests run.
   Cargo still describes your packages. The next section shows how.
2. [Declare more targets](#declare-targets) for code Cargo doesn't describe, such
   as a C library.
3. [Write your own target kind](/guide/syntax#write-your-own-target-kind)
   when several targets need something no built-in kind does.

## Select features or a compilation target

To change how Struo reads your project, create `struo.star` next to the root
`Cargo.toml`:

```starlark
cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml"],
    resolver_inputs = [
        "Cargo.toml",
        "Cargo.lock",
        "**/Cargo.toml",
        ".cargo/config.toml",
    ],
    features = ["wordcount/extra"],
)
```

`resolver_inputs` lists the files Struo reads to find your crates. Each feature
is written as `package/feature`. The packages and dependencies still come from
`Cargo.toml`, so don't repeat them here.

To compile for another platform, install its Rust target and linker, then set
`target` in the same call:

```starlark
target = "aarch64-unknown-linux-gnu",
```

```sh
rustup target add aarch64-unknown-linux-gnu
struo build
```

You can build programs and tests for another platform, but `struo run` and
`struo test` need the platform you are on.

The [`cargo_workspace` reference](/reference/prelude/cargo_workspace) lists every
setting. The sections below add settings to this same target.

### Give tests what they need

Tests and `struo run` start with an almost empty environment and a private `HOME`.
If a test needs a variable from your shell, name it:

```starlark
test_env_inherit = ["DATABASE_URL"],
test_cacheable = False,
```

`test_cacheable = False` runs the tests every time. Use it when they depend on
something Struo can't see, such as a database or an installed tool.

Read `CARGO_BIN_EXE_<name>` and `CARGO_MANIFEST_DIR` in a test with
`std::env::var`. The `env!` macro fixes the path when the test compiles, which
fails when the test runs in a sandbox or on another machine.

### Cargo compiler flags

Struo reads compiler flags from `.cargo/config.toml` next to the root
`Cargo.toml`, and from the environment. The first of these that is set wins:

1. `CARGO_ENCODED_RUSTFLAGS`
2. `RUSTFLAGS`
3. `target.<triple>.rustflags`, together with matching
   `target.'cfg(...)'.rustflags`
4. `build.rustflags`

An empty `RUSTFLAGS` counts as set, so it turns off the flags in the file. When
you set `target`, the flags don't reach build scripts and procedural macros, as
in Cargo. Set `dep_rustc_flags` on the `cargo` target to add flags to
dependencies only.

Struo doesn't read Cargo configuration from parent directories or your home
directory. Copy the flags you need into the project's file.

## Keep Cargo commands

To keep typing Cargo commands, put `struo` in front of them and `--` after `cargo`. Struo
then handles `build` and `test`. These accept `--quiet`,
`--locked`, `--offline`, `--frozen`, and `--manifest-path Cargo.toml`. Every other
command, including `cargo build --release`, `cargo check`, and `cargo clippy`,
runs the Cargo you have installed.

```sh
struo cargo -- test
```

See [`struo cargo`](/reference/cli/cargo).

## Run only the affected tests

Pass the files you changed:

```sh
struo test --changed-path src/lib.rs
```

Struo runs the tests of that package and of every package that depends on it.
[Test Selection](/guide/graph/test-selection) covers pull requests and CI.

### Which files select a package's tests

These changes select a package's tests:

- a Rust file in the package;
- a file in a directory that holds one of its Cargo targets, such as `src/`,
  `tests/`, or `examples/`;
- its `Cargo.toml` or `Cargo.lock`, Cargo configuration, or `rust-toolchain`
  file;
- any other file whose path is written in the test's Rust code, such as
  `"docs/reference/cli.md"` or `"fixtures/**/*.json"`.

A test can be missed when it reads a file whose path is put together while it
runs, as in `dir.join("fixtures").join(name)`, or when a procedural macro reads a
directory by convention. Keep those files under `tests/`, or write the directory
as one path in the code.

## Build without installing Rust

Struo can download the Rust compiler, Cargo and a linker, so a new computer or a CI job
can build without installing them first. This works on x86_64 Linux with Bubblewrap and
user namespaces.

To try it, create a workspace with one program in a new directory. You don't need Cargo
for this:

```sh
mkdir -p app/src
printf '[workspace]\nmembers = ["app"]\nresolver = "2"\n' > Cargo.toml
printf '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n' > app/Cargo.toml
printf 'fn main() { println!("Hello from Rust"); }\n' > app/src/main.rs
printf 'version = 3\n[[package]]\nname = "app"\nversion = "0.1.0"\n' > Cargo.lock
```

Save this as `struo.star` at the workspace root:

```starlark
system_dependency(name = "rust", package = "rust-1.82.0")

cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml", "Cargo.lock"],
    resolver_inputs = ["Cargo.toml", "Cargo.lock", "**/Cargo.toml"],
    toolchain = "rust",
)
```

Run the program and read its output:

```sh
struo run cargo_app_bin_app
cat .struo/out/cargo_app_bin_app/run/stdout.log
```

You should see `Hello from Rust`. Start the program with `struo run`, because it needs
libraries that come with the downloaded compiler and aren't installed on your computer.

If your root `rust-toolchain.toml` pins `channel = "1.82.0"`, use
`package = "rust"` to keep the version in one place.

Leave out `toolchain` and install Rust yourself when you need another version or
platform, extra components or targets, or remote execution. Do the same on a computer
that already has a Nix store, such as one with NixOS, where Struo stops with an error.

## Work with build scripts

Build scripts run without extra setup. If one starts a tool that isn't found,
name the tool in `build_script_tools` on the `cargo` target. This replaces the
default list, which is `cmake`, `nasm`, `perl`, `pkg-config`, `protoc`, and
`python3`. If a crate needs a library from the system,
[declare it for that crate](#give-one-crate-a-library).

### Give one crate a library

Some crates need a library that isn't installed on every computer. Struo can download it
and give it to that crate's build script, and to nothing else. This example uses musl, a
C library for Linux. It adds a crate named `audit` to the workspace from
[Build without installing Rust](#build-without-installing-rust):

```sh
mkdir -p audit/src
printf '[package]\nname = "audit"\nversion = "0.1.0"\nedition = "2021"\n' > audit/Cargo.toml
printf '[workspace]\nmembers = ["app", "audit"]\nresolver = "2"\n' > Cargo.toml
printf '\n[[package]]\nname = "audit"\nversion = "0.1.0"\n' >> Cargo.lock
```

Only `audit` needs musl. Add this to the `cargo_workspace` call in
`struo.star`, right after `toolchain = "rust"`, to give `audit` access to the
library:

```starlark
    bind = {"audit": {"MUSL_ROOT": "musl"}},
```

Then declare musl at the end of the file:

```starlark
system_dependency(name = "musl", package = "musl-1.2.5-x86_64-linux")
```

Save this as `audit/build.rs` to record the library size at build time:

```rust
use std::{env, path::PathBuf};

fn main() {
    let root = PathBuf::from(env::var_os("MUSL_ROOT").unwrap());
    let bytes = root.join("lib/libc.a").metadata().unwrap().len();
    println!("cargo:rustc-env=LIBC_BYTES={bytes}");
}
```

Save this as `audit/src/main.rs`:

```rust
fn main() {
    println!("libc.a: {} bytes", env!("LIBC_BYTES"));
}
```

Build each crate through Struo. Cargo alone doesn't read `struo.star`.

```sh
struo build cargo_app_bin_app
struo run cargo_audit_bin_audit
cat .struo/out/cargo_audit_bin_audit/run/stdout.log
```

The `app` build skips musl. The `audit` build fetches or restores it and the program
prints `libc.a: 3080482 bytes`. Only `audit/build.rs` receives `MUSL_ROOT`.

A bound build script runs isolated. It sees the Rust compiler, the C
compiler with its headers and libraries, the tools in `build_script_tools`,
and its bound dependencies, but nothing else on your `PATH`. On Linux the
build script can compile C code, as crates like `openssl-sys` do.

You can bind any crate in `Cargo.lock` by name, including one from crates.io, and every
package with that name gets the binding. Struo rejects a misspelled name when it loads the workspace. A
registry crate that turns out to have no build script is reported when it
is built.

### What rebuilds a crate

As in Cargo, a crate compiles again when a file the compiler read changes,
including files embedded with `include_str!`. A build script runs again when a
path it prints with `rerun-if-changed` changes. That includes Git's `HEAD` and
branch files, also in a Git worktree, and files outside the workspace. If it prints none, any file in its package
counts. In a sandbox or on a remote worker, any file in the package counts for the
crate too.

### Build scripts that read files outside their package

In a sandbox or on a remote worker, a build script sees only the files Struo
knows about. Struo finds paths written in the script, such as `"../../proto"`. If
the script puts a path together another way, name the package and the files,
relative to the workspace root:

```starlark
build_script_data = {"api-types": ["proto/**"]},
```

The same setting makes a change to those files select the package's tests. In a
workspace that downloads crates, Struo can reject it with `not a workspace
package with a build script`. If you see that, write the path in the script
instead.

### Build scripts that read sibling packages

Some downloaded crates have a build script that reads the source of another
crate. Name the files it needs:

```starlark
build_script_sources = {
    "shader-backend@0.1.0": {
        "../graphics/src/scene.rs": "graphics@0.2.2/src/scene.rs",
        "../graphics/src/color.rs": "graphics@0.2.2/src/color.rs",
    },
},
```

The table name is the crate with the build script. On each line, the left side is
where the script looks, starting with `../`. The right side is the crate, its
exact version, and the file. List single files, because patterns aren't accepted.

## Declare targets

Describe a target yourself when Cargo doesn't, such as a Rust program that links
a C library, or a crate without a `Cargo.toml`. These targets can sit beside a
Cargo project.

### Declare a library, binary, and test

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

Name the target when you build. A plain `struo build` doesn't pick up targets like
these, and `struo build --all` builds every one of them.

[`rust_library`](/reference/prelude/rust_library),
[`rust_binary`](/reference/prelude/rust_binary), and
[`rust_test`](/reference/prelude/rust_test) list the settings, including compiler
flags, program arguments, environment variables, data files, and a
`build_script`.

### Use named dependency roles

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

### Use crates from targets you declare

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
`struo lock` to [pin the crates](#pin-crate-versions).

### Import a checked dependency snapshot

To build from crate sources kept in the repository, set `metadata_file` on
[`cargo_dependencies`](/reference/prelude/cargo_dependencies#import-a-checked-snapshot).
You have to refresh that file every time `Cargo.toml` or `Cargo.lock` changes, so
prefer `struo lock` when you can.

## Produce native mobile libraries

[`rust_mobile_library`](/reference/prelude/rust_mobile_library) builds one Rust
library for both Apple and Android apps:

```starlark
rust_mobile_library(
    name = "SharedRust",
    srcs = ["src/**/*.rs"],
    crate_name = "shared_rust",
    apple_target = "aarch64-apple-ios",
    android_target = "aarch64-linux-android",
    android_abi = "arm64-v8a",
    android_api = 24,
)
```

List it in the `deps` of an [Apple](/guide/graph/apple) or
[Android](/guide/graph/android) target. Each app builds only the version it
needs. Android needs the [Native Development Kit](https://developer.android.com/ndk),
found through `ANDROID_NDK_HOME` or the `android_ndk` setting.

## Local incremental compilation

When you edit a crate you have built before, Struo lets the compiler reuse its own
work from the last build, as Cargo does. You don't have to turn it on. Struo first
looks for a result your team or CI already built, and compiles only when there is
none.

The first build of a crate compiles in full and shares the result. When it ends, Struo
on Linux compiles your crates once more in the background, so the compiler has its earlier
work ready for your first edit. Edits then compile only what they affect.

The background run has the lowest priority and pauses while other programs need the
processor, such as a build in another checkout. It stops when you build the same checkout
again, and works for ten minutes at most. Checkouts that share a local cache take turns.
If you edit a crate before Struo finishes it, that edit compiles in full. To turn the
background run off, set the `STRUO_WARM_UP` environment variable to `0`.

On macOS the background run is off, because it can't pause there and can slow builds in
other checkouts. Set `STRUO_WARM_UP` to `1` to turn it on.

What the compiler builds from its earlier work can differ from a full compile in its
bytes, so those results, and what is built from them, stay on your computer. CI, builds
with `--remote` and builds in a sandbox always compile in full and share what they
build.

This applies to development builds of your own libraries and programs, on Linux and
macOS. It doesn't apply to release builds, tests, or dependencies. Struo compiles in
full when your compiler flags set `-C incremental` or when another build of the same
workspace is using the compiler's earlier work.

If you save a source while it compiles, the build finishes, but Struo doesn't cache
that crate, because the result could mix both versions. The next build compiles it
again.

The files are in `.struo/` and take up to about 10 GiB in each workspace. Struo
removes the ones you used longest ago first, and compiles in full if the disk is
nearly full. To turn this off, add this to `struo.star`:

```starlark
local_execution_state(enabled = False)
```

To choose another size, set `max_size`. The
[manifest reference](/reference/manifest#local-execution-state) explains what else
that changes.

## Choose a codegen backend

This is experimental. [Forge](https://forge.prismsdk.dev/) can replace LLVM in
development builds. Install Forge with a backend for your exact Rust version, then
add it to the `cargo` target:

```starlark
codegen_backend = "forge",
codegen_backend_overrides = {"unsupported_package": "llvm"},
```

`codegen_backend` also accepts the path of another backend. Use
`codegen_backend_overrides` for crates the backend can't compile, because Struo
doesn't retry them with LLVM. Build scripts and procedural macros always use LLVM.

Struo looks for Forge in `~/.forge`, `FORGE_HOME`, or `FORGE_BACKEND`. For one
large crate, `FORGE_CODEGEN_THREADS=4 struo build <target>` can help, and can slow
down everything else that compiles at the same time.

These builds run only on your computer, without coverage or link-time
optimization. Keep LLVM for releases and debugging until you have tested your
project with Forge.

## Read next

- [Run Tests](/guide/graph/testing): read failures and run a single test.
- [Tools](/guide/tools): give any target a library or tool without installing it.
- [CI](/guide/ci): share results between CI and your team.
