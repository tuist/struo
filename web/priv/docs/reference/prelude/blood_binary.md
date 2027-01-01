# `blood_binary`

A `blood_binary` builds the release version of a Blood program.
[`blood_workspace`](/reference/prelude/blood_workspace) creates one for each package with an
`entry`. You don't declare it yourself.

To see a project that leads to one, print its starter:

```sh
struo query example blood_binary blood-workspace-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package` | string | yes |  | Name in `package.blood` |
| `dir` | string | no | workspace root | Directory of the package |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Files in `srcs` that can't affect the result |
| `entry` | string | yes |  | Main function, such as `app.main` |
| `output_name` | string | no | `package` | File name of the program |
| `clang` | string | no | newest on `PATH` | Name or path of Clang, 16 or newer |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `blood_toolchain`, `blood_packages` | The compiler, and packages from outside the project |

## Providers

The target emits `blood_binary` and `struo_executable`, so it can go into a
[container image](/guide/graph/containers).

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `binary` |
| `run` | `default` |

The program is at `.struo/out/<target>/bin/<output_name>`.

## How the program is built

Struo builds a program in three steps. Blood turns the program and everything it uses into
files of LLVM's intermediate code. Clang compiles each file, and Struo caches each result
on its own. Clang then links the program. After an edit, the first step runs again, and
only the files that came out different are compiled.

With [local execution state](/reference/manifest#local-execution-state), a build for your
own platform is one step instead. Blood keeps its record of every function and compiles
only the functions an edit affects. It uses the LLVM library of your system, version 18
or newer, and otherwise Clang. The results stay on your computer, and Struo refuses
`--remote`. Builds for another platform still use the three steps.

Blood doesn't report errors in functions that the program never reaches. The
[checks](/reference/prelude/blood_package) of its packages do. `struo build` runs them,
and building only the program doesn't.

The program is linked against the system's C library and has no debug information.
Choose a platform with `--config os=linux --config arch=arm64`. Struo builds for Linux on
`arm64` and `x86_64` and for macOS on `arm64`, and stops when it can't.
