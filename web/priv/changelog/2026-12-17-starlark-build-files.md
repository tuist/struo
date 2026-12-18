---
title: Declare a whole build in Starlark with struo.star
date: 2026-12-17
---

A package can now declare its targets in a Starlark `struo.star` instead of
`struo.toml`, and the root `struo.star` can hold workspace settings, so a
workspace needs no TOML at all. Target kinds are callable functions, `load()`
shares macros between packages, and in a workspace with a root `struo.star`,
loading a file that defines target kinds makes them available without a
`[modules]` table.

[Migrate to Struo](https://github.com/tuist/struo/tree/main/packages/migrate-to-struo)
previews a conversion from Bazel and writes a separate copy on request.
Its report lists what changed and what still needs a manual edit. The
converter keeps executable generators, filtered test suites and Rust links
to native libraries, and platform `parents`.

A platform can extend another with `parents = ["base"]` and replace single
constraints with `constraints = {"libc": "musl"}`; changes to the parent
reach every child. A `genrule`'s `tools` now build for the machine running
Struo, so `--config platform=...` no longer cross-builds the tools a rule
runs. `--config` flags and tokens still apply to them, as `--define` does in
Bazel.

Agents can start a Starlark workspace from any built-in starter:
`struo edit materialize-example` and `struo query example` take `--starlark`,
and the matching MCP tools take `starlark: true`, to write the starter's
manifests as `struo.star`. `struo edit apply`, `struo edit toolchain`,
`struo edit triggers`, `struo connect`, and the MCP edit tools now edit
`struo.star` too, rewriting only the arguments that change, even when a target
is renamed. `glob()` returns the matching files and accepts `exclude`. As in
Bazel, `+` adds lists and other selects to a `select()`; in `struo.toml` the
same sum is written as `concat`. `srcs` accepts `select()`, and so do
`c_library` headers, include directories, defines, and compiler and linker
flags, and the Rust kinds' `rustc_flags` and `linker_flags`.
Triggers that a root `struo.star` declares can be activated like those in
`struo.toml`, and a trigger's configuration can name a declared `platform`
and set declared `flags`. Flag defaults and config settings now apply to
trigger runs as they do to `struo build`.

Rust binaries and tests that Struo builds from unchanged Bazel files now link
the C libraries their Rust dependencies use.

A target named in `srcs`, such as `srcs = ["./gen"]`, now passes the files it
generates to `c_library`, `genrule`, `filegroup`, the Rust kinds, and project
target kinds with a `srcs` dependency role. A Rust crate's `crate_root` can be
a generated file, and a checked-in crate root can declare a generated module.

Use `cmd_bash` for a `genrule` that needs Bash. With `executable = True`,
you can run its single output with `struo run` or use it as a tool in another
rule. Both forms work in `struo.star` and when Struo reads Bazel files.

A `test_suite` without `tests` runs every test
of its package that is not labeled `manual`, and its `tags` filter tests by
their labels, such as `tags = ["unit", "-slow"]`. A `rust_test` also matches
its `size`, which defaults to `medium`. Set `timeout_ms` separately.

`rust_test(crate = "./lib")` runs the unit tests inside a Rust library
without repeating its sources and dependencies, compiling with the output of
the library's build script when it has one. `c_library` dependents can
include public headers by workspace path, and `include_prefix`,
`strip_include_prefix`, and `textual_hdrs` work as in Bazel. Project target
kinds can declare a dependency role with `inherits = True` to take on the
dependencies of the targets in that role.

Macros ported from Bazel can keep their `native.` calls, including
`native.existing_rules()` and `native.<kind>(...)`. `package(default_visibility
= [...])`, `depset()`, and `glob(exclude_directories = 0, allow_empty =
False)` work as in Bazel, and a `struo.toml` can set the same default with a
`[package]` table.

The root manifest can declare typed flags with `string_flag`, `bool_flag`, and
`int_flag` (or `[flags.<name>]`), set them with `--config <flag>=<value>`, and
select on the token `<flag>=<value>`. `config_setting(match_all = [...])`
names a combination of tokens that wins in `select()`, `platform(...)` names a
configuration that `--config platform=<name>` applies, and any target can set
`target_compatible_with`. Incompatible targets are skipped when Struo picks
targets and fail with the missing tokens when named directly.

As in Bazel, building, running, or testing a target that depends on a target
it cannot see now fails, with the visibility entry that would allow it as the
repair. `+` also adds strings to a `select()`, so a `genrule` command can be
`"echo " + select({...}) + " > $@"`.
Files that targets named in `srcs` produce now reach `genrule` and
`filegroup` in the order `srcs` lists them, as in Bazel. Struo running
unchanged Bazel files now honors Skylib flags such as `string_flag` and
`bool_flag` in `config_setting(flag_values = ...)`.

Struo running unchanged Bazel files now skips targets that are incompatible
with the platform, and their dependents, instead of failing to load the
package; honors `--platforms` in `native_flags`, including platform
`parents`; refuses a dependency that `visibility` or a `package_group` does
not allow, failing only the target that depends on it; and runs a
`test_suite` with `struo test`, honoring its `tags` and counting a test's
`size` as a tag, as Bazel does.
