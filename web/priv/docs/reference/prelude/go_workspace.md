# `go_workspace`

A `go_workspace` turns an existing Go module or `go.work` workspace into targets, one for each
package, program, test, and external module. Struo finds a `go.mod` at the root of your workspace on
its own, so declare this target only to change one of the settings below. The
[Go page](/guide/graph/go) shows how to use it.

## Example

```starlark
go_workspace(
    name = "go",
    srcs = ["go.mod"],
    resolver_inputs = [
        "go.mod",
        "go.sum",
        "go.work",
        "go.work.sum",
        "vendor/modules.txt",
    ],
)
```

This is the target that Struo creates for you. Struo learns what a module contains while it builds,
so build it before you list its targets:

```sh
struo build go
struo query targets
struo test
```

Print the complete starter, with its source files:

```sh
struo query example go_workspace go-module-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `go` | string | no | `go` on the search path | Go command used for discovery |
| `goos` | string | no | Go setting | Target operating system |
| `goarch` | string | no | Go setting | Target architecture |
| `tags` | list&lt;string&gt; | no | `[]` | Build tags used to select packages and compile them |
| `cgo` | bool | no | Go setting | Whether to select and compile cgo sources |
| `metadata_refresh` | string | no | `declared-pins-v1` | Change this value to look up module metadata again instead of reusing saved answers |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Files that Struo reads to find the targets |

Files behind build tags are part of the graph only when you list the tags in
`tags`. `struo test` needs the `goos` and `goarch` of your computer; for another
platform, use `struo build`.

Loading fails when it finds a setting it cannot follow: `GOFLAGS` other than
`-mod=readonly`, `GOEXPERIMENT`, `GODEBUG`, a non-default architecture level such
as `GOAMD64=v3`, or a `godebug` or `ignore` directive. Unset it, or declare the Go
targets yourself.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `go_package`, `go_resolution` | Set by Struo to the targets it created |

## Providers

The target emits `go_workspace`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | none |

## Targets it creates

Each first-party package becomes a `go_library`, or a `go_binary` when it is a
`main` package. Each package with tests also becomes a `go_test` that compiles
its internal and external test files together, as `go test` does, and runs
from the package directory so tests find `testdata` and other relative paths.
Every external module that provides a package becomes a `go_module`:

- With a `vendor` directory, modules come from there when Go itself would use it: with Go 1.14 or later, and
  when `vendor/modules.txt` was made for the same mode, a workspace or a single module. The directory is
  beside `go.work` or `go.mod`. Struo compares it with the manifests.
- A module replaced by a local directory, such as `replace example.com/m => ../`, is read from there.
- Every other module is downloaded and cached on its own. Go checks it against `go.sum` and doesn't use the
  module cache of your computer. A missing checksum fails with the command that adds it. A package waits
  only for the modules it imports, directly or through others.

Struo also looks for a `go.mod` in every directory that
[`workspace(projects = [...])`](/reference/manifest#native-projects) names.

## How versions are chosen

Struo applies Go's rule, where the highest version that anything requires wins, and never changes
`go.mod`, `go.sum`, `go.work`, or `go.work.sum`. Go checks each download against `go.sum`. When a
checksum is missing or the requirements need an update, the build fails and prints the command that
repairs them. Run it, or preview the change with
[`go_module_resolution`](/reference/prelude/go_module_resolution).

Package names and their targets are known only after the versions are final, because a late
requirement can still raise an earlier choice. After that, Struo reads packages without the network,
with the `goos`, `goarch`, `tags`, and `cgo` settings of this target. It downloads only the modules
that a package imports, so one package can compile while another's modules still download. The first
build of a fresh clone needs the network, also for requirements that no package imports.

Neither step uses the module cache of your computer. Struo compares a `vendor` directory with the
manifests.

## Workspaces with several modules

When Go uses a `go.work`, Struo chooses one set of versions for all its modules. A `replace` in `go.work`
wins over one in a member. The manifests of all members and local replacements count as inputs, and
downloads are checked against every `go.sum` and `go.work.sum`. Set `GOWORK=off` to build each module on
its own. A path in `GOWORK` has to be absolute and can't contain `..`.

Workspace files and local modules must be inside the Struo workspace, also after
following symlinks. If a module depends on a sibling directory, run Struo from a
parent directory that contains both. An absolute path in a `replace` or `use`
directive works only in the checkout it names, so use relative paths to share
results with other checkouts or run on remote workers.

## Module downloads

Struo honors your Go proxy and checksum-database settings, including values saved
by `go env -w`, and your HTTP proxy settings. It downloads module metadata only
from module proxies. A module that `GOPRIVATE`, `GONOPROXY`, or a `direct` entry in
`GOPROXY` sends to its version control server fails with
`go_metadata_transport_unsupported`, and so does a module that matches
`GOINSECURE`. A proxy URL that contains a username or password also fails. Use a
proxy that needs no login, or
[vendor private modules](/guide/graph/go#use-private-modules).

Changing the proxy can download modules again, because the settings are part of
each download's cache key. If you set `SSL_CERT_FILE` or `SSL_CERT_DIR`, the same
path must exist on every remote worker that downloads modules.

## Compiling and testing

Struo uses the Go toolchain that is installed and never downloads another one.
Install the version your `go.mod` or `go.work` requires.

Builds pass `-trimpath`, so outputs do not contain the checkout path and can be
reused across clones. A test that expects an absolute source path from
`runtime.Caller`, or `src/` in standard library frames, behaves as it does under
`go test -trimpath`.

All Go actions in a workspace share one Go build cache under `.struo`. Go's
cache is content-addressed and never changes what a build produces, so the
standard library compiles once instead of once per package. Go's cache does not
track C headers that cgo flags include from outside a package directory, such
as `-I${SRCDIR}/include`, so Struo declares those headers as inputs and adds
their digest to the cgo flags.

A test's run inputs include every file in its package directory, except
dotfiles, and under its `testdata` directory, since `go test` runs there and
tests read such files by relative path. Changing one reruns the test rather
than replaying a cached result.

Tests run offline. A test that runs `go mod download` or reaches the network
fails. Run a test that needs a live service from a
[script that always runs](/guide/scripted/caching#run-a-script-every-time).

## Test selection

A changed Go file, embedded file, or cgo header selects the tests of its
package and of every package that imports it, directly or through other
packages. `go.mod` and `go.sum` select every test in the module and in modules
that replace it with a local directory. Workspace manifests and checksum
files select the workspace members' tests, since they can change shared
version selection. A file under a package's `testdata`
selects that package's tests. Any other file selects a test only when the
test's Go files name it, such as `"expected.txt"` or
`path.Join(dir, "/../fixtures")`. A
changed README or documentation file selects nothing. Files under a nested
`go.mod`, or in a directory that declares its own targets, are selected by those
targets.

`struo query affected-tests` reads the graph saved by an earlier build or test. This
works on Linux and macOS, with an empty `GODEBUG`, a workspace path without
symlinks, a `go` command that is the installed binary and not a wrapper, and
`GOROOT` unset or matching that installation. Unless you set the cgo mode, it also
needs a C compiler on your `PATH` or in `CC`. When it cannot use the saved graph, it stops
with an error instead of returning part of the tests. Run `struo test` in that
case.

## Sources

- [`go list`](https://pkg.go.dev/cmd/go#hdr-List_packages_or_modules) defines
  packages, files, imports, and providing modules.
- [`go mod graph`](https://pkg.go.dev/cmd/go#hdr-Print_module_requirement_graph)
  defines the module requirement graph.
