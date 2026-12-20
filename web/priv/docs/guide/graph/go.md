# Go Builds and Tests

Build, run, test, cross-compile, and cache Go packages with Struo, including
vendored modules, cgo, and exported C libraries declared in `struo.toml`.

Struo models Go packages, executables, and tests as typed targets and invokes
the Go command directly. Vendored modules become queryable graph targets, and
ordinary builds stay offline.

## Prerequisites

Install the pinned Go toolchain through mise:

```sh
mise install
mise exec -- go version
```

## Build an existing module without configuration

Struo recognizes directories with a `go.mod`, selects module versions and
walks package imports itself, so no `struo.toml` is needed:

```sh
struo build go
struo query targets
struo test
```

Each package becomes a library or command target, each package with tests a
test target, and each external module a module target read from `vendor`, a
local replacement, or an independently cached download authenticated against
`go.sum`. Module metadata acquisition and minimal version selection run in
the graph. Once versions settle, a package compiles offline as soon as its
own source closure is ready, without waiting for unrelated source downloads.
Struo uses Go's `go/build` library to select source files and read cgo
directives. Struo owns package-to-module mapping, dependency traversal and
embed expansion. Graph loading does not invoke `go list` or `go mod graph`.
Native Go remains the compiler and an independent graph reference for tests.
Building the native root settles test package metadata, including imports used
only by tests, without compiling test binaries. Read-only queries can then
inspect the complete generated graph. A cold query does not execute missing
metadata producers; build the root first.
This path is experimental. Read-only graph replay and affected-test selection
require a supported native-installation configuration; unsupported or stale
discovery fails explicitly rather than returning a partial test set.
See the [`go_workspace` reference](/reference/prelude/go_workspace) for how targets are
named, how changed files select tests, and the current limitations.

Native `go.work` workspaces share version selection across all `use` modules
and honor workspace replacements. Both `go mod vendor` and `go work vendor`
trees build offline without requiring `go.sum` authentication for vendor files.
Struo checks explicit vendor requirements and replacements against the module
manifests. Non-vendored metadata acquisition reads exact `.mod` responses from
the configured module proxies, verifies their `go.sum` metadata checksums and
keeps the responses as graph outputs. It does not download unused source
archives. Source fetching remains a native `go mod download` action after
selection. An acquired archive checksum does not replace a missing declared
archive pin during ordinary builds. `GOFLAGS=-mod=readonly` keeps the native
lock-mutation constraint and disables automatic vendor mode.

The metadata path currently supports anonymous HTTP(S) and local file proxies.
Comma-separated proxies advance after HTTP 404 or 410; pipe-separated proxies
also advance after HTTP server or transport failures. Redirects are bounded
and cannot downgrade HTTPS. Authentication, integrity and resource-policy
failures are fatal rather than fallback conditions.
Direct VCS metadata acquisition, native GOAUTH/NETRC authentication and
GOINSECURE are unsupported. Private-module routing does not fall back to a
public proxy. Reaching an unsupported transport fails instead of loading a
partial graph. Source-download authentication remains separate.

To select a different package configuration, declare a `go_workspace` seed
with `goos`, `goarch`, `tags` and `cgo` attributes. Struo uses those same values
for source selection and compilation. Architecture feature tags use baseline
compiler defaults. Non-default architecture feature settings, `GOFLAGS` other
than `-mod=readonly`, `GOEXPERIMENT`, `GODEBUG`, FIPS overrides, module `ignore`
or `godebug` directives, SWIG and pkg-config discovery fail with explicit
diagnostics instead of a native-loader fallback. Declare explicit Go targets
when you need those settings.

Package discovery uses copied-inputs isolation so embed checks distinguish
regular files from user symlinks. A `read-only-workspace` override conflicts
with this policy and fails before probing. This compatibility gap remains
experimental; copied-inputs does not disable observation or caching.

Manifest parsing and source-hint inspection do not decode unrelated release
binaries as text. Package probes currently stage the local module inventory,
including unrelated generated files, so those files can invalidate discovery.

Declare targets by hand, as below, when a module needs settings that discovery
does not infer, such as cross-compilation or exported C libraries.

## Declare targets

### Declare a module

Create `struo.toml` beside `go.mod`:

```toml
[[target]]
name = "GoDependencies"
kind = "go_dependencies"
srcs = ["go.mod", "go.sum", "vendor/modules.txt"]

[target.attrs]
resolver_inputs = ["go.mod", "go.sum", "vendor/modules.txt"]

[[target]]
name = "Greeting"
kind = "go_library"
srcs = ["internal/greeting/*.go"]
deps = ["GoDependencies"]

[target.attrs]
package = "./internal/greeting"
importpath = "example.com/hello/internal/greeting"

[[target]]
name = "Hello"
kind = "go_binary"
srcs = ["cmd/hello/*.go"]
deps = ["Greeting", "GoDependencies"]

[target.attrs]
package = "./cmd/hello"

[[target]]
name = "GreetingTests"
kind = "go_test"
srcs = ["internal/greeting/*_test.go"]
deps = ["GoDependencies"]

[target.dependencies]
target_under_test = ["Greeting"]

[target.attrs]
package = "./internal/greeting"
coverage = true
labels = ["unit"]
```

`go_source` groups files that another target embeds into the same package;
connect it through the `embed` dependency role. Native dependencies used by
cgo belong under the `cdeps` role.

### Query before building

Inspect the graph before executing it:

```sh
struo query target-kinds
struo query schema go_binary
struo query targets --kind go_module
struo query verbs Hello
```

### Build, run, and test

Use the shared verb commands:

```sh
struo build Hello
struo run Hello
struo test GreetingTests
```

The test target compiles one Go test binary and writes
[JavaScript Object Notation](https://www.json.org/json-en.html) events, a
readable log, and normalized test results. Exact test names from
`struo query test-manifest` can be scheduled independently. With `coverage`
set, a Go coverage profile is written alongside the results.

### Start from the runnable starter

The `go-comprehensive` starter includes a first-party package, an embedded
source group, a runnable executable, a Linux cross-compiled executable, exact
tests with coverage, and the vendored `github.com/pkg/errors` module:

```sh
struo query example go_binary go-comprehensive --format json
```

## Manage dependencies

### Import external modules

Go stays authoritative for version selection and source verification. Update
and vendor dependencies before an ordinary Struo build:

```sh
go mod tidy
go mod vendor
```

`go_dependencies` reads the requirement graph from a Go 1.17 or newer `go.mod`,
checks the selected versions against `go.sum` and `vendor/modules.txt`, and
emits one `go_module` target for every vendored module that contributes a
package. The committed vendored source is part of every consuming action's
cache key.

Build and test actions run with `-mod=vendor`, `GOPROXY=off`, and
`GOSUMDB=off`, so they cannot fetch missing source. A missing checksum, a
version disagreement, or a vendored module absent from the requirement graph
fails while the graph loads.

For a `go.work` workspace, set `workspace_file`, include that file and every
relevant checksum file in `sum_files` and `resolver_inputs`, and create the
vendor tree with `go work vendor`. Consumers set `go_work` to the same
workspace-relative file.

## Cross-compile and export native libraries

Set `goos` and `goarch` on a binary or library to select its destination:

```toml
[[target]]
name = "HelloLinux"
kind = "go_binary"
srcs = ["cmd/hello/*.go"]
deps = ["Greeting", "GoDependencies"]

[target.attrs]
package = "./cmd/hello"
goos = "linux"
goarch = "amd64"
strip = true
```

Build tags, compiler, assembler, and linker flags, the race detector,
sanitizers, profile-guided optimization, and link-time string definitions are
also typed attributes. See the [`go_binary` reference](/reference/prelude/go_binary).

Set `build_mode` to `c-archive` or `c-shared` to expose a Go `main` package to
native consumers. Struo returns the generated header and library as a C
provider, including the Android
[Application Binary Interface](https://developer.android.com/ndk/guides/abis)
record when `android_abi` is set. Other supported build modes are `exe`, `pie`,
`plugin`, `shared`, and `archive`.

## Limitations

- `struo run` and `struo test` require a binary for the host operating system
  and architecture. Cross-compiled executables can be built but not run.
- Cross-platform cgo requires destination-compatible `cc` and `c++` commands.
- Hand-authored `go_dependencies` targets require a vendor tree produced by
  `go mod vendor` or `go work vendor`. Automatically discovered modules can
  resolve metadata and fetch verified sources through graph actions. Vendored
  graph discovery validates manifests and traverses packages itself. Builds
  do not update native dependency files;
  use native Go commands to repair missing sums or stale requirements.

## Target kinds

- [`go_workspace`](/reference/prelude/go_workspace)
- [`go_dependencies`](/reference/prelude/go_dependencies)
- [`go_module`](/reference/prelude/go_module)
- [`go_source`](/reference/prelude/go_source)
- [`go_library`](/reference/prelude/go_library)
- [`go_binary`](/reference/prelude/go_binary)
- [`go_test`](/reference/prelude/go_test)
- [`golangci_lint`](/reference/prelude/golangci_lint)

## Next steps

- [Linting](/guide/graph/linting): run golangci-lint as a cached graph target.
- [Testing and Scheduling](/guide/graph/testing): select and schedule exact Go
  tests across the graph.
- [Caching](/guide/scripted/caching): share build results across machines
  with a remote cache.
