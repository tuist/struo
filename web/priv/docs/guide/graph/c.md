# C and C++ Static Libraries

If two programs use the same C or C++ code, you can compile it once for both. Put the compiled code in a static library, a file you link into each program. The programs can use another language, such as Rust or Zig.

::: cards
- checkup_list [Cache a native library](/reference/prelude/c_library): Check whether a second build can reuse the library without recompiling it.

  Help me declare one C or C++ static library with Struo. Read https://struo.run/docs-markdown/guide/graph/c for the exact steps. If CMakeLists.txt already describes it, explain that option first; preserve any Makefile workflow.

  Check the compiler and archiver, declare sources and headers, and build the library twice. Show the archive path and the second build's cache result. If a local consuming target exists, verify that it links and runs its existing tests.

  Keep changes local. Do not install tools, alter public library behavior, push, publish, deploy, or change shared infrastructure without approval. Report the diff and any verification gaps.
:::

<!-- reference -->

## Prerequisites

[Install Struo](/guide/getting-started#installation).
You also need a C compiler and `ar`, and `c++` for C++ files:

```sh
cc --version
ar --version
c++ --version
```

## Declare targets

Start with one small library, then replace its files with yours.

### Declare a static library

Create a source file and its header:

`native/math/src/native_math.c`:

```c
#include "native_math.h"

int native_add(int lhs, int rhs) {
    return lhs + rhs;
}
```

`native/math/include/native_math.h`:

```c
#pragma once

int native_add(int lhs, int rhs);
```

Then add a target for them to the `struo.star` at the root of your project, or
create that file:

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
