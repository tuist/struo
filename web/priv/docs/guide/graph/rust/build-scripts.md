# Rust build scripts

Some crates compile with the help of a `build.rs`, a program that runs first to generate code or find a library. Struo runs these for you, and most need no setup. This page is for the ones that do, because they need a tool, a library or a file that Struo doesn't know about.

## Give a build script a tool

If a build script starts a tool that isn't found,
name the tool in `build_script_tools` on the `cargo` target. This replaces the
default list, which is `cmake`, `nasm`, `perl`, `pkg-config`, `protoc`, and
`python3`. If a crate needs a library from the system,
[declare it for that crate](#give-one-crate-a-library).

## Give one crate a library

Some crates need a library that isn't installed on every computer. Struo can download it
and give it to that crate's build script, and to nothing else. This example uses musl, a
C library for Linux. It adds a crate named `audit` to the workspace from
[Build without installing Rust](/guide/graph/rust#build-without-installing-rust):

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

## What rebuilds a crate

As in Cargo, a crate compiles again when a file the compiler read changes,
including files embedded with `include_str!`. A build script runs again when a
path it prints with `rerun-if-changed` changes. That includes Git's `HEAD` and
branch files, also in a Git worktree, and files outside the workspace. If it prints none, any file in its package
counts. A file or directory whose path is [written in the script](#build-scripts-that-read-files-outside-their-package)
always counts. In a sandbox or on a remote worker, any file in the package counts for the
crate too.

## Build scripts that read files outside their package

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

## Build scripts that read sibling packages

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

## Read next

- [Tools](/guide/tools): give any target a library or tool without installing it.
- [`cargo_workspace` reference](/reference/prelude/cargo_workspace): look up every setting.
