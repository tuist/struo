# Tools

Your project uses software it doesn't contain: tools such as a formatter, a code generator or a compiler, and libraries its code needs. Usually a README tells each person to install them, and sooner or later two people have different versions and get different results.

In Struo you declare this software next to the work that uses it: in a [target](/guide/concepts#target), which is a named piece of work in `struo.star`, or in a [script](/guide/scripted). Struo downloads a fixed version, checks the download, and gives it only to the targets and scripts that ask for it. Nothing is installed on anyone's computer. When you change the version, the work that uses it runs again and everything else is left alone.

## Get a tool from GitHub

Many projects attach their tools to releases on GitHub. This example declares [jq](https://jqlang.org/), a tool that reads JSON, and a target that uses it to count the entries in a file. Save it as `struo.star`:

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

[`genrule`](/reference/prelude/genrule) is a target that runs a shell command. It names jq in `tools`, which makes the downloaded tool available to that command. `$(location jq)` is replaced with the path of the tool, `$<` with the input file and `$@` with the output file.

To try it, put a list in `entries.json`, let Struo record the version with `struo lock`, and build the target:

```sh
echo '["a", "b", "c"]' > entries.json
struo lock
struo build count
cat .struo/out/count/count.txt
```

It prints `3`. `struo lock` chose the newest release of jq and wrote its version, and a checksum for each platform, to `struo.lock/tools/jq.toml`. Commit `struo.lock/`. From then on, every computer downloads exactly those files.

The version changes only when you ask:

| To do this | Run |
| --- | --- |
| Move to the newest version | `struo lock --update jq` |
| Move to one version | `struo lock --update jq@jq-1.8.1` |
| Check that the recorded versions are up to date | `struo lock --check` |

The [`github_release` reference](/reference/prelude/github_release) covers private repositories and what to do when Struo can't tell which file to download.

## Get a tool from another site

If a project publishes its downloads on its own site instead of GitHub, use `http_release` and give the link for each platform you use. `{version}` is replaced with the version you set, so you change it in one place:

```starlark
http_release(
    name = "terraform",
    version = "1.17.3",
    checksums = "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_SHA256SUMS",
    urls = {
        "linux-x86_64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_linux_amd64.zip",
        "macos-arm64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_darwin_arm64.zip",
    },
)
```

`struo lock` downloads each file, compares it with the project's published checksums when `checksums` is set, and records the version and checksums. Use the tool in a target or script the same way as jq. `checksums` is optional; without it, Struo records each file as it downloads it. The [`http_release` reference](/reference/prelude/http_release) covers platforms that share one file and archives that contain more than one tool.

## Use a tool in a script

A [script](/guide/scripted) asks for a tool declared in `struo.star` by name, with a `tool` header. This `last.sh` uses jq to print the last entry of `entries.json`:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo tool "jq"
# struo input "entries.json"
# struo output "last.txt"

"$JQ_ROOT/jq" --raw-output 'last' entries.json > last.txt
```

The `input` and `output` headers tell Struo which files the script reads and writes. Run it with `struo exec` and look at the result:

```sh
struo exec -- sh last.sh
cat last.txt
```

It prints `c`. Struo sets `JQ_ROOT` to the directory that holds jq, so `"$JQ_ROOT/jq"` is the tool's path. The variable is named after the target: its last part in capitals, with dots and hyphens turned into underscores, followed by `_ROOT`. If two tools would get the same variable, set one yourself, as in `# struo tool "OTHER_ROOT=other/jq"`.

## Use Node.js and npm commands in a script

For Node.js and commands from npm, you don't need a `struo.star`. Name them in `use` headers:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo use "node@22.24.0"
# struo use "npm:vitest"
# struo input "tests/"

vitest run
```

`node@22.24.0` downloads that version of Node.js. `npm:vitest` uses the version of Vitest and the packages it needs from your `package-lock.json`, so Vitest has to be a direct dependency in your `package.json`. Struo makes the commands available by name, so you call `vitest run` directly. On Linux, the script gets an empty home directory of its own, and the only host name it can look up is `localhost`.

[Script environments](/reference/prelude/script_environment) lists the Node.js versions you can use and explains what to do when a package is missing from the lockfile.

## Scripts only see the tools they declare

A script with a `tool` or `use` header can't find software installed on your computer. If it could, one you forgot to declare would work for you and fail for the next person.

The script can still use shell built-ins such as `echo` and `read`, but separate commands such as `cp`, `sed` and `git` are missing unless you declare them. Start these scripts with `sh` or `bash`. The `fingerprint` and `env "PATH"` headers can't be combined with `use`, and you don't need them there, because Struo already compares the tools it downloads.

On Linux, Struo hides the rest of the computer with [Bubblewrap](https://github.com/containers/bubblewrap), a small program you install first. Without it, the script stops with an error.

## Use a package from Nixpkgs

A `system_dependency` downloads a package from [Nixpkgs](https://github.com/NixOS/nixpkgs), a large collection of software for the Nix package manager. You don't need Nix installed. The package is a fixed version and platform, so there is nothing to lock.

Three packages can be requested by name: `musl-1.2.5-x86_64-linux`, `publicsuffix-list-2024-10-25`, and the Rust compiler as `rust-1.82.0` (or `rust` to follow `rust-toolchain.toml`). `struo query schema system_dependency` lists them. This declares musl, a C library for x86-64 Linux:

```starlark
system_dependency(
    name = "musl",
    package = "musl-1.2.5-x86_64-linux",
)
```

`struo build musl` downloads it and puts its files in `.struo/out/musl/root`. A script asks for it with `# struo tool "musl"` and gets that directory as `$MUSL_ROOT`. A Cargo or Xcode project can give it to the one place that needs it, as shown below.

The named list is short because each name points to fixed files and checksums written into Struo. Nixpkgs has much more. For another package, commit its `.narinfo` file from the Nix binary cache and declare it with `srcs` instead of `package`:

```starlark
system_dependency(name = "generator", srcs = ["generator.narinfo"])
```

The file gives Struo the download address and checksum. Struo unpacks that one package into a normal directory, without the rest of Nix, so it rejects a package that refers to any other Nix package. Most ordinary tools depend on other packages, such as a C library, and are rejected for that reason. A self-contained tool that needs no other files, or a data package, works. The [`system_dependency` reference](/reference/prelude/system_dependency#import-another-package) describes the file and how to mirror a package that no public cache has. It also covers [building a package on a remote Nix worker](/reference/prelude/system_dependency#build-a-package-from-source).

When Struo reads a Cargo or Xcode project, the package goes only to the part that needs it:

- In Rust, [give one crate a library](/guide/graph/rust/build-scripts#give-one-crate-a-library) with `bind`, or [build without installing Rust](/guide/graph/rust#build-without-installing-rust) to download the compiler for the workspace. The compiler needs x86-64 Linux with Bubblewrap.
- In Xcode, [give a Run Script phase a tool or library](/guide/graph/apple/xcode#give-a-phase-a-tool-or-library) with `bind`.

## Read next

[Pin a script's tool](/examples/pin-a-tool) is the jq script as an example you can paste into a terminal. Linters are tools too, and [Linting](/guide/graph/linting) shows how to run one that Struo downloads.
