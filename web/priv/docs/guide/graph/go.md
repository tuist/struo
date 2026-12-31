# Go Builds and Tests

After you change one Go command, you can reuse results for unrelated packages. Start with `struo build` so Struo can find the packages in your `go.mod` or `go.work` project.

::: cards
- checkup_list [Try a Go module](/reference/prelude/go_workspace): Run one package's tests and check what a second build skips.

  Help me try Struo on an existing Go module. Read https://struo.run/docs-markdown/guide/graph/go for the exact steps. Check the Go version and inspect go.mod or go.work and any build-time scripts.

  Build before querying targets, then choose a safe package test target from the discovered names. Run its tests and repeat the build to show cache reuse. Report the program's output path, test totals, and commands that failed. Don't run an application with external side effects.

  Keep changes local and preserve the Go workflow. Do not update dependencies, push, publish, deploy, or change shared infrastructure without approval.
:::

<!-- reference -->

## Prerequisites

[Install Struo](/guide/getting-started#installation),
and the Go version your project uses:

```sh
go version
```

## Build an existing module without configuration

The examples use a module with a program in `cmd/hello` and a tested package in
`internal/greeting`. Run the commands next to `go.mod`:

```sh
struo build
struo query targets
```

Build first. Struo learns a module's targets during the first build, and a query
before that asks you to build.

The list has one [target](/guide/concepts#target) for each package. You can
ignore the long names that start with `go-`:

```text
  go (go_workspace) [build]
  go_cmd_hello (go_binary) [build, run]
  go_internal_greeting (go_library) [build]
  go_internal_greeting_test (go_test) [build, test, test-discovery]
```

Each line has a name, a kind, and the commands the target accepts. Run the tests:

```sh
struo test
```

```text
struo: ran 1 test batches across 1 local workers, 1 passed, 0 failed, 5126 ms
  go_internal_greeting_test: 1 passed, 0 failed, 0 skipped (1 total)
```

Run the program by its target name:

```sh
struo run go_cmd_hello
```

Struo prints a summary, then what the program printed. If the program fails,
Struo quotes its output and gives the path of the log. The program starts again
on every run.

Build a second time and every line says `cached`. After an edit, Struo builds only
the package you changed and those that import it.

## Work with one target

A name comes from the package's directory, with `_test` for its tests. Copy it
from `struo query targets`:

```sh
struo build go_cmd_hello
struo test go_internal_greeting_test
struo run go_cmd_hello -- --name Ada
```

Everything after `--` goes to the program. The built program is at
`.struo/out/go_cmd_hello/go_cmd_hello`.

To list one kind, add `--kind`:

```sh
struo query targets --kind go_binary
```

A passing test is reused until its code or a file in its package changes. Tests
start with an almost empty environment and a private `HOME`. If a test needs a
variable from your shell, [declare it](#declare-targets) as a `go_test` and name
the variable in `env_inherit`. If it must reach a live service every time, run it
from a [script that always runs](/guide/scripted/caching#run-a-script-every-time).

## Manage dependencies

Add a module with Go, then build:

```sh
go get github.com/pkg/errors
go mod tidy
struo build
```

Struo uses the versions Go would choose, downloads them, and checks them against
`go.sum`. It never changes `go.mod` or `go.sum`. If it reports a missing checksum,
run `go mod tidy`.

A `go.work` file and `replace` directives work too, as long as every local module
is inside the project.

### Use private modules

Struo can't sign in to a private module proxy or a private Git server. Copy the
modules into the repository instead, and Struo builds from the copy without
downloading anything:

```sh
go mod vendor
struo build
```

For a `go.work` workspace, use `go work vendor`.

## Build for another platform

Create `struo.star` next to `go.mod` and choose the platform for the whole module:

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
    goos = "linux",
    goarch = "arm64",
    cgo = False,
    tags = ["netgo"],
)
```

`resolver_inputs` lists the module files Struo reads. It finds your Go files
itself. Leave out the settings you don't need. For example, keep only `tags` to
turn on a build tag for your own platform.

Build the program and copy it to the other machine. Don't use `struo run` or
`struo test` on it, because they need the platform you are on.

With cgo, you also need C and C++ compilers for the other platform.

### Check your Go settings

Struo stops with an error when it finds a setting it can't follow while reading a
module: `GOFLAGS` other than `-mod=readonly`, `GOEXPERIMENT`, `GODEBUG`, a
`godebug` or `ignore` line in `go.mod`, SWIG, or cgo with `pkg-config`. Unset it if
you can, or declare the targets yourself.

Struo builds with `-trimpath`. A test that expects a full path from
`runtime.Caller` behaves as it does under `go test -trimpath`.

## Declare targets

Declare targets yourself for settings that apply to one program, such as linker
flags, or to build a C library from Go.

### Declare a module

Targets you declare read their dependencies from `vendor/`, so run
`go mod vendor` first. Then create `struo.star` next to `go.mod`:

```starlark
go_dependencies(
    name = "GoDependencies",
    srcs = ["go.mod", "go.sum", "vendor/modules.txt"],
)

go_library(
    name = "Greeting",
    srcs = ["internal/greeting/*.go"],
    deps = ["GoDependencies"],
    package = "./internal/greeting",
    importpath = "example.com/hello/internal/greeting",
)

go_binary(
    name = "Hello",
    srcs = ["cmd/hello/*.go"],
    deps = ["Greeting", "GoDependencies"],
    package = "./cmd/hello",
)

go_test(
    name = "GreetingTests",
    srcs = ["internal/greeting/*_test.go"],
    deps = ["GoDependencies"],
    dependencies = {"target_under_test": ["Greeting"]},
    package = "./internal/greeting",
    coverage = True,
)
```

```sh
struo build Hello
struo run Hello
struo test GreetingTests
```

With `coverage = true`, the coverage profile is at
`.struo/out/GreetingTests/test/coverage.out`.

[`go_binary`](/reference/prelude/go_binary),
[`go_library`](/reference/prelude/go_library), and
[`go_test`](/reference/prelude/go_test) list the settings, including build tags,
compiler and linker flags, the race detector, and profile-guided optimization.

### Import external modules

`go_dependencies` needs Go 1.17 or newer in `go.mod`. After you change a
dependency, update the copy before you build:

```sh
go mod tidy
go mod vendor
```

If `go.mod`, `go.sum`, and `vendor/` don't agree, Struo stops and names the
module.

For a `go.work` workspace, run `go work vendor`. Set `workspace_file` on the
[`go_dependencies`](/reference/prelude/go_dependencies) target, and `go_work` on
the targets that use it.

## Cross-compile and export native libraries

Set the platform on one target to build it next to the version for your own
computer:

```starlark
go_binary(
    name = "HelloLinux",
    srcs = ["cmd/hello/*.go"],
    deps = ["Greeting", "GoDependencies"],
    package = "./cmd/hello",
    goos = "linux",
    goarch = "arm64",
    strip = True,
)
```

To call Go from C, Apple, or Android code, set `build_mode` to `c-archive` or
`c-shared` on a `main` package. Other native targets can then list it in `deps`
and receive the library and its header. For Android, also set `android_abi`.

If your Go code uses C libraries through cgo, list them as
`cdeps` in `dependencies`. A [`c_library`](/guide/graph/c) works there.

## Next steps

- [Linting](/guide/graph/linting): run golangci-lint and reuse its results.
- [Run Tests](/guide/graph/testing): read failures and run a single test.
- [Test Selection](/guide/graph/test-selection): run only the tests a
  change can affect.
- [Use Struo in CI](/guide/ci): share results between CI and your team.
