# Bazel Workspaces

Try one build without rewriting your `BUILD` files or installing Bazel. Struo uses your local compilers. Support is experimental, so compare the result with a Bazel build before you rely on it.

::: cards
- checkup_list [Compare one Bazel target](/reference/prelude/bazel_workspace): Check which settings work and run a local build and test.

  Assess one Bazel build and test target with Struo. Read https://struo.run/docs-markdown/guide/graph/bazel for the exact steps and compatibility limits. Inspect MODULE.bazel or WORKSPACE, BUILD files, .bzl files, and .bazelrc without translating them.

  Choose safe local targets, check the compilers, and record the build and test results. Repeat the Struo build and report cache reuse or failures.

  Compare outputs only if you can run an installed Bazel binary offline. Inspect the executable path before running it. If it points to Bazelisk or another launcher, skip the comparison and tell me why. Even a version check can download Bazel.

  Keep changes local and preserve the Bazel workflow. Do not push, publish, deploy, or change shared infrastructure. Report unsupported settings rather than removing them to make the trial pass.
:::

<!-- reference -->

## Prerequisites

[Install Struo](/guide/getting-started#installation),
and Python 3, which Struo uses to run Bazel tests and to prepare external
repositories.

Struo compiles with the tools it finds on your `PATH`, such as `cc`, `rustc`,
`go`, or `javac`. Install the versions your project expects, because a version
chosen in `MODULE.bazel` may not be the one that is used.

## Start from an existing MODULE project

The examples use a C program and a test in the package `//cc`. Run the commands
next to `MODULE.bazel`. A project that has only a `WORKSPACE` or `WORKSPACE.bazel`
file works the same way:

```sh
struo query targets
struo build
```

The first command lists a [target](/guide/concepts#target) for each Bazel rule:

```text
targets:
  bazel (bazel_workspace) [build]
  bz_cc_g (bazel_target) [build]
  bz_cc_h (bazel_binary) [build, run]
  bz_cc_t (bazel_test) [build, test, test-discovery]
  bazel_ready (bazel_resolved_graph) [build]
```

`struo build` builds the same rules as `bazel build //...`, so it skips those
tagged `manual`. Build again without a change and every line says `cached`.

Run the tests:

```sh
struo test
```

```text
struo: ran 1 test batches across 1 local workers, 1 passed, 0 failed, 1541 ms
  bz_cc_t: 1 passed, 0 failed, 0 skipped (1 total)
```

Tests run every time, even when nothing changed.

Run the program by its target name:

```sh
struo run bz_cc_h
```

Struo prints a summary, then what the program printed. If the program fails, Struo
quotes its output and gives the path of the log.

A program started this way isn't in its runfiles directory, as it would be with
`bazel run`. If it opens a data file by a relative path, it won't find it. Look the
file up through the runfiles library or `$0.runfiles` instead. Tests do start in
their runfiles directory.

## Work with one target

Turn a label into a name by adding `bz_` and replacing `/` and `:` with `_`.
`//cc:h` becomes `bz_cc_h`:

```sh
struo build bz_cc_h
struo test bz_cc_t
```

The files are under
`.struo/out/bz_cc_h/execroot/bazel-out/<configuration>/bin/`, and the build prints
their paths.

To see which tests a change can affect, pass the files you changed. Then run those
tests by name:

```sh
struo query affected-tests --changed-path cc/g.c
struo test bz_cc_t
```

`struo test --changed-path`, which does both at once for other project types, can
stop with `heap budget exhausted` in a `MODULE.bazel` workspace.

## Manage dependencies

Keep declaring dependencies with `bazel_dep` and your existing rules. Struo has its
own version of the common rules for C and C++, Go, Java, Protobuf, Python, Rust,
Shell, and Swift, and loads custom rules from your `.bzl` files. If it can't load a
rule or a repository, the build stops and names it.

Struo doesn't write `MODULE.bazel.lock`. Update that file with Bazel.

## Change flags

Struo reads the `.bazelrc` in your workspace, including `import` lines and named
configurations. It ignores the `.bazelrc` files in your home and system
directories.

To use a named configuration or add a flag, declare the workspace in a
`struo.star` next to `MODULE.bazel`:

```starlark
bazel_workspace(
    name = "bazel",
    srcs = ["MODULE.bazel"],
    native_flags = ["--config=ci", "--compilation_mode=opt"],
)
```

Flags apply to the whole workspace, so you can't pass one to a single
`struo build`. `--config` on the `struo` command line is a
[Struo configuration](/guide/graph/configuration) and doesn't select a Bazel one.

Check the flags you rely on. Struo follows the common ones, such as `--copt`,
`--linkopt`, `--define`, `--platforms`, `--test_env`, and your own `--//package:flag`
settings. It ignores a flag it doesn't know without a warning.

To leave packages out, add `exclude_packages = ["path/to/package"]`. The
[`bazel_workspace` reference](/reference/prelude/bazel_workspace) lists the other
settings.

## Compatibility wrapper

Pass Bazel arguments through `struo bazel --`. Struo handles `build` and `test` when you give them one full label and no flags:

```sh
struo bazel -- build //cc:h
```

Everything else, such as `bazel build //...`, `bazel query`, or a command with a
flag, runs the Bazel you have installed, with its own cache. If Bazel isn't
installed, those commands fail. Set `STRUO_BAZEL_PATH` to choose which Bazel runs.

See [`struo bazel`](/reference/cli/bazel).

## Report a workspace that doesn't load

If Struo fails to read your workspace, or builds something different from Bazel,
[export a copy](/guide/graph/ecosystems#report-a-native-graph-that-loads-wrong)
that shows the problem and open an issue. Look through the copy before you share
it.

## Next steps

- [Run Tests](/guide/graph/testing): read failures and repeat a test.
- [Starlark](/guide/graph/starlark): write new targets in a language
  close to your `BUILD` files.
- [Bazel Alternatives](https://struo.run/compare/bazel-alternatives): decide whether to move away from
  Bazel.
