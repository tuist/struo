# Migrate to Struo

Convert a Bazel workspace into `struo.star` packages without writing any Struo TOML. The converter reads a subset of Bazel declarations without running Bazel. It leaves the originals alone. Review `MIGRATION.md` and compare your builds before removing Bazel.

```sh
python3 -m migrate_to_struo WORKSPACE              # preview: prints each struo.star and the report
python3 -m migrate_to_struo WORKSPACE --out DIR    # writes a migrated copy to DIR
python3 -m migrate_to_struo WORKSPACE --in-place   # adds struo.star next to each BUILD file
```

Run it from this directory, or put this directory on `PYTHONPATH`. It refuses to overwrite an existing `struo.star` or `struo.toml`. Writing produces `MIGRATION.md` at the workspace root, and the exit status is 2 when anything was not migrated.

## What migrates

| Bazel | Struo |
| --- | --- |
| `rust_library`, `rust_binary`, `rust_test` from `rules_rust` | Same kind names. Native libraries in `link_deps` join `deps` |
| `cc_library` | `c_library` |
| `genrule` | Keeps `cmd`, `cmd_bash` and `executable = True`. Rewrites labels in both commands. An executable must have one output |
| `filegroup`, `alias` | Built-in kinds of the same names |
| `test_suite` | Keeps `tags` and explicit test references. Empty or omitted `tests` selects package tests except those labeled `manual`. Filters match test labels and size |
| `srcs = [":gen"]`, `srcs = ["//pkg:gen.h"]` on Rust targets, `cc_library`, `genrule`, `filegroup` | `srcs = ["./gen"]`, `srcs = ["pkg/gen"]`: the target, or the genrule that writes the named file |
| `//pkg:name`, `:name` | `pkg/name`, `./name` |
| `visibility`, `package(default_visibility)`, `package_group` | `visibility`, with each group expanded into `package:` and `subtree:` entries; Bazel's private default is written out, because Struo targets are public by default |
| `glob(include, exclude)` | The same `glob(include, exclude = ...)` |
| `select()` on `@platforms` OS and CPU | `select()` with `linux`, `macos`, `x86_64` and similar tokens |
| `config_setting(name = "release", ...)` on `values` or `define_values` | `select()` token `release` |
| `bool_flag`, `string_flag`, `int_flag` from bazel_skylib | The same flag in the root `struo.star`; `--//pkg:flag=value` in `.bazelrc` becomes `--config flag=value` |
| `config_setting` on skylib `flag_values` and `constraint_values` | `config_setting(match_all = [...])` in the root `struo.star` |
| `constraint_value`, `platform()`, `--platforms` | A token of the same name, `platform()` in the root `struo.star`, `--config platform=name`. The converter copies inherited constraints from a local parent chain, keeping the child's overrides. Later edits to the parent do not propagate |
| `target_compatible_with` | The same attribute, with constraint labels as tokens and `@platforms//:incompatible` as `incompatible` |
| `[...] + select(...)`, `select(...) + select(...)` | The same sum, which Struo resolves per configuration |
| `select()` on `srcs`, `hdrs`, `copts`, `local_defines`, `defines`, `includes`, `linkopts`, `rustc_flags` | The same `select()`, with `local_defines` written as `-D` flags in `copts` |
| `bazel build --config=release` from `.bazelrc` | `struo build --config token=release`, listed per line in `MIGRATION.md` |
| `MODULE.bazel` at the root | A root `struo.star` that marks the workspace and excludes `MODULE.bazel` |
| `rust_test(crate = ":lib")` | The same `crate`, with only the test's own `srcs` and `deps`; a test of a `rust_binary`, or one that sets `crate_root`, compiles the crate's sources and deps itself |
| `cc_library` private headers in `srcs`, `textual_hdrs`, `include_prefix`, `strip_include_prefix` | The same attributes; headers in `srcs` stay private |
| `size`, `timeout`, test `tags` | `size`, `timeout_ms`, `labels`. Without an explicit timeout, the converter uses Bazel's timeout for the size |
| `rust.toolchain(edition = ...)` in `MODULE.bazel` | Each Rust target's `edition` |

Read **Not migrated** first. Examples include macros loaded from `.bzl` files, external repositories, `crate_universe`, platform parents outside the workspace, and unsupported `select()` expressions. **Behaves differently** covers differences such as building tools in the target configuration. **Dropped** lists settings the converter removed, including `stamp`.

`struo edit`, the MCP edit tool and `struo connect` edit migrated `struo.star` files in place, rewriting only the arguments they change. Check hand edits with `struo query validate-workspace`. [Starlark Build Files](https://struo.run/docs/guide/graph/starlark) documents the format, and [Bazel Parity](https://struo.run/docs/guide/graph/bazel-parity) lists what Struo does differently from Bazel.

## Demo

The demo fixture `wordstats` is a Rust command line tool. It uses a Rust library, a C hashing library, three test targets, and a `loud` build configuration that a `.bazelrc --config` turns on, plus a `genrule` that runs the binary on a sample file. One command runs the whole before and after comparison:

```sh
mise exec -- python3 packages/migrate-to-struo/demo.py --struo target/release/struo
```

The script builds and tests a copy with Bazel 9.3.3. It converts another copy, removes its Bazel files and validates the resulting graph. It compares the default and `loud` outputs, the report produced with a generated executable, the cases selected by the `quick` suite, all test results, and the values selected by a parent and child platform. It also checks the original fixture's checksum.

### Walkthrough for filming

Run these from the repository root, each in its own shot.

1. Show the Bazel project, then build and test it.
   ```sh
   cd fixtures/bazel_to_struo
   cat app/BUILD.bazel
   bazelisk test //... && bazelisk run //app:wordstats -- "$PWD/app/sample.txt"
   ```
2. Preview the migration. Nothing is written yet, and the `genrule` becomes a Struo `genrule`.
   ```sh
   cd ../..
   PYTHONPATH=packages/migrate-to-struo python3 -m migrate_to_struo fixtures/bazel_to_struo
   ```
3. Write a migrated copy and read the report.
   ```sh
   (cd packages/migrate-to-struo && python3 -m migrate_to_struo ../../fixtures/bazel_to_struo --out /tmp/wordstats)
   cat /tmp/wordstats/app/struo.star /tmp/wordstats/MIGRATION.md
   ```
4. Remove Bazel from the copy and build it with Struo.
   ```sh
   cd /tmp/wordstats
   find . -name BUILD.bazel -delete && rm MODULE.bazel .bazelversion .bazelrc
   struo query validate-workspace
   struo build app/wordstats && .struo/out/app/wordstats/wordstats app/sample.txt
   struo build app/wordstats --config token=loud   # Bazel: --config=loud; run the path it prints
   struo test crates/textstats/quick
   struo test crates/textstats/integration_test
   struo test app/wordstats_test
   struo build app/sample_report && cat .struo/out/app/sample_report/sample_report.txt
   ```
5. Run `struo build app/wordstats` a second time to show the cache hit, then run `demo.py` to show the side-by-side comparison.

## Tests

```sh
python3 -m unittest discover -s packages/migrate-to-struo/tests
```
