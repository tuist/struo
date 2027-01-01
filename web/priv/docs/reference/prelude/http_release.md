# `http_release`

An `http_release` is a program that a project publishes as download links on its own site. You
declare it with the link for each platform. `struo lock` records the checksum of each file and where
the program is in it, and builds download exactly that file. Nothing is installed on your computer.

For a program on GitHub, use [`github_release`](/reference/prelude/github_release), which finds the
files and new versions for you.

## Example

```starlark
http_release(
    name = "terraform",
    version = "1.17.3",
    checksums = "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_SHA256SUMS",
    urls = {
        "linux-arm64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_linux_arm64.zip",
        "linux-x86_64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_linux_amd64.zip",
        "macos-arm64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_darwin_arm64.zip",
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

Run `struo lock` after you add one, and commit the `struo.lock` directory. The
[System Dependencies page](/guide/graph/system-dependencies#programs-from-other-sites)
shows a complete example.

Print the complete starter, with its source files:

```sh
struo query example http_release http-release-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `version` | string | yes |  | Version to use. `latest` is not accepted |
| `urls` | map&lt;string, string&gt; | yes |  | Link for each platform. See [name the files](#name-the-files) |
| `checksums` | string | no |  | Link to the checksums that the project publishes. See [compare with published checksums](#compare-with-published-checksums) |
| `executables` | list&lt;string&gt; | no | the target's name | Programs to use, without `.exe` |

None of these attributes accepts `select()`.

## Providers and verbs

The target emits `artifact` and `struo_executable`. Its verb is `build`, with the `default` and
`artifact` output groups.

## Name the files

The keys of `urls` are `linux-arm64`, `linux-x86_64`, `macos-arm64`, `macos-x86_64`,
`windows-arm64` and `windows-x86_64`. List the ones your team and your remote workers
use. Struo replaces `{version}` in each link with `version`.

A link can lead to a plain program, or to a `.tar.gz`, `.tar.xz`, `.tar.zst`, `.tar` or
`.zip` archive. When the archive holds a program with another name, or several that you
need, list them in `executables`.

The key `*` is for a file that runs on every platform, such as a Java program. A platform
with its own entry uses that one:

```starlark
http_release(
    name = "maven",
    version = "3.10.3",
    urls = {"*": "https://archive.apache.org/dist/maven/maven-3/{version}/binaries/apache-maven-{version}-bin.zip"},
    executables = ["mvn"],
)
```

## Compare with published checksums

Many projects publish checksums for their downloads. Set `checksums` to their link, and
`struo lock` compares every file with them before it pins anything. A file that differs,
or that the checksums don't mention, stops `struo lock`.

Some projects list all files of a version in one place, as Terraform does above. Others
put the checksum next to each file. Use `{url}` for those, which stands for the link of
each file:

```starlark
http_release(
    name = "kubectl",
    version = "1.34.1",
    urls = {
        "linux-x86_64": "https://dl.k8s.io/release/v{version}/bin/linux/amd64/kubectl",
        "macos-arm64": "https://dl.k8s.io/release/v{version}/bin/darwin/arm64/kubectl",
    },
    checksums = "{url}.sha256",
)
```

Struo reads SHA-256 and SHA-512 checksums. It doesn't check signatures, so someone who can
replace both the file and its checksum on the site goes unnoticed the first time you lock.
Without `checksums`, `struo lock` pins the files as it downloads them.

## Pins

Each target has one file, such as `struo.lock/tools/terraform.toml`:

```toml
["1.17.3"]

["1.17.3".platforms.linux-x86_64]
asset = "terraform_1.17.3_linux_amd64.zip"
url = "https://releases.hashicorp.com/terraform/1.17.3/terraform_1.17.3_linux_amd64.zip"
checksums = "https://releases.hashicorp.com/terraform/1.17.3/terraform_1.17.3_SHA256SUMS"
sha256 = "c020da3e2b9e6ab1484119034bfe4233aa2b1669fc10e2455edded020ccd0510"
executables = ["terraform"]
```

To move to another version, change `version` and run `struo lock`. It downloads the file
for every platform in `urls` to compute the checksums. `struo lock --check` fails when a
pin is out of date, for CI.

`struo lock --update terraform` downloads the files of the same version again. If the site
now serves another file for a link that you pinned, it fails with `lock.checksum`.

## Remote execution

Struo downloads the file for the machine that runs the commands, as it does for
[`github_release`](/reference/prelude/github_release#remote-execution).
