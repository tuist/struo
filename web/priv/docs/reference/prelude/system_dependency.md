# `system_dependency`

A `system_dependency` gives your targets a package from Nixpkgs at a fixed version. Struo downloads
it once, checks it, and takes it from the cache afterwards. Nothing is installed on the
computer. Declare one for each package that a target needs and the computer may not have.

## Example

```starlark
system_dependency(
    name = "musl",
    package = "musl-1.2.5-x86_64-linux",
)
```

A script uses it with a `# struo tool` line, and Cargo and Xcode targets name it in `bind`.
[Tools](/guide/tools#use-a-package-from-nixpkgs) shows how to use a package in each case, and
[Use it in your own kind](#use-it-in-your-own-kind) shows how to use one in a target kind of
your own. For a tool that its project publishes, use
[`github_release`](/reference/prelude/github_release) or
[`http_release`](/reference/prelude/http_release).

Print the complete starter, with its source files:

```sh
struo query example system_dependency system-dependency-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package` | string | no |  | Versioned package name: `musl-1.2.5-x86_64-linux`, `publicsuffix-list-2024-10-25`, `rust-1.82.0`, or `rust` to follow `rust-toolchain.toml`. Omit `srcs` for a named package |
| `binary_caches` | list&lt;string&gt; | no | `https://cache.nixos.org` | Ordered binary cache URLs to download from |
| `derivation` | string | no |  | Exact derivation path in a frozen store export, for a package built from source on a remote worker instead of downloaded |
| `store_output` | string | no |  | Exact output path to publish from a source build |
| `system` | string | no |  | Platform for a source build, such as `x86_64-linux`. Must match the selected worker |

None of these attributes accept `select()`.

## Providers and verbs

The target emits `artifact`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `artifact` |

Consumers receive the package as a directory.

## Use it in your own kind

To run a program from the package in a [target kind](/reference/modules) of your own, declare
`dep("artifact_tools", ["artifact"])` and give the action the same environment and inputs:

```starlark
env = {}
roots = _artifact_tool_inputs(ctx, {"GEN_ROOT": "tools/generator"}, env)
out = declare_output("generated.txt")
run_action(argv = [roots[0] + "/bin/generate"], env = env, inputs = roots, outputs = [out], stdout = out)
```

For a library, read the dependency's `artifact_root` and list the files you use as inputs. Run a
tool built for the computer that runs the command, and link a library built for the system you
build for.

## What the command can see

A command that gets a tool this way, or through `bind` in a Cargo or Xcode project, sees only
copies of its declared inputs, the system's libraries and shell, and helper programs you name. It
can't search the computer's `PATH`. Naming a library as an input does not add this protection.

Linux needs Bubblewrap with user namespaces, and macOS uses `sandbox-exec`. Remote workers apply
the same rules. Tuist's workers are ready for it. Any other worker image needs the same version of
Struo at `/usr/local/bin/struo`, a private working directory for each action, and permission to
start the sandbox. Without the protection the action fails.

Struo looks a plain command such as `sh` up in `/bin`, `/usr/bin` and `/usr/local/bin`, never on
your `PATH`. The digests of helper programs have to match on the computer that runs the action.

## Rust as a dependency

`rust` and `rust-1.82.0` provide a compiler for a whole Cargo workspace instead of a directory.
Name the target in `toolchain` on a `cargo_workspace` in the workspace root, as in
[Build without installing Rust](/guide/graph/rust#build-without-installing-rust). `rust` reads
the version from `rust-toolchain.toml`. Both support only version `1.82.0`, and a
`rust-toolchain.toml` may not ask for other targets or components.

This needs Linux on x86-64 with Bubblewrap and user namespaces. Actions that use the compiler run
on this computer, and one command can use one compiler. Start the programs it builds with
`struo run`, because they need files that come with it.

## Import another package

Leave out `package` to pin a package from the Nixpkgs binary cache yourself. Put the package's
`.narinfo` file, which you have reviewed, in `srcs`:

```starlark
system_dependency(name = "generator", srcs = ["generator.narinfo"])
```

Struo reads `References`, `URL` and the SHA-256 `NarHash` from that file and downloads the archive
from `https://cache.nixos.org`, or from the addresses in `binary_caches`. The archive can be
uncompressed or packed with xz or zstd. The package must not refer to other packages in the Nix
store. Struo does not check Nix signatures, so take the file from a source you trust.

For a package that no public cache has, build it on a computer with Nix from a pinned version of
Nixpkgs, and export it with `nix copy --to 'file:///absolute/cache' <store-path>`. Commit the
`.narinfo` and serve the `nar/` directory as a mirror.

## Build a package from source

When there is nothing to download, a remote worker can build the package. Declare its exact
derivation and output:

```starlark
system_dependency(
    name = "generator",
    srcs = ["generator-inputs.export"],
    derivation = "/nix/store/<derivation-hash>-generator.drv",
    store_output = "/nix/store/<output-hash>-generator",
    system = "x86_64-linux",
)
```

On a trusted computer with Nix, evaluate the package at a pinned version of Nixpkgs and build what
it needs. Then use `nix-store --export` to save the `.drv`, those build inputs and everything they
refer to, without the package itself.

The worker needs Linux with Nix, Bash, Bubblewrap, xz, nested user and network namespaces, and
Struo's Nix realizer. In `struo.star`, `environment` is the identifier of the worker's image, and
`realizer` is where the realizer is installed:

```starlark
use_infrastructure(
    execution = {
        "provider": "workers",
        "properties": {
            "nix": {
                "schema_version": 1,
                "environment": "<pinned worker environment>",
                "system": "x86_64-linux",
                "realizer": "/usr/local/bin/struo-nix-realize",
            },
        },
    },
)
```

Run `struo build --remote generator`. The worker builds in an empty Nix store without network
access and fails when an input is missing or the result refers to the Nix store. Afterwards the
package comes from the cache like any other. Building from source always needs `--remote`.

To let Struo build and cache the missing prerequisites one by one, use
[`nix_closure`](/reference/prelude/nix_closure).
