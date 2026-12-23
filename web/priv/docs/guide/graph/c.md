# C and C++ Static Libraries

Build C and C++ libraries with Struo, reuse them until a source file changes, and
link them into Rust, Zig, Go, Apple, or Android code.

If your project has a `CMakeLists.txt`, Struo can read it, so start with
[CMake](/guide/graph/cmake). Struo doesn't read Makefiles, so for those projects
you list the source files in `struo.star`, as this page shows. Your Makefile
keeps working beside it.

## Prerequisites

Install Struo with the [Getting Started guide](/guide/getting-started#installation).
You also need a C compiler and `ar`, and `c++` for C++ files:

```sh
cc --version
ar --version
c++ --version
```

## Declare targets

Start with one small library, then replace its files with yours.

### Declare a static library

Copy the example into your project:

```sh
struo edit materialize-example c_library c-library-minimal --destination native/math
```

You get a source file and its header:

```text
native/math/
├── include/
│   └── native_math.h
└── src/
    └── native_math.c
```

The command also adds a target for them to the `struo.star` at the root of your
project, and creates that file if you don't have one:

```starlark
def native_math():
    c_library(
        name = "native_math",
        srcs = ["src/*.c"],
        hdrs = ["include/native_math.h"],
        includes = ["include"],
    )

directory("native/math", native_math)
```

`hdrs` lists the headers other code can use. With `includes`, that code can write
`#include "native_math.h"` without the directory.

See your [target](/guide/concepts#target) and the command it accepts:

```sh
struo query targets
```

```text
targets:
  native/math/native_math (c_library) [build]
```

### Build the library

```sh
struo build native/math/native_math
```

The library is at `.struo/out/native/math/native_math/libnative_math.a`, or
`native_math.lib` on Windows. Set `output_name` to give the file another name.

Build again and the line says `cached`. Edit `native_math.c` and it compiles
again.

Name the target when you build. A plain `struo build` doesn't pick up targets like
this one, and `struo build --all` builds every one of them.

### Add C++ sources

List the C++ files next to the C files:

```starlark
c_library(
    name = "native_math",
    srcs = ["src/*.c", "src/*.cpp"],
    hdrs = ["include/native_math.h", "include/native_stats.hpp"],
    includes = ["include"],
)
```

Struo compiles `.c` files with `cc`, and `.cc`, `.cpp`, and `.cxx` files with
`c++`.

## Run and test your code

A `c_library` has no `struo run` or `struo test`, and Struo has no target kind for
a C or C++ program. Use the library from a target that can run.

This Zig program calls the C function. Save it as `native/math/zig/main.zig`:

```zig
const std = @import("std");
const c = @import("c");

pub fn main() void {
    std.debug.print("{d}\n", .{c.native_add(40, 2)});
}
```

Add its target to the `native_math` function in `struo.star`:

```starlark
    zig_binary(
        name = "answer",
        srcs = ["zig/main.zig"],
        deps = ["./native_math"],
        main = "zig/main.zig",
    )
```

```sh
struo run native/math/answer
```

Struo builds the library first, then runs the program, which prints `42`. A
[`zig_test`](/reference/prelude/zig_test) or
[`rust_test`](/reference/prelude/rust_test) can test the library in the same way.
If you already have a C program or test suite, build it with
[CMake](/guide/graph/cmake) or from a [script](/guide/scripted/).

## Manage dependencies

List one library in the `deps` of another:

```starlark
c_library(
    name = "stats",
    srcs = ["stats/*.c"],
    deps = ["./native_math"],
)
```

`stats` can include the headers of `native_math`, and whatever links `stats` gets
both.

Other languages use the library like this:

- Rust lists it in [`link_deps`](/guide/graph/rust#use-named-dependency-roles).
- Zig lists it in [`deps`](/guide/graph/zig#connect-c-and-c-libraries).
- Go lists it in `cdeps`, for code that uses cgo.
- [Apple](/guide/graph/apple) targets link it.
- [Android](/guide/graph/android) apps include its shared libraries when
  `android_abi` is set.

To use a library that is already compiled, list its shared libraries in
`dynamic_libraries`.

### Declare a header-only library

Leave out `srcs`:

```starlark
c_library(
    name = "headers",
    hdrs = ["include/native_math.h"],
    includes = ["include"],
)
```

## Set compiler options

Add flags and definitions to the target:

```starlark
hdrs = ["include/native_math.h"],
includes = ["include"],
copts = ["-O2", "-Wall"],
defines = ["NATIVE_MATH=1"],
```

`copts` applies to this library. `defines` also applies to the code that uses it.
To optimize only in a release build, choose the flags with
[`select`](/guide/graph/configuration#choose-values-with-select).

Set `compiler`, `cxx_compiler`, or `archiver` to use other tools, such as a cross
compiler. The [`c_library` reference](/reference/prelude/c_library) lists every
setting.

## Next steps

- [Zig](/guide/graph/zig) or [Rust](/guide/graph/rust#declare-targets): use the
  library from a program and its tests.
- [Apple](/guide/graph/apple) or [Android](/guide/graph/android): add the library
  to an app.
- [CMake](/guide/graph/cmake): build an existing CMake project without listing its
  files.
- [System Dependencies](/guide/graph/system-dependencies): use a library from
  outside the project.
