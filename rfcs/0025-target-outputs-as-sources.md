# Target outputs as sources

Status: draft

A target can name another target in `srcs`, as Bazel's `srcs = [":gen"]`
does, and receive the files that target produces as sources. This lets a
build generate code, headers, or data with one target and compile them with
another, without a hand-written custom kind for each pair.

## Why the current model cannot express it

`srcs` holds package-relative paths and glob patterns. Target kinds expand them
with `glob()` during analysis, which reads the host filesystem, so a file that a
dependency will produce does not exist yet and is dropped. Struo also has no
shared notion of the files a target produces for its dependents: the `paths`
a build reports include intermediates such as object files, and each kind's
provider uses its own keys.

## A `files` provider names a target's default files

A target kind that produces files meant for its dependents lists `files` in its
`providers` and returns a `files` key: the workspace-relative paths of those
outputs, in order. This is the equivalent of Bazel's `DefaultInfo.files`. The
key is generic; any kind can offer it, and `struo query schema` shows which do.

## A target reference in `srcs` becomes a dependency

When the graph loads, an entry in `srcs` that is a [target identifier]
(`./gen`, `../tools/gen`, or `tools/gen` from the workspace root) and names a
target in the graph becomes an edge in the reserved dependency role `srcs`
instead of a path. Entries with glob syntax are never target references. An
entry that names both a target and an existing file is ambiguous and fails with
an `ambiguous_source` diagnostic whose repairs show both spellings.

The `srcs` role requires the `files` provider. Referencing a target whose kind
does not offer it fails validation with the target, the attribute, and the
kinds nearby that do. Visibility applies as it does to `deps`. Selects and
concats on `srcs` resolve first, so a branch can reference a target.

## Kinds see generated files through `glob()`

During analysis, the files that `srcs` dependencies provide are appended to
`ctx["srcs"]`, and `glob()` returns any literal path from that set unchanged
even though the file does not exist yet. Kinds that expand `ctx["srcs"]` with
`glob()`, such as `c_library` and custom kinds, therefore receive generated
sources without changes, and pass them to actions as declared inputs.
Scheduling already runs a dependency before its dependents, and input hashing
already reads dependency outputs after they are produced, so caching and remote
execution need no new mechanism.

Kinds that resolve their sources while the graph loads, such as the Rust kinds,
which read crate sources through a resolver, do not see generated sources
through this path. They reject a `srcs` dependency with a diagnostic until they
add their own support.

## Producers

Two built-in kinds produce `files`:

- `filegroup` returns its `srcs`, including other targets' files.
- `genrule` runs a command with Bazel's `$(location)`, `$(locations)`, `$<`,
  `$@`, `$(SRCS)`, `$(OUTS)`, and `$(RULEDIR)` substitutions, resolves its
  shell through the toolchain rather than a fixed `/bin/sh`, and returns its
  `outs`.

## Agents and tools

`struo_query_schema` lists `files` among a kind's providers, and the `srcs`
role appears in `dependency_edges` like any other role, so `query deps` and
affected-test selection follow it. A change to a generator's inputs selects the
tests of every target that uses its files. `struo edit` keeps target references
in `srcs` as written.

## Open questions

- Whether `glob()` should also match generated files by pattern, as Bazel's
  `glob()` does not.
- How the Rust kinds place generated modules where `rustc` finds them.

[target identifier]: /reference/manifest#target-identifiers
