# `go_workspace`

Struo discovers the packages and tests in a Go module during the first build.
At the module root, run `struo build` before `struo query targets` or
`struo query tests`. A query alone won't start discovery.

## Description

`go_workspace` finds the packages a module contains and emits ordinary Go targets
for them. A `go.mod` at the workspace root gets a seed
without configuration, and so does one in every directory that
[`workspace(projects = [...])`](/reference/manifest#native-projects) names. Go stays authoritative
for build constraints, file selection, and imports. Struo reads native module
requirements and runs Go's minimal version selection in its graph. Cacheable
actions acquire and authenticate individual module manifests as selection
converges. `go.sum` authenticates those bytes; it is not a selected-version
lockfile.

Once versions settle, offline actions discover each consumer's package closure
with the seed's `goos`, `goarch`, `tags`, and `cgo` settings.
They acquire sources only for modules that could provide that consumer's
imports. A reported module version that disagrees with the settled graph
fails discovery. Struo checks that a vendored workspace matches its manifests.

The seed publishes only its ready target and generated-name selectors before
selection. Actual package and test names are established by the authenticated
post-selection package probe, never by a modular native catalog before MVS.

When native Go selects a `go.work`, all its `use` modules participate in one
version selection. Workspace replacements take precedence over member
replacements. Imported member sources, every member manifest, and local
replacement manifests that affect the module graph become declared inputs,
even when no package from a replacement is imported. Fetches authenticate
against member `go.sum` files together with `go.work.sum`. Set `GOWORK=off`
to build modules independently. If you set `GOWORK` to a path, use an absolute
path without `..` segments.

Workspace files and local modules must be inside the Struo workspace, also after
following symlinks. If a module depends on a sibling directory, run Struo from a
parent directory that contains both. An absolute path in a `replace` or `use`
directive works only in the checkout it names, so use relative paths to share
results with other checkouts or run on remote workers.

Each first-party package becomes a `go_library`, or a `go_binary` when it is a
`main` package. Each package with tests also becomes a `go_test` that compiles
its internal and external test files together, as `go test` does, and runs
from the package directory so tests find `testdata` and other relative paths.
Every external module that provides a package becomes a `go_module`:

- A vendored module is read from `vendor` when native automatic vendoring
  applies: the controlling Go version is at least 1.14 and the first-line
  workspace annotation matches the current mode. The directory is beside
  `go.work` in workspace mode or `go.mod` otherwise. Struo checks its
  consistency with the manifests. Older modules can also use vendor packages
  without module attribution; their files remain declared build inputs.
- A module replaced by a local directory, such as `replace example.com/m => ../`,
  is read from that directory, wherever it lies in the workspace.
- Any other module has its own cacheable fetch action. Native `go mod download`
  verifies its source and manifest against the selected `h1:` entries in
  `go.sum`, using an isolated module cache rather than trusting the host's
  extracted sources. Missing supported checksums fail with a native repair.
  Package compilation depends only on the modules it imports, directly or
  transitively, rather than every external module in the repository.

Compilation reads a consumer-scoped native-layout cache assembled from verified
module trees and the settled module metadata, with `GOPROXY=off`. Neither
metadata acquisition nor source acquisition trusts the host module cache.
See [Module downloads](#module-downloads) for proxy settings and private modules.

On a fresh clone, metadata actions can access the network, including for
requirements that no package imports. All relevant
requirements must settle before compilation because a late requirement can
upgrade an earlier choice. After that convergence, a package can compile
while an unrelated package's sources are still downloading. Builds do not
update `go.mod`, `go.sum`, `go.work`, or `go.work.sum`. Missing supported
checksums or requirements that need native root updates fail with a repair
command rather than silently choosing a different graph. Run that command, or
preview the change with
[`go_module_resolution`](/reference/prelude/go_module_resolution) and apply it
with `struo edit sources`.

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

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `go` | string | no | `go` on the search path | Go command used for discovery |
| `goos` | string | no | Go setting | Target operating system |
| `goarch` | string | no | Go setting | Target architecture |
| `tags` | list&lt;string&gt; | no | `[]` | Build tags used to select packages and compile them |
| `cgo` | bool | no | Go setting | Whether to select and compile cgo sources |
| `metadata_refresh` | string | no | `declared-pins-v1` | Change this value to look up module metadata again instead of reusing saved answers |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Text inputs available while deriving the graph |

Files behind build tags are part of the graph only when you list the tags in
`tags`. `struo test` needs the `goos` and `goarch` of your computer; for another
platform, use `struo build`.

Loading fails when it finds a setting it cannot follow: `GOFLAGS` other than
`-mod=readonly`, `GOEXPERIMENT`, `GODEBUG`, a non-default architecture level such
as `GOAMD64=v3`, or a `godebug` or `ignore` directive. Unset it, or declare the Go
targets yourself.

## Providers

The target emits `go_workspace`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | none |

## Direct Use

Build the module first, because Struo learns its targets during the first build.
Then list and test them:

```sh
struo build go
struo query targets
struo test
```

No `struo.star` is required. To configure the resolver explicitly, author a
target equivalent to:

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

## Sources

- [`go list`](https://pkg.go.dev/cmd/go#hdr-List_packages_or_modules) defines
  packages, files, imports, and providing modules.
- [`go mod graph`](https://pkg.go.dev/cmd/go#hdr-Print_module_requirement_graph)
  defines the module requirement graph.
