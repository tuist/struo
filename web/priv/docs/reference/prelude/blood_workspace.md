# `blood_workspace`

A `blood_workspace` reads `workspace.blood`, or a single `package.blood`, and creates the
targets of every package it lists. Struo finds the file at the root of your workspace on its
own, so declare this target only to change one of the settings below. For projects in other
directories, name them in [`workspace(projects = [...])`](/reference/manifest#native-projects).

## Example

```starlark
blood_workspace(
    name = "blood",
    srcs = ["workspace.blood"],
    resolver_inputs = ["workspace.blood", "package.lock", "**/package.blood"],
)
```

Print a complete starter, with its source files:

```sh
struo query example blood_workspace blood-workspace-native-project
struo query example blood_workspace blood-package-with-dependency
```

The [Blood page](/guide/graph/blood) shows how to use it.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `clang` | string | no | newest on `PATH` | Name or path of Clang, 16 or newer |
| `checksums` | map&lt;string, string&gt; | no | `{}` | SHA-256 of the compiler archive for each platform, such as `linux-x86_64`, to try a Blood release Struo does not know |
| `test_data` | list&lt;string&gt; | no | `[]` | Files outside a package that its tests read |
| `test_env` | map&lt;string, string&gt; | no | `{}` | Environment variables for the tests |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Manifests to read |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `blood_package`, `blood_binary` | Set by Struo to the programs and checks of the workspace |

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | none |

## Targets it creates

These are the targets, where `blood` is the name of the `blood_workspace`:

| Target | Kind | Purpose |
| --- | --- | --- |
| `<package>` | [`blood_binary`](/reference/prelude/blood_binary) | Program of a package with an `entry` |
| `<package>.check` | [`blood_package`](/reference/prelude/blood_package) | Check of all code in the package |
| `<package>.test` | [`blood_test`](/reference/prelude/blood_test) | Tests of the package |
| `blood.toolchain` | [`blood_toolchain`](/reference/prelude/blood_toolchain) | The compiler |
| `blood.packages` | [`blood_packages`](/reference/prelude/blood_packages) | Packages from outside the project, when there are any |

A program whose package has the same name as the `blood_workspace` is called
`<package>.program`.

Building the workspace target builds every program and runs every check. `struo test`
runs the tests of every package.

Struo reads the manifests itself, and Blood reads them again when it compiles. Struo
stops at a manifest it can't read and at a dependency that is not in the workspace.

## What each target depends on

Every command gets a copy of the packages it needs and of nothing else, with a
`workspace.blood` that lists only those. It includes the grants for packages it takes from
outside the project. Hidden files are left out. A symbolic link in a package stops the
build, as it does in Blood.

| Command | Files |
| --- | --- |
| Program | `.blood` files of the package and its `deps`, without tests |
| Check | The same, with the tests of the package itself and its `test_deps` |
| Test | The same as the check, with every file of the package, and `test_data` |

A package with an `ffi` block that names C code or libraries always adds every file. One
that lists `batches` also adds its tests, because Blood stops when a batch has no files.

The Blood release, the version and content of Clang, the linker, the version of the C
library, and the platform are part of the cache key. With
[local execution state](/reference/manifest#local-execution-state), so is the content of
the LLVM library that Blood compiles with.

## Remote execution

Workers don't need Blood. They need Clang 16 or newer, the C library and linker of their
system, `/bin/sh`, and `awk` and `mktemp` for tests. They need `git` and network access
to fetch packages from outside the project. Set `OSFamily` and `Arch` in the provider's
`platform`, and describe Clang in the properties of the execution provider:

| Property | Value |
| --- | --- |
| `blood.schema_version` | `1` |
| `blood.clang` | Absolute path of Clang on the worker |

```starlark
use_infrastructure(
    execution = {
        "provider": "workers",
        "properties": {
            "blood": {"schema_version": 1, "clang": "/usr/bin/clang"},
        },
    },
)
```

Change the worker image or the properties when you update Clang on the workers, because
Struo can't look at it.
