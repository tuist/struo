# `github_release`

A `github_release` is a program that a project publishes as files of a GitHub release. You declare it
with the name of the repository. `struo lock` picks the file for each platform and records its
checksum, and builds download exactly that file. Nothing is installed on your computer. For a program
on another site, use [`http_release`](/reference/prelude/http_release).

## Example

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

Run `struo lock` after you add one, and commit the `struo.lock` directory. The
[System Dependencies page](/guide/graph/system-dependencies#programs-from-github-releases)
shows how to use the program in a command and a script, and the
[Linting page](/guide/graph/linting) in a rule of your own.

Print the complete starter, with its source files:

```sh
struo query example github_release github-release-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `repository` | string | yes |  | Repository as `owner/name` |
| `version` | string | no | newest when first locked | Tag of the release, with or without its leading `v`. `latest` is not accepted |
| `executables` | list&lt;string&gt; | no | the target's name | Programs to use, without `.exe` |
| `assets` | map&lt;string, string&gt; | no | `{}` | Release file for a platform. See [choose the file](#choose-the-file) |
| `platforms` | list&lt;string&gt; | no | every one with a file | Platforms to pin: `linux-arm64`, `linux-x86_64`, `macos-arm64`, `macos-x86_64`, `windows-arm64` and `windows-x86_64` |
| `token_env` | string | no |  | Environment variable that holds a GitHub token, for a [private repository](#private-repositories) |
| `api_url` | string | no | `https://api.github.com` | API address of a GitHub Enterprise server, such as `https://github.example.com/api/v3` |

None of these attributes accepts `select()`.

Struo names the projects it finds after their build system, such as `go` for a
`go.mod`. A tool in the same directory needs another name, so set `executables` too:

```starlark
github_release(
    name = "go-sdk",
    repository = "actions/go-versions",
    executables = ["go"],
)
```

## Providers and verbs

The target emits `artifact` and `struo_executable`. Its verb is `build`, with the `default` and
`artifact` output groups.

A target uses the program by naming this one in `tools`, as [`genrule`](/reference/prelude/genrule),
[`oci_pull`](/reference/prelude/oci_pull) and [`oci_push`](/reference/prelude/oci_push) do. A script
names it with `# struo tool`.

## Choose the file

Struo reads the operating system and architecture from the file names, and prefers
a build for exactly that architecture. On Linux it prefers glibc over musl, and on
Windows MSVC over MinGW. It accepts plain programs and `.tar.gz`, `.tar.xz`,
`.tar.zst`, `.tar` and `.zip` archives. A release whose files name no system, such as a
Java program, uses the same file everywhere.

Set `assets` when Struo finds no file or several that fit. The key is a platform,
or `*` to narrow the choice for all of them, and `*` in a file name matches anything:

```starlark
github_release(
    name = "swiftlint",
    repository = "realm/SwiftLint",
    assets = {
        "macos-arm64": "portable_swiftlint.zip",
        "macos-x86_64": "portable_swiftlint.zip",
    },
)

github_release(
    name = "python",
    repository = "astral-sh/python-build-standalone",
    assets = {"*": "cpython-3.14.*-install_only_stripped.tar.gz"},
)
```

## Pins

Each target has one file, such as `struo.lock/tools/ruff-cli.toml`, or
`struo.lock/tools/ios/swiftlint.toml` for a target in `ios`:

```toml
["0.17.8"]
source = "https://github.com/astral-sh/ruff"

["0.17.8".platforms.linux-x86_64]
asset = "ruff-x86_64-unknown-linux-gnu.tar.gz"
url = "https://github.com/astral-sh/ruff/releases/download/0.17.8/ruff-x86_64-unknown-linux-gnu.tar.gz"
sha256 = "eb8f0373b712c82e328f85665d1db98ca3442c7e3a7bf6ba64bc9cbaaf94d5d5"
strip_components = 1
executables = ["ruff"]
```

| Command | Effect |
| --- | --- |
| `struo lock` | Pins new and changed declarations |
| `struo lock --update ruff-cli` | Moves to the newest release |
| `struo lock --update ruff-cli@0.17.5` | Moves to that release |
| `struo lock --check` | Fails when a pin is out of date, for CI |

With `version` set, updating stays on that release.

The checksum is the one GitHub publishes. For a file without one, `struo lock`
downloads the file and computes it. If someone replaced a file that
you pinned, updating fails with `lock.checksum`.

## Private repositories

Name the variable that holds a token with read access to the repository:

```starlark
github_release(name = "codegen", repository = "acme/codegen", token_env = "ACME_GITHUB_TOKEN")
```

`struo lock` and the first download read it. Struo sends it only to the API of that
repository and never writes it to a pin or the cache. A build that finds the tool
in the cache doesn't need the token.

For a public repository, `struo lock` signs in with `GITHUB_TOKEN` or `GH_TOKEN`
when one is set, because GitHub allows few requests without a token. Builds don't
ask GitHub's API for public repositories.

## Remote execution

Struo downloads the file for the machine that runs the commands. If it doesn't know
that platform, it asks you to declare it:

```starlark
use_infrastructure(
    execution = {
        "provider": "remote",
        "properties": {"platform": {"OSFamily": "linux", "Arch": "x86_64"}},
    },
)
```
