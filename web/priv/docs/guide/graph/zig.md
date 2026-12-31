# Zig Builds and Tests

To test the same `math` module your Zig program imports, give the program and its tests a shared dependency in `struo.star`. Keep `build.zig` for your usual Zig build. By default, Struo recompiles debug builds.

::: cards
- checkup_list [Connect a Zig module and test](/reference/prelude/zig_binary): Build the program and run its tests before deciding whether to remove debug information for caching.

  Help me declare a small Zig module, binary, and test with Struo. Read https://struo.run/docs-markdown/guide/graph/zig for the exact steps. Check the Zig version and LLVM support, and preserve build.zig for the existing workflow.

  Build the named binary, run its tests, and report output paths and test totals. Explain that default debug builds compile again; ask before setting strip = True for a cache trial, then build twice and report the observed cache result. Don't run cross-compiled output on the wrong host.

  Keep changes local. Do not push, publish, deploy, or change shared infrastructure. Show the diff and checks you couldn't run.
:::

<!-- reference -->

Keep `build.zig` for `zig build`. Describe the parts you want Struo to build in a `struo.star` beside it.

## Prerequisites

[Install Struo](/guide/getting-started#installation),
and the Zig version your project uses:

```sh
zig version
```

Zig must include LLVM, which the official downloads do.

## Declare targets

Start with a program, a module it uses, and a test. If you have a project
already, use your own files in place of these.

### Declare a module, binary, and test

Create three files. This is `src/math.zig`:

```zig
pub fn add(a: i32, b: i32) i32 {
    return a + b;
}
```

This is `src/main.zig`:

```zig
const std = @import("std");
const math = @import("math");

pub fn main() void {
    std.debug.print("{d}\n", .{math.add(40, 2)});
}
```

This is `src/math_test.zig`:

```zig
const std = @import("std");
const math = @import("math");

test "adds two numbers" {
    try std.testing.expectEqual(@as(i32, 42), math.add(40, 2));
}
```

Save this as `struo.star` in the directory that contains `src/`:

```starlark
zig_library(
    name = "math",
    srcs = ["src/**/*.zig"],
    main = "src/math.zig",
    import_name = "math",
)

zig_binary(
    name = "hello",
    srcs = ["src/**/*.zig"],
    deps = ["./math"],
    main = "src/main.zig",
)

zig_test(
    name = "math_tests",
    srcs = ["src/**/*.zig"],
    deps = ["./math"],
    main = "src/math_test.zig",
)
```

`main` is the file Zig starts from. `import_name` is the name other code passes to
`@import`, and `deps` gives a target access to the module.

See your [targets](/guide/concepts#target) and the commands they accept:

```sh
struo query targets
```

```text
targets:
  math (zig_library) [build]
  hello (zig_binary) [build, run]
  math_tests (zig_test) [build, test, test-discovery]
```

### Build and run

```sh
struo build hello
struo run hello
```

The program is at `.struo/out/hello/hello`, and its documentation is in
`.struo/out/hello/hello.docs`. `struo run` prints a summary, then `42`. If the
program fails, Struo quotes its output and gives the path of the log. The program
starts again on every run.

Name the target when you build. A plain `struo build` doesn't pick up targets like
these, and `struo build --all` builds every one of them. A target you
[declare for a subdirectory](/guide/syntax#give-each-directory-its-targets) has a
name that starts with it, as in `tools/hello/hello`.

### Run the test

```sh
struo test
```

```text
struo: ran 1 test batches across 1 local workers, 1 passed, 0 failed, 4274 ms
  math_tests: 1 passed, 0 failed, 0 skipped (1 total)
```

Use `struo test math_tests` to run one test target. Its log is at
`.struo/out/math_tests/test/zig-test.log`.

## Cache Zig builds

By default, Struo compiles Zig programs and tests every time, because Zig's debug
information can differ between identical builds. Set `strip = true` to leave it
out and reuse the result:

```starlark
main = "src/main.zig",
strip = True,
```

Build twice, and the second build says `cached`. You lose debug information, so
keep `strip` off for a target you are debugging. The flags `-fno-strip` and
`-fno-llvm`, and arguments read from an `@file`, also make Struo compile every
time.

## Manage dependencies

### Import locked Zig packages

Add a package with Zig, which records its address and hash in `build.zig.zon`:

```sh
zig fetch --save https://example.com/math-1.0.0.tar.gz
```

Then declare a `zig_dependencies` target and use it from your program:

```starlark
zig_dependencies(name = "zig_dependencies", srcs = ["build.zig.zon"])

zig_binary(
    name = "hello",
    srcs = ["src/**/*.zig"],
    deps = ["zig_dependencies"],
    main = "src/main.zig",
)
```

```sh
struo build hello
```

Struo downloads the packages, checks their hashes, and leaves `build.zig.zon` as
it is. If an entry has an address but no hash, the build stops and shows the
`zig fetch` command that prints it. Packages with a local `path` work too.

Your program imports a package under its name in `build.zig.zon`. Build once
before you run `struo query targets`, so Struo knows the packages.

### Choose packages and modules

By default you get every package except lazy ones. To include a lazy package, or
only some packages, name them:

```starlark
packages = ["math"],
```

Struo uses the module that a package's `build.zig` adds under the package's name,
or `src/root.zig`. If a package needs another file, name it:

```starlark
module_paths = {"special_package": "third_party/zig/special/source/main.zig"},
```

If a package imports options that its `build.zig` creates with `b.addOptions()`,
declare them as [`zig_options`](/reference/prelude/zig_options) and connect them
with `package_deps`.

The [`zig_dependencies` reference](/reference/prelude/zig_dependencies) covers
these settings and packages you keep in the repository.
[`zig_dependency_update`](/reference/prelude/zig_dependency_update) prepares
changes to `build.zig.zon` for you to review.

### Connect C and C++ libraries

List a [`c_library`](/guide/graph/c) in `deps`, then import its functions as `c`:

```starlark
zig_binary(
    name = "answer",
    srcs = ["zig/main.zig"],
    deps = ["./native_math"],
    main = "zig/main.zig",
)
```

```zig
const std = @import("std");
const c = @import("c");

pub fn main() void {
    std.debug.print("{d}\n", .{c.native_add(40, 2)});
}
```

To import the C functions under another name, or to share them between Zig
targets, use [`zig_c_library`](/reference/prelude/zig_c_library).

## Build for release or another platform

Set the mode and the platform on the target:

```starlark
main = "src/main.zig",
mode = "release_fast",
target = "aarch64-linux",
strip = True,
```

`mode` is `debug`, `release_safe`, `release_small`, or `release_fast`. Leave out
`target` to build for your own computer. You can build for another platform, but
don't use `struo run` or `struo test` on the result, because they need the platform
you are on.

To stop when the wrong Zig version is installed, set `zig_version = "0.16.0"`.

## Build libraries and configured variants

Use [`zig_static_library`](/reference/prelude/zig_static_library) or
[`zig_shared_library`](/reference/prelude/zig_shared_library) when C, Apple, or
Android code links your Zig code. List your module in `deps`, as the program above
does.

For Zig code that a tool writes during the build, use
[`zig_generated_library`](/reference/prelude/zig_generated_library).

### Tune compiler jobs for independent targets

When many small targets compile at once, each Zig process also starts its own
workers. Limiting them to one can help:

```starlark
zigopt = ["-j1"],
```

Time your build before and after, because this can slow down a large target.

## Next steps

- [C and C++](/guide/graph/c): declare the C library your Zig code uses.
- [Run Tests](/guide/graph/testing): read failures and repeat a test.
- [Use Struo in CI](/guide/ci): share results between CI and your team.
- [Zig target kinds](/reference/prelude/zig_binary): every setting of a Zig
  program.
