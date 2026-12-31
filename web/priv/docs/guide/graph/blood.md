# Blood Builds and Tests

You can reuse builds of a [Blood](https://blood-lang.org) program and test its libraries without describing the project twice. Struo reads `workspace.blood` and `package.blood` for projects that use Blood 0.0.22.

::: cards
- checkup_list [Try a Blood workspace](/reference/prelude/blood_workspace): Check the compiler version, build one program and run a library's tests.

  Help me try Struo on a Blood project. Read https://struo.run/docs-markdown/guide/graph/blood for the exact steps. Check the project's toolchain version against Blood 0.0.22 and verify the host and Clang prerequisites before running a build.

  Use the existing workspace.blood and package.blood files. Build one program and run one library's tests, then repeat the build and show which results were reused. Report target names, output paths, and failures.

  Keep changes local and leave the existing workflow intact. Do not update the project's language version, publish, deploy, push, or change shared infrastructure without approval.
:::

<!-- reference -->

## Prerequisites

[Install Struo](/guide/getting-started#installation).
You also need [Clang](https://clang.llvm.org) 16 or newer, which Blood uses to compile
and link:

```sh
clang --version
```

You don't need to install Blood. Struo downloads the release your project names, on
Linux and on Macs with Apple silicon.

## Build an existing project without configuration

The examples use a workspace with a program in `hello` and a tested library in
`greeting`. This is `workspace.blood`, at the root:

```blood
Workspace {
    members: ["hello", "greeting"]
    toolchain: "0.0.22"
}
```

`toolchain` is required, because it tells Struo which compiler to download. A project
with one package and no workspace sets it in `package.blood`.

This is `greeting/package.blood`:

```blood
Package {
    name: "greeting"
}
```

This is `greeting/greeting.blood`:

```blood
namespace greeting

/// One line that greets `name`.
pub fn greet(name: str) -> str {
    "Hello, ${name}!\n"
}
```

This is `greeting/greeting_tests.blood`:

```blood
namespace greeting

test "greets by name" {
    assert greet("Blood") == "Hello, Blood!\n"
}
```

This is `hello/package.blood`. A package with an `entry` is a program:

```blood
Package {
    name: "hello"
    entry: "hello.main"
    deps: [Dep { name: "greeting" }]
}
```

This is `hello/main.blood`:

```blood
namespace hello

pub fn main() needs { std.sys.Stdio } fails { std.sys.IoError } {
    std.sys.Stdio.write_out(greeting.greet("Struo"))?
}
```

Build the workspace and list its [targets](/guide/concepts#target):

```sh
struo build
struo query targets
```

```text
targets:
  blood (blood_workspace) [build]
  blood.toolchain (blood_toolchain) [build]
  hello (blood_binary) [build, run]
  hello.check (blood_package) [build]
  hello.test (blood_test) [test]
  greeting.check (blood_package) [build]
  greeting.test (blood_test) [test]
```

Every package has a `.check` target, which looks for errors in all of its code, and a
`.test` target. A program also has a target with the name of its package. `struo build`
builds and checks everything. `struo build hello` only builds the program, so it doesn't
report errors in code the program never uses.

Run the program and the tests:

```sh
struo run hello
struo test
```

`struo run` prints a summary, then `Hello, Struo!`. Everything after `--` goes to the
program, as in `struo run hello -- --name Ada`. The program is at
`.struo/out/hello/bin/hello`.

To run the tests of one package, name its target:

```sh
struo test greeting.test
```

## What runs again after an edit

Struo gives each target only the packages it depends on, so an edit in one package
never affects the results of an unrelated one. Editing a test doesn't build a program
again, unless its package lists `batches`.

Blood turns a whole program into many small files, and Clang compiles each of them.
Struo saves the result of every file. After an edit, Blood reads the program again, and
Clang compiles only the files that came out different.

This helps when results come from somewhere else: a fresh checkout, a branch you built
before, CI, or a teammate's computer. While you edit on one computer, `blood build` is
faster, because it keeps a record of every function. Struo can do the same.

### Make edits faster on your computer

Create a `struo.star` next to `workspace.blood` with this line, which lets Blood keep its
record between builds:

```starlark
local_execution_state(enabled = True, max_size = "4GiB")
```

An edit then takes about as long as with `blood build`, and going back to code you built
before takes no compiling. The first build in this mode compiles everything.

Programs and checks built this way stay on the computer that built them, so they are not
shared with your team or CI. The setting applies to everyone who has this `struo.star`,
CI included. Leave the change uncommitted if CI should keep sharing programs. Builds with
`--remote` don't use the record, and share what they build. Test results are still
shared.

`max_size` guides cleanup and isn't a strict limit. The
[manifest reference](/reference/manifest#local-execution-state) has the details.

## Share builds and run them on other computers

Choose an [infrastructure provider](/guide/infrastructure/) to share results.
Checkouts in different directories reuse each other's results.

To [run the work on other computers](/guide/infrastructure/remote-execution), tell
Struo where Clang is on them. They also need the system's C library and linker, and
`awk` for tests:

```starlark
use_infrastructure(
    cache = {"provider": "workers"},
    execution = {
        "provider": "workers",
        "properties": {
            "blood": {"schema_version": 1, "clang": "/usr/bin/clang"},
        },
    },
)
```

```sh
struo build --remote
struo test --remote
```

Struo sends the Blood compiler along, so the computers don't need it. A package that
comes from Git is downloaded on them too, which needs `git` and access to the network.

## Use packages from outside the project

Add a package with Blood, and commit the `package.lock` it writes:

```sh
blood pkg add csv
struo build
```

Struo downloads the packages in `package.lock` once, and Blood checks them against it.
It never changes the lock. If a package is missing from it, run `blood pkg lock`.

C code that a package lists in its `ffi` block works too: Struo compiles its
`c_sources` and passes its `libs`, `lib_dirs`, `frameworks` and `ld_flags` to the linker.
Struo doesn't notice when a library installed on your computer changes. Keep a library
in the repository and name its directory in `lib_dirs` if it has to be tracked.

## Build for another platform

Struo builds for your computer unless you choose a platform:

```sh
struo build hello --config os=linux --config arch=arm64
```

It accepts Linux on `arm64` and `x86_64`, and macOS on `arm64`. Building for another
Linux architecture needs that architecture's C library and linker, and building for macOS
needs a Mac. If something is missing, the build stops instead of building for your own
computer. Tests and `struo run` always need the platform they are on.

## Change the defaults

Create a `struo.star` next to `workspace.blood` to change a setting:

```starlark
blood_workspace(
    name = "blood",
    srcs = ["workspace.blood"],
    resolver_inputs = ["workspace.blood", "package.lock", "**/package.blood"],
)
```

For example, tests see only the files of their own package and an empty environment.
Add `test_data = ["fixtures/**"]` for files they read elsewhere in the project, and
`test_env = {"LOG": "debug"}` for a variable. The
[`blood_workspace` reference](/reference/prelude/blood_workspace) lists every setting.

Testing a large program can take more than 1 GB of memory. If your computer runs out,
run fewer tests at once with `struo test --jobs 4`.

## Next steps

- [Run Tests](/guide/graph/testing): read failures and repeat a test.
- [Use Struo in CI](/guide/ci): share results between CI and your team.
- [Remote Execution](/guide/infrastructure/remote-execution): move builds off your
  computer.
