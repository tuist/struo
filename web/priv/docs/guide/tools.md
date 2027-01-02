# Tools

Your project needs programs it doesn't contain, such as a formatter, a code generator or a compiler. Usually a README tells people to install them, and sooner or later two people have different versions and get different results.

In Struo you declare the program next to the work that uses it. Struo downloads the version you pinned, checks it, and gives it only to the targets and scripts that ask for it. Nothing is installed on anyone's computer. When you pin a new version, the work that uses it runs again and everything else is left alone.

How you declare a program depends on where it's published.

## Get a program from GitHub

Many projects attach their programs to GitHub releases. This example declares [jq](https://jqlang.org/), which reads JSON, and a [target](/guide/syntax#declare-a-target) that uses it to count the entries in a file. Save it as `struo.star`:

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

The target names jq in `tools`, and `$(location jq)` becomes the path of the downloaded program. To try it, put a list in `entries.json`, pin jq and build:

```sh
echo '["a", "b", "c"]' > entries.json
struo lock
struo build count
cat .struo/out/count/count.txt
```

It prints `3`. `struo lock` chose the newest release and wrote its version, and a checksum for each platform, to `struo.lock/tools/jq.toml`. Commit that directory. From then on, every computer downloads exactly those files.

The version changes only when you ask:

| To do this | Run |
| --- | --- |
| Move to the newest version | `struo lock --update jq` |
| Move to one version | `struo lock --update jq@jq-1.8.1` |
| Check in CI that the pins are up to date | `struo lock --check` |

The [`github_release` reference](/reference/prelude/github_release) covers private repositories and what to do when Struo can't tell which file to download.

## Get a program from another site

When a project has its own download page, Struo can't look up the files, so you give it the link for each platform. `{version}` stands for the version, so you change it in one place:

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

Pin it with `struo lock` and use it like jq. `checksums` is optional. If the project publishes a list of checksums, Struo compares each download with it before it pins anything. The [`http_release` reference](/reference/prelude/http_release) has more examples.

## Use a tool in a script

A [script](/guide/scripted) asks for the same target in a `tool` header. This `last.sh` prints the last entry of the file:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo tool "jq"
# struo input "entries.json"
# struo output "last.txt"

"$JQ_ROOT/jq" --raw-output 'last' entries.json > last.txt
```

```sh
struo exec -- sh last.sh
cat last.txt
```

It prints `c`. Struo sets `JQ_ROOT` to the directory that holds the program. The variable is the last part of the target's name in capitals, with dots and hyphens turned into underscores, followed by `_ROOT`. If two tools would get the same variable, pick one yourself, as in `# struo tool "OTHER_ROOT=other/jq"`.

## Use Node.js and npm commands in a script

For Node.js and commands from npm, you don't need a `struo.star`. Name them in `use` headers:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo use "node@22.24.0"
# struo use "npm:vitest"
# struo input "tests/"

vitest run
```

Struo downloads the Node.js version you name. It takes the versions of Vitest and the packages it needs from your `package-lock.json`, so Vitest has to be a direct dependency in your `package.json`. On Linux, the script gets an empty home directory of its own, and the only host name it can look up is `localhost`. You call each command by its name.

[Script environments](/reference/prelude/script_environment) lists the Node.js versions you can use and explains what to do when a package is missing from the lockfile.

## Know what the script can still see

A script with a `tool` or `use` header can't find the programs installed on your computer. If it could, one you forgot to declare would work for you and fail for the next person.

So start it with `sh` or `bash`, and expect shell built-ins such as `echo` and `read` to work but `cp`, `sed` and `git` to be missing. `fingerprint` and `env "PATH"` can't be combined with `use`, and you don't need them, because Struo already compares the tools it downloads. On Linux, Struo hides the rest of the computer with [Bubblewrap](https://github.com/containers/bubblewrap), a small program you install first. Without it, the script stops with an error.

## Get a library

`system_dependency` provides a few libraries and compilers that Struo pins itself. The version is part of the package's name, so there is nothing to lock:

```starlark
system_dependency(name = "musl", package = "musl-1.2.5-x86_64-linux")
```

`struo build musl` downloads this C library for Linux and puts it in `.struo/out/musl/root`. A script gets it as `$MUSL_ROOT`, and other targets name `musl`.

`struo query schema system_dependency` lists the packages you can choose. They come from [Nixpkgs](https://github.com/NixOS/nixpkgs), a large collection of software, but you don't need Nix on your computer. If yours isn't there, you can [pin another one](/reference/prelude/system_dependency#import-another-package).

Projects that Struo reads from their own files have a setting for this, so that only the part that needs a library gets it:

- In Rust, you can [build without installing the compiler](/guide/graph/rust#build-without-installing-rust) or [give one crate a library](/guide/graph/rust/build-scripts#give-one-crate-a-library).
- In Xcode, you can [give a script phase a tool or library](/guide/graph/apple/xcode#give-a-phase-a-tool-or-library).

## Read next

[Pin a script's tool](/examples/pin-a-tool) is the jq script as an example you can paste into a terminal. Linters are tools too, and [Linting](/guide/graph/linting) shows how to run one that Struo downloads over your code.
