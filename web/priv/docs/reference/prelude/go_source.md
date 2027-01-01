# `go_source`

A `go_source` groups Go sources, embedded files, and dependencies without compiling them. Declare
one when several Go targets compile the same sources into their own package. They name it in their
`embed` role.

## Example

```starlark
go_source(
    name = "GreetingSources",
    srcs = ["internal/greeting/punctuation.go"],
    package = "./internal/greeting",
    importpath = "example.com/struo-go-comprehensive/internal/greeting",
)

go_library(
    name = "Greeting",
    srcs = ["internal/greeting/greeting.go"],
    dependencies = {"embed": ["GreetingSources"]},
    package = "./internal/greeting",
    importpath = "example.com/struo-go-comprehensive/internal/greeting",
)
```

Print the complete starter, with its source files:

```sh
struo query example go_source go-comprehensive
```

## Common Go Attributes

The following attributes are also accepted by `go_library`, `go_binary`, and
`go_test`.

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `module_root` | string | no | manifest package | Workspace-relative Go module root |
| `package`, `package_root` | string | no | target package | Go package pattern, with `package_root` as the Buck2-compatible alias |
| `go_work` | string | no | empty | Workspace-relative `go.work` file, otherwise `GOWORK=off` |
| `mod_mode` | string | no | `vendor` | `vendor` or `readonly`; external modules require the vendor mode |
| `go` | string | no | Go on `PATH` | Go command override |
| `goos`, `goarch` | string | no | host | Destination operating system and architecture |
| `cc`, `cxx` | string | no | host commands | C and C++ compilers used by cgo |
| `importpath`, `importmap` | string | no | empty | Public and compiler import identities |
| `package_name` | string | no | empty | Buck2-compatible public import identity |
| `importpath_aliases` | list&lt;string&gt; | no | `[]` | Bazel-compatible migration aliases |
| `embedsrcs`, `embed_srcs` | list&lt;string&gt; | no | `[]` | Files consumed by `//go:embed`, with Bazel and Buck2 spellings |
| `headers` | list&lt;string&gt; | no | `[]` | Buck2-compatible cgo header inputs |
| `header_namespace` | string | no | empty | Prefix for including the headers, as in Buck2 |
| `data`, `resources` | list&lt;string&gt; | no | `[]` | Runtime data globs and their Buck2-compatible spelling |
| `gc_goopts`, `compiler_flags` | list&lt;string&gt; | no | `[]` | Go compiler options using Bazel or Buck2 spelling |
| `assembler_flags` | list&lt;string&gt; | no | `[]` | Go assembler options |
| `tags`, `gotags`, `build_tags` | list&lt;string&gt; | no | `[]` | Go build constraint tags |
| `cgo` | bool | no | `false` | Enable cgo |
| `pure` | string | no | `auto` | Bazel-compatible cgo policy: `on`, `off`, or `auto` |
| `copts`, `cppopts`, `cxxopts`, `clinkopts` | list&lt;string&gt; | no | `[]` | C and C++ compiler, preprocessor, and linker options for cgo |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment passed to Go build actions |
| `trimpath` | bool | no | `true` | Remove host paths from compiled artifacts |
| `race` | string | no | `auto` | Race detector mode: `auto`, `on`, or `off` |
| `msan`, `asan` | string | no | `auto` | Memory or address sanitizer mode: `auto`, `on`, or `off` |
| `pgoprofile` | string | no | empty | Package-relative profile for profile-guided optimization |
| `coverage`, `coverage_enabled` | bool | no | `false` | Enable coverage instrumentation |
| `coverage_mode` | string | no | empty | Coverage mode: `set`, `count`, or `atomic` |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `go_package`, `go_dependency_set`, `c_provider` | Go packages, locked modules, and native providers |
| `embed` | `go_package` | Sources compiled into the same Go package |
| `cdeps` | `c_provider` | Native dependencies consumed through cgo |

## Providers and Verbs

The target emits `go_package` and exposes `build` with no output group.
