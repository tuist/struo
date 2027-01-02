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

Build first. When a project downloads crates, Struo learns its targets during the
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
2. [Declare more targets](/guide/graph/rust/targets) for code Cargo doesn't describe, such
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
[Test selection](/guide/graph/test-selection) covers pull requests and CI.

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

## Read next

- [Rust build scripts](/guide/graph/rust/build-scripts): give a `build.rs` the tools, libraries and files it needs.
- [Rust targets](/guide/graph/rust/targets): declare code that Cargo doesn't describe.
- [Rust incremental compilation](/guide/graph/rust/incremental): see why an edit compiles quickly, and what that stores.
- [CI](/guide/ci): share results between CI and your team.
