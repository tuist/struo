# `go_package_probe`

A `go_package_probe` lists the packages of a Go module, with their files, imports, and tests. Struo
creates these targets for [`go_workspace`](/reference/prelude/go_workspace) once the versions of
all modules are known. You don't declare them yourself.

To see a project that leads to one, print its starter:

```sh
struo query example go_package_probe go-module-resolution
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `state` | string | yes |  | Set by Struo: JSON with the chosen versions, the sources, and the list of files |
| `pattern` | string | yes |  | Packages to read, as Go writes them, such as `./...` |
| `tests` | bool | no | `false` | Read the test packages too |
| `all_tags` | bool | no | `false` | Set by Struo for updates: read the packages with every build tag on |
| `go` | string | no | discovered Go command | Go command |
| `cgo` | bool | no | `false` | Whether cgo is on |
| `_go_toolchain` | map&lt;string,string&gt; | no | `{}` | Set by Struo: the Go toolchain |
| `_affected_srcs` | list&lt;string&gt; | no | `[]` | Set by Struo: manifests that select every test when they change |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `go_module`, `go_metadata` | The modules to read, and the first probe, whose results later ones reuse |

## Providers and verbs

The target emits `go_metadata` and `go_headers`. Its verb is `build`, with the `default` output
group. It writes the packages to `packages.json`.

## How packages are read

Struo puts the modules in an isolated module cache and reads the packages with Go's own rules for
build tags and imports, without the network. When Go would need another version of a module, or a
package can't be read, the build stops.

The first probe reads your own packages and doesn't wait for modules to download. Later ones ask
for just the modules that a package imports. When only the prefix of an import path appears in the
requirements of other modules, and the module has no checksum, Struo doesn't download it. If Go
needs it after all, the build fails.

The scanner that reads the files is compiled once for each Go toolchain, into the `scan` output
(`scan.exe` on Windows). It runs once per directory, or once per group of directories in a module
with more than 64, and keeps only the part of each file up to the end of the imports. A file that
embeds others or doesn't parse is kept whole. An edit below the imports therefore repeats one scan
and nothing else. An edit to a package name, a build tag, or an import reads the packages again.

## Update mode

With `all_tags`, which `operation = "tidy"` of a
[`go_module_resolution`](/reference/prelude/go_module_resolution) uses, the scanner reads the imports
of every file whatever its build tags are, and keeps ordinary imports and test imports apart. It
skips directories that Go leaves out, unless a package you asked for is in one. `state` then lists
the modules, with their `Path`, `Directory`, `Main`, and `Workspace`, and the import paths to read in
`Packages`.

One scan reads at most 100,000 files of up to 16 MiB each, with at most 10,000 imports per file. It
keeps at most 8 MiB of results and writes at most 16 MiB. A path that isn't UTF-8 fails. An error in
a package counts only when something needs that package.
