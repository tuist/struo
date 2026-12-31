# System Dependencies

If one build step needs a tool, your teammates don't have to install it for the whole machine. For example, a step that counts entries in a JSON file can use a specific version of `jq`. Other steps can run without waiting for the download.

::: cards
- checkup_list [Pin a build tool](/reference/prelude/github_release): Choose a version for your project and verify the result of the step that uses it.

  Help me declare one tool this project's build needs instead of relying on a global installation. Read https://struo.run/docs-markdown/guide/graph/system-dependencies for the exact steps and how to choose between release downloads and system dependencies.

  Identify the tool's official source and supported host artifacts, then ask before downloading or running it. Add the smallest dependency and consuming target, generate its pin, and inspect the version and checksums. Build twice and report the expected output and cache reuse.

  Keep changes local and show manifest and lockfile diffs. Do not update unrelated pins, install globally, publish, deploy, push, or change shared infrastructure. Report any platform you couldn't verify.
:::

<!-- reference -->

What to declare depends on where the dependency comes from:

| Declare | For |
| --- | --- |
| [`github_release`](#programs-from-github-releases) | Programs on GitHub, such as Ruff or `protoc` |
| [`http_release`](#programs-from-other-sites) | Programs with download links elsewhere, such as Terraform |
| [`system_dependency`](#declare-the-package-once) | Libraries, and the Rust compiler |

Use `github_release` for any program that its project publishes on GitHub. One
declaration covers macOS, Windows and Linux, and `struo lock` moves it to a new version.
Use `http_release` when the project has download links on its own site instead.
Use `system_dependency` for a library, or for a
[Nix package that you pin yourself](#use-your-own-dependency).

## Programs from GitHub releases

You only need Struo and an internet connection. This example counts the entries of a
JSON file with [jq](https://jqlang.org/). Start in a new directory:

```sh
mkdir release-tools
cd release-tools
echo '["a", "b", "c"]' > entries.json
```

Save this as `struo.star`:

```starlark
github_release(name = "jq", repository = "jqlang/jq")

genrule(
    name = "count",
    srcs = ["entries.json"],
    outs = ["count.txt"],
    tools = ["jq"],
    cmd = "$(location jq) length $< > $@",
)
```

Pin jq, then build:

```sh
struo lock
struo build count
cat .struo/out/count/count.txt
```

You should see `3`. `struo lock` picked a version and wrote it with one checksum per
platform to `struo.lock/tools/jq.toml`. Commit that file. A build downloads exactly
what it names, once, and shares it through the cache like any other result.

| To do this | Run |
| --- | --- |
| Move to the newest version | `struo lock --update jq` |
| Move to one version | `struo lock --update jq@jq-1.8.1` |
| Check in CI that the pins are up to date | `struo lock --check` |

A script names the same target. Save this as `last.sh`:

```sh
#!/bin/sh
# struo tool "jq"
# struo input "entries.json"
# struo output "last.txt"
"$JQ_ROOT/jq" --raw-output 'last' entries.json > last.txt
```

```sh
struo exec -- /bin/sh last.sh
cat last.txt
```

You should see `c`. If Struo picks no file or the wrong one, or if the repository is
private, see the [`github_release` reference](/reference/prelude/github_release).

## Programs from other sites

Some projects publish their programs on a site of their own, where Struo can't look up
the files. Name the link for each platform you use. This example formats a file with
[Terraform](https://developer.hashicorp.com/terraform). Start in a new directory:

```sh
mkdir download-links
cd download-links
printf 'variable "region" {\ntype=string\n}\n' > main.tf
```

Save this as `struo.star`. Struo replaces `{version}` in each link:

```starlark
http_release(
    name = "terraform",
    version = "1.17.3",
    checksums = "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_SHA256SUMS",
    urls = {
        "linux-arm64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_linux_arm64.zip",
        "linux-x86_64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_linux_amd64.zip",
        "macos-arm64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_darwin_arm64.zip",
        "macos-x86_64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_darwin_amd64.zip",
    },
)

genrule(
    name = "formatted",
    srcs = ["main.tf"],
    outs = ["main.formatted.tf"],
    tools = ["terraform"],
    cmd = "$(location terraform) fmt - < $< > $@",
)
```

Pin Terraform, then build:

```sh
struo lock
struo build formatted
cat .struo/out/formatted/main.formatted.tf
```

You should see the variable with its type indented. `struo lock` downloaded the file for
every platform, compared each one with the checksums that HashiCorp publishes, and wrote
the pins to `struo.lock/tools/terraform.toml`. Leave `checksums` out when a project
doesn't publish any. To move to another version, change `version` and run `struo lock` again. The
[`http_release` reference](/reference/prelude/http_release) covers programs that run on
every platform and archives with several programs.

## Declare the package once

Try `system_dependency` with musl, a C library for Linux. You'll download it, restore it from
cache, then use it in a build. You can follow along on macOS or Linux because
the examples inspect the library without linking it into a host program.

Start in a new directory with Struo on your `PATH` and an internet connection.
You don't need Nix or a cache account.

```sh
mkdir system-deps
cd system-deps
```

Save this as `struo.star`. The name `musl` is what other targets use. `package`
selects the exact library version and platform:

```starlark
system_dependency(
    name = "musl",
    package = "musl-1.2.5-x86_64-linux",
)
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
time, add `# struo uncached` below the first line. See
[Script Dependencies](/guide/scripted/dependencies).

## Cargo

The whole workspace needs a compiler. One crate might also need a library
in `build.rs`. Keep crate dependencies in `Cargo.toml` and declare these
two requirements at different levels in `struo.star`.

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

You should see `Hello from Rust`. Struo downloads and caches the compiler,
Cargo and linker before loading the workspace. Use `struo run` because the
binary needs the same private libraries at runtime. Your shell stays unchanged.

If your root `rust-toolchain.toml` pins `channel = "1.82.0"`, use
`package = "rust"` to keep the version in one place. This first
distribution supports the minimal profile without extra components or targets.
It runs locally. For other versions, platforms or remote execution, omit
`toolchain` and use an installed toolchain. The same applies on hosts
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

Only `audit` needs musl. Add this to the `cargo_workspace` call in
`struo.star`, right after `toolchain = "rust"`, to give `audit` access to the
library:

```starlark
    bind = {"audit": {"MUSL_ROOT": "musl"}},
```

Then declare the same package you tried earlier at the end of the file:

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
build script can compile C code, as crates like `openssl-sys` do. You can bind any crate in `Cargo.lock` by name, such as a registry
crate like `openssl-sys`, and every package with that name gets the
binding. Struo rejects a misspelled name when it loads the workspace. A
registry crate that turns out to have no build script is reported when it
is built.

## Xcode

On a Mac with Xcode, you can give the library to a Run Script phase of an existing
project. This example has an `App.xcodeproj` with a target named `App`. Under
**App → Build Phases**, add a Run Script phase named `Generate greeting`, with
`$(DERIVED_FILE_DIR)/Generated.swift` as its output file.

Save this as `struo.star` next to the project. `bind` names the target and the phase
that needs the library:

```starlark
xcode_workspace(
    name = "Project",
    srcs = ["App.xcodeproj/project.pbxproj"],
    bind = {"App": {"Generate greeting": {"MUSL_ROOT": "musl"}}},
    project = "App.xcodeproj",
)

system_dependency(name = "musl", package = "musl-1.2.5-x86_64-linux")
```

Use this script for the phase:

```sh
set -eu
test -s "$MUSL_ROOT/lib/libc.a"
echo 'public let generatedGreeting = "Found libc.a"' > "$SCRIPT_OUTPUT_FILE_0"
```

Save the project and build the target:

```sh
struo build App
```

The script stops the build when it can't find the library, so a finished build has
used it. Other phases don't receive `MUSL_ROOT`.

A bound phase runs isolated, without your `PATH` or other environment
variables, so this script uses only shell built-ins. Bind every tool the
phase calls. To give a dependency to the same phase in every target, use
`*` as the target name. An entry for a specific target overrides the `*`
entry for the same variable.

## Starlark

To include the library in a custom build output, save this as `bundle.star`
in `system-deps`. It copies one file from the dependency into the result.

```starlark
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

Add the `load` line at the top of the original `struo.star`, and the target at the
end:

```starlark
load("bundle.star", "bundle")

bundle(name = "sdk", deps = ["./musl"])
```

Build the bundle and compare it with the original. `cmp` prints nothing
when the files match.

```sh
struo build sdk
cmp .struo/out/musl/root/lib/libc.a .struo/out/sdk/libc.a
```

## Use your own dependency

Run `struo query schema system_dependency` to see the available `package`
values. Choose a tool that runs on the build machine, or a library for the
platform you're targeting. If the package isn't listed, you can
[supply a custom pin](/reference/modules/#system-dependencies)
or [build it on a remote worker](/reference/modules/#build-a-frozen-derivation-on-a-remote-worker).

## Next steps

- [Linting](/guide/graph/linting): run a linter that Struo downloads.
- [Configurations](/guide/graph/configuration): build for the platform your
  library targets.
- [Write your own target kind](/guide/graph/starlark#write-your-own-target-kind):
  write kinds like `bundle`, step by step.
- [Scripts](/guide/scripted/): cache a script you already have.
