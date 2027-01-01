# `go_binary`

A `go_binary` builds a Go program, or a library that C code can call. Declare one for each `main`
package. For a module with a `go.mod`, Struo creates these targets through
[`go_workspace`](/reference/prelude/go_workspace).

## Example

`struo.star`:

```starlark
go_binary(
    name = "Hello",
    srcs = ["cmd/hello/main.go"],
    package = "./cmd/hello",
)
```

`cmd/hello/main.go`:

```go
package main

import "fmt"

func main() {
	fmt.Println("Hello, Struo!")
}
```

`go.mod`:

```go
module example.com/struo-go-minimal

go 1.26.0
```

Print a complete starter, with its source files:

```sh
struo query example go_binary go-binary-minimal
struo query example go_binary go-comprehensive
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `out` | string | no | empty | Exact output file name |
| `basename`, `output_name` | string | no | target name | Bazel and Buck2 output base-name spellings |
| `build_mode` | string | no | `exe` | `exe`, `pie`, `plugin`, `c-archive`, `c-shared`, `shared`, or `archive` |
| `linkmode` | string | no | `auto` | Bazel-compatible build mode alias |
| `link_style` | string | no | `static` | Buck2-compatible `static`, `static_pic`, or `shared` style |
| `link_mode` | string | no | `auto` | Buck2-compatible Go linker mode: `auto`, `internal`, or `external` |
| `gc_linkopts`, `linker_flags` | list&lt;string&gt; | no | `[]` | Go linker options |
| `external_linker_flags` | list&lt;string&gt; | no | `[]` | Options passed to the external linker |
| `x_defs` | map&lt;string, string&gt; | no | `{}` | Values for string variables set at link time, with `-X` |
| `strip` | bool | no | `false` | Strip symbol and debugging tables |
| `static` | string | no | `auto` | Static linking policy: `auto`, `on`, or `off` |
| `android_abi` | string | no | inferred | Android [Application Binary Interface](https://developer.android.com/ndk/guides/abis) directory for C shared outputs |
| `generate_exported_header` | bool | no | `false` | Buck2-compatible request for the header emitted by C archive and C shared modes |
| `args` | list&lt;string&gt; | no | `[]` | Arguments passed by `struo run` |
| `run_env` | map&lt;string, string&gt; | no | `{}` | Runtime environment values |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment names inherited before `run_env` overrides |

It also accepts every [common Go attribute](/reference/prelude/go_source#common-go-attributes).

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `go_package`, `go_dependency_set`, `c_provider` | Go packages, external modules, and C libraries |
| `embed` | `go_package` | Sources compiled into the same package |
| `cdeps` | `c_provider` | C libraries used through cgo |

## Providers

The target emits `go_package` and `struo_executable`. In the `c-archive` and `c-shared` build
modes it also emits `c_provider`, `native_linkable`, `apple_linkable`, and
`android_native_library`, with the generated header.

## Verbs and Outputs

| Verb | Output groups | Requires |
| --- | --- | --- |
| `build` | `binary` | none |
| `run` | `default` | `binary` |

Only `exe` and `pie` can run. Other build modes remain buildable outputs.
`struo run` writes its log and result marker under `.struo/out/<target>/run/`.
