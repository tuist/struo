# `go_library`

A `go_library` compiles one Go package. Declare one for each package that other Go targets import.
For a module with a `go.mod`, Struo creates these targets through
[`go_workspace`](/reference/prelude/go_workspace).

## Example

```starlark
go_library(
    name = "Greeting",
    srcs = ["internal/greeting/*.go"],
    deps = ["GoDependencies"],
    package = "./internal/greeting",
    importpath = "example.com/hello/internal/greeting",
)
```

Print the complete starter, with its source files:

```sh
struo query example go_library go-comprehensive
```

## Attributes

It accepts every [common Go attribute](/reference/prelude/go_source#common-go-attributes), such as
the package, build tags, cgo, and the target platform, and this one:

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `x_defs` | map&lt;string, string&gt; | no | `{}` | Values for string variables set at link time, as in Bazel |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `go_package`, `go_dependency_set`, `c_provider` | Go packages, locked modules, and native providers |
| `embed` | `go_package` | Sources compiled into the same package |
| `cdeps` | `c_provider` | Native dependencies consumed through cgo |

## Providers, verbs, and outputs

The target emits `go_package`. Its verb is `build`, with the `library` output group. It writes
`.struo/out/<target>/lib<target>.a`, or the extension that the target platform uses.
