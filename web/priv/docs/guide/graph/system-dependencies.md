# System Dependencies

If one target needs a tool or library, declare it in `struo.toml` and give
that target access to it. Other targets can build without waiting for the
download. You don't need to install the dependency globally.

Try it with musl, a C library for Linux. You'll download it, restore it from
cache, then use it in a build. You can follow along on macOS or Linux because
the examples inspect the library without linking it into a host program.

## Declare the package once

Start in a new directory with Struo on your `PATH` and an internet connection.
You don't need Nix or a cache account.

```sh
mkdir system-deps
cd system-deps
struo edit materialize-example system_dependency system-dependency-minimal
```

The starter creates just `struo.toml`. The name `musl` is what other targets
use. `attrs.package` selects the exact library version and platform:

```toml
[[target]]
name = "musl"
kind = "system_dependency"
attrs.package = "musl-1.2.5-x86_64-linux"
```

Build it and check that you have the static library:

```sh
struo build musl
ls .struo/out/musl/root/lib/libc.a
```

## Check reuse

Remove the extracted copy, leaving the cache intact. Run the same build again:

```sh
rm -r .struo/out/musl/root
struo build musl
ls .struo/out/musl/root/lib/libc.a
```

Look for `cache hit` and the same file. Struo restored the library. You can
now use it from any of the examples below. Each starts in `system-deps` and
works independently of the others.

## Shell scripts

Save this as `check.sh`. Declare `musl` by name. Struo sets `$MUSL_ROOT`
to the library directory for this script only. The `output` line tells
Struo what to restore on a cache hit.

```sh
#!/bin/sh
# struo tool "musl"
# struo output "report.txt"
set -eu
test -s "$MUSL_ROOT/lib/libc.a"
echo 'Found libc.a' > report.txt
```

Run it twice, deleting just the report in between. On Linux, scripts with
tool bindings require Bubblewrap and user namespaces.

```sh
struo exec -- /bin/sh check.sh
rm report.txt
struo exec -- /bin/sh check.sh
cat report.txt
```

The second run restores `Found libc.a`. Change the message and run again:
the script reruns, but the library stays cached. To run the script every
time, add `# struo uncached` below the first line. See [script caching](/guide/scripted/caching#use-a-tool-from-the-build-graph).

## Cargo

The whole workspace needs a compiler. One crate might also need a library
in `build.rs`. Keep crate dependencies in `Cargo.toml` and declare these
two requirements at different levels in `struo.toml`.

### Build without installing Rust

On x86_64 Linux with Bubblewrap and user namespaces, start in a new directory.
Create a workspace with one program. You don't need Cargo to create it:

```sh
mkdir -p app/src
printf '[workspace]\nmembers = ["app"]\nresolver = "2"\n' > Cargo.toml
printf '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n' > app/Cargo.toml
printf 'fn main() { println!("Hello from Rust"); }\n' > app/src/main.rs
printf 'version = 3\n[[package]]\nname = "app"\nversion = "0.1.0"\n' > Cargo.lock
```

Save this as `struo.toml` at the workspace root:

```toml
[[target]]
name = "rust"
kind = "system_dependency"
attrs.package = "rust-1.82.0"

[[target]]
name = "cargo"
kind = "cargo_workspace"
srcs = ["Cargo.toml", "Cargo.lock"]
attrs.resolver_inputs = ["Cargo.toml", "Cargo.lock", "**/Cargo.toml"]
attrs.toolchain = "rust"
```

Run the program and read its output:

```sh
struo run cargo_app_bin_app
cat .struo/out/cargo_app_bin_app/run/stdout.log
```

You should see `Hello from Rust`. Struo downloads and caches the compiler,
Cargo and linker before loading the workspace. Use `struo run` because the
binary needs the same private libraries at runtime. Your shell stays unchanged.

If your root `rust-toolchain.toml` pins `channel = "1.82.0"`, use
`attrs.package = "rust"` to keep the version in one place. This first
distribution supports the minimal profile without extra components or targets.
It runs locally. For other versions, platforms or remote execution, omit
`attrs.toolchain` and use an installed toolchain. The same applies on hosts
that already have a Nix store, such as NixOS: Struo stops with an error
instead of hiding the store.

### Give one crate a library

Add a second crate to the same sample workspace:

```sh
mkdir -p audit/src
printf '[package]\nname = "audit"\nversion = "0.1.0"\nedition = "2021"\n' > audit/Cargo.toml
printf '[workspace]\nmembers = ["app", "audit"]\nresolver = "2"\n' > Cargo.toml
printf '\n[[package]]\nname = "audit"\nversion = "0.1.0"\n' >> Cargo.lock
```

Only `audit` needs musl. Append this to `struo.toml`, right after
`attrs.toolchain = "rust"`. The first line gives `audit` access to the
library. The rest declares the same package you tried earlier.

```toml
attrs.bind.audit = { MUSL_ROOT = "musl" }

[[target]]
name = "musl"
kind = "system_dependency"
attrs.package = "musl-1.2.5-x86_64-linux"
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

Build each crate through Struo. Cargo alone doesn't read `struo.toml`.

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
build script can compile C code, as crates like `openssl-sys` do. You can bind any crate in `Cargo.lock` by name, such as a registry
crate like `openssl-sys`, and every package with that name gets the
binding. Struo rejects a misspelled name when it loads the workspace. A
registry crate that turns out to have no build script is reported when it
is built.

## Xcode

On a Mac with Xcode, create a separate sample project so you can keep your
original manifest. Copy the same library declaration into the new project:

```sh
mkdir apple
cd apple
struo edit materialize-example xcode_workspace xcode-generated-source-e2e
```

Append this to `apple/struo.toml`. The first line belongs to the starter's
existing `[target.attrs]` section. It names the target and the Run Script
phase that needs the library.

```toml
bind.Generated."Generate greeting" = { MUSL_ROOT = "musl" }

[[target]]
name = "musl"
kind = "system_dependency"
attrs.package = "musl-1.2.5-x86_64-linux"
```

In `Generated.xcodeproj`, open **Generated → Build Phases → Generate greeting**.
Keep its output file and replace the phase script with:

```sh
set -eu
test -s "$MUSL_ROOT/lib/libc.a"
echo 'public let generatedGreeting = "Found libc.a"' > "$SCRIPT_OUTPUT_FILE_0"
```

Save the project. From `apple`, build through Struo and inspect the Swift
file the phase generated:

```sh
struo build Generated
cat .struo/out/Generated/Generated.swift
cd ..
```

You should see `Found libc.a` in the Swift constant. Other phases don't
receive `MUSL_ROOT`.

A bound phase runs isolated, without your `PATH` or other environment
variables, so this script uses only shell built-ins. Bind every tool the
phase calls. To give a dependency to the same phase in every target, use
`*` as the target name. An entry for a specific target overrides the `*`
entry for the same variable.

## Starlark

To include the library in a custom build output, save this as `bundle.star`
in `system-deps`. It copies one file from the dependency into the result.

```python
def _bundle(ctx):
    root = ctx["deps"][0]["artifact_root"]
    out = declare_output("libc.a")
    copy_path(root + "/lib/libc.a", out)
    return {"default_output": out}

bundle = target_kind(
    deps = [dep("deps", ["artifact"])],
    verbs = [verb("build", ["default"])],
    impl = _bundle,
)
```

Append this to the original `struo.toml`:

```toml
[modules]
paths = ["bundle.star"]

[[target]]
name = "sdk"
kind = "bundle"
deps = ["./musl"]
```

Build the bundle and compare it with the original. `cmp` prints nothing
when the files match.

```sh
struo build sdk
cmp .struo/out/musl/root/lib/libc.a .struo/out/sdk/libc.a
```

## Use your own dependency

Run `struo query schema system_dependency` to see the available `package`
values. If the package isn't listed, you can pin one that Nixpkgs builds for
Linux. You don't need Nix for this example, which runs `protoc` on x86_64
Linux with Bubblewrap and user namespaces.

Nixpkgs publishes a small `.narinfo` file for each package. It holds the
package's checksum and the names of the packages it needs. Save this as
`pin.sh` in a new directory. It collects those files for one package and
everything it needs:

```sh
#!/bin/sh
set -eu
queue=$1
mkdir -p "$2"
while [ -n "$queue" ]; do
  next=
  for hash in $queue; do
    file=$2/$hash.narinfo
    [ -f "$file" ] && continue
    curl -fsS "https://cache.nixos.org/$hash.narinfo" -o "$file"
    next="$next $(sed -n 's/^References: //p' "$file" | tr ' ' '\n' | cut -c1-32 | tr '\n' ' ')"
  done
  queue=$(echo $next)
done
```

The first argument is the start of the package's store path, the 32 characters
after `/nix/store/`. With Nix installed, you can print that path with
`nix eval --raw nixpkgs/<revision>#protobuf.outPath`. This one is
Protobuf 36.2:

```sh
sh pin.sh s5rrfadz0qb4j7qz3m156clrcbri5a6l nix/protobuf
```

Commit those files. They are the pin, so review them as you would a lockfile.
Then declare the package in `struo.toml`:

```toml
[[target]]
name = "protobuf"
kind = "system_dependency"
srcs = ["nix/protobuf/*.narinfo"]
```

Save this as `generate.sh`:

```sh
#!/bin/sh
# struo tool "protobuf"
# struo output "version.txt"
set -eu
"$PROTOBUF_ROOT/bin/protoc" --version > version.txt
```

Run it and read the result:

```sh
struo exec -- /bin/sh generate.sh
cat version.txt
```

You should see `libprotoc 36.2`. The script saw Protobuf and its libraries
under `/nix/store`, but nothing was installed there. Struo caches each one
separately, so another tool that uses the same C library doesn't download it
again. You can also name the target in a Cargo crate's `bind`, as you did with
musl.

Packages that need other packages run on Linux only. On macOS, or for a
package that no cache serves, use a package without references or
[build it on a remote worker](/reference/modules/#build-a-frozen-derivation-on-a-remote-worker).
The [reference](/reference/modules/#system-dependencies) covers mirrors and
files that describe several packages.
