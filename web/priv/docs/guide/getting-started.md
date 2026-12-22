# Getting Started

Install Struo, run a script twice, and see the second run reuse the first
result. This takes about five minutes and needs no account.

## Installation

Install Struo with [mise](https://mise.jdx.dev/), a tool that installs command
line programs:

```sh
mise use -g "github:tuist/struo@$(mise latest github:tuist/struo)"
struo --version
```

If your shell can't find `struo`,
[activate mise](https://mise.jdx.dev/getting-started.html) or put `mise exec --`
in front of each command.

## Run a cacheable script

Create a small site to package:

```sh
mkdir struo-demo
cd struo-demo
mkdir -p scripts site/css
printf '<h1>Welcome</h1>\n' > site/index.html
printf 'h1 { color: tomato; }\n' > site/css/main.css
```

Save this as `scripts/package-site.sh`:

```sh
#!/usr/bin/env -S struo exec -- bash
# struo input "../site"
# struo output "../build/site.tar.gz"
# struo cwd ".."

set -eu
mkdir -p build
tar -czf build/site.tar.gz -C site .
tar -tzf build/site.tar.gz
```

It is an ordinary Bash script. The first line runs it through Struo, and the
`# struo` lines say what it reads and writes. Run it:

```sh
chmod +x scripts/package-site.sh
./scripts/package-site.sh
```

The script lists the packaged files. The last line, from Struo, says
`cache miss`: there was no saved result yet, so the script ran.

Run it again:

```sh
./scripts/package-site.sh
```

The output is the same, but now the last line says `cache hit`. The script did
not run.

### Restore a deleted output

Struo saved the file too, not only the fact that the script succeeded. Delete it
and run the script once more:

```sh
rm -r build
./scripts/package-site.sh
ls build
```

You get another cache hit, and `site.tar.gz` is back.

### Change an input

```sh
printf '<h1>Welcome back</h1>\n' > site/index.html
./scripts/package-site.sh
```

That is a cache miss, because a file the script reads has changed. Undo the
change and you get a hit again, since Struo still has the earlier result.

## Understand the script contract

| Line | What it tells Struo |
| --- | --- |
| `input` | A file or directory the script reads. A change to it runs the script again. |
| `output` | A file or directory to save and restore. |
| `cwd` | The directory to run the script in. |

Paths start from the script's own directory, which is why they begin with `..`
here. The script file is always an input, so editing it also runs it again.

List everything the script reads. Struo can't notice a change in a file you left
out, and would restore an old result.
[Check a Script](/guide/scripted/checks) shows how to catch that.

Don't cache a script whose purpose is to change something elsewhere, such as
deploying or sending a message. On a cache hit, it wouldn't happen.

## Try an existing project

Struo can read many projects without any new files. In a Rust, Go, Elixir,
Xcode, Swift package, or other supported project, ask what it found, then build
and test it:

```sh
cd path/to/project
struo query targets
struo build
struo test
```

A plain npm, Yarn, or Bun project isn't one of them. Follow
[JavaScript and TypeScript](/guide/graph/javascript) instead.

For some project types, such as Go, Struo learns the targets during the first
build. If the first command asks you to build, run `struo build` and try again.

[Find Your Project Type](/guide/graph/ecosystems) lists what Struo reads and
links to a guide for each.

### Compare Struo with Bazel and Buck2

If you are choosing between build systems, read
[Bazel Alternatives](/guide/bazel-alternatives#compare-struo-with-bazel-and-buck2).

## Next steps

- [Key Concepts](/guide/concepts): what an action, a target, and the build graph
  are.
- [Scripts](/guide/scripted/): cache a script from your own project.
- [Use Struo in CI](/guide/ci): let CI and your team reuse the same results.
