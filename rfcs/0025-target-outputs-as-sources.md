# Target outputs as sources

Status: accepted; implemented

A target can name another target in `srcs`, as Bazel's `srcs = [":gen"]`
does, and receive the files that target produces as sources. This lets a
build generate code, headers, or data with one target and compile them with
another, without a hand-written custom kind for each pair. Four built-in kinds
from Bazel's general rules, `genrule`, `filegroup`, `alias`, and `test_suite`,
complete the picture.

## Why the earlier model could not express it

`srcs` held package-relative paths and glob patterns. Target kinds expand them
with `glob()` during analysis, which reads the host filesystem, so a file that a
dependency will produce does not exist yet and was dropped. Struo also had no
shared notion of the files a target produces for its dependents: the `paths`
a build reports include intermediates such as object files, and each kind's
provider uses its own keys.

## A `files` provider names a target's default files

A target kind that produces files meant for its dependents lists `files` in its
`providers` and returns a `files` key: the workspace-relative paths of those
outputs, in order. This is the equivalent of Bazel's `DefaultInfo.files`. The
key is generic; any kind can offer it, and `struo query schema` shows which do.

## A kind opts in with a `srcs` dependency role

A kind accepts targets in `srcs` by declaring a dependency role named `srcs`
that requires `files`:

```python
deps = [dep("srcs", ["files"], "Targets whose files are compiled as sources.")]
```

`c_library`, `genrule`, and `filegroup` declare it, and so can project kinds.
The role is ordinary: it appears in `struo query schema`, in the graph target's
`dependency_edges`, and in `ctx["deps_by_role"]`.

## A target reference in `srcs` becomes a dependency

After all manifests of the workspace load, so every target id is known, an
entry of `srcs` that is a [target identifier] (`./gen`, `../tools/gen`, or
`tools/gen` from the workspace root), contains no glob syntax (`*`, `?`, `[`),
names a target in the graph other than the target itself, and is not an
existing file, moves from `srcs` to the `srcs` dependency role. Selects and
concats on `srcs` resolve first, so a branch can name a target. This happens
for every kind; what differs is validation:

- A kind with no `srcs` role gets an `unsupported_source_target` diagnostic
  attached to the graph target, so validation reports it and `struo build`
  fails with it. Its repairs list the kinds that accept targets in `srcs`.
  The Rust kinds are the motivating case: they read crate sources through a
  resolver while the graph loads, so they cannot see a file another target
  generates.
- A named target whose kind does not provide `files` fails with
  `incompatible_dependency_provider`, whose repairs list the kinds that do.
- Visibility applies with `srcs` as the attribute.
- An entry that names a target and is also an existing file stays a path, and
  workspace validation reports `ambiguous_source` with two repairs: write the
  file as a pattern only it matches (`[g]en`), or rename or move the file.
- A literal entry that matches neither a file nor a target keeps the existing
  `missing_source` diagnostic, which now lists nearby target names, closest
  spelling first.

Moving the entry to a role during loading, rather than storing a new kind of
`srcs` entry, keeps the graph records and every consumer of `dependency_edges`
unchanged: `struo query target` shows `dependencies.srcs`, query expressions
follow `DEPENDS_ON`, and affected-test selection reports the dependency input
that changed. `struo edit` rewrites manifests, not loaded graphs, so it keeps
the entry as written in `struo.star` and `struo.toml`.

## Kinds see generated files through `glob()`

During analysis, the `files` of `srcs` dependencies are appended to
`ctx["srcs"]`, and `glob()` returns any of those paths unchanged even though
the file does not exist yet. Kinds that expand `ctx["srcs"]` with `glob()`,
such as `c_library` and custom kinds, therefore receive generated sources
without changes and pass them to actions as declared inputs. Scheduling
already runs a dependency before its dependents, and input hashing already
reads dependency outputs after they are produced, so caching and remote
execution need no new mechanism. A change to a generator's inputs rebuilds its
outputs and then every consumer whose action inputs include them.

`c_library` treats headers in `srcs`, generated or not, as private: its
compile actions read them and add their directories with `-I`, and dependents
do not see them.

## Producers and general kinds

The built-in kinds live in a toolchain-neutral prelude module.

- `filegroup(name, srcs)` returns the files its `srcs` match plus the files of
  the targets it names.
- `genrule(name, srcs, outs, cmd, tools, shell, env)` runs `cmd` from the
  workspace root and returns its `outs`. It supports `$(location x)`,
  `$(locations x)`, `$(execpath x)`, `$(execpaths x)`, `$(rootpath x)`,
  `$(rootpaths x)`, `$<`, `$@`, `$(SRCS)`, `$(OUTS)`, `$(RULEDIR)`, `$(@D)`,
  and `$$`; any other `$` form fails analysis with the supported list. The
  shell is resolved on the host (`bash`, then `sh`, or the `shell` attribute)
  rather than a fixed `/bin/sh`, and PATH is built from the shell's directory
  and the system directories so the action key does not depend on the
  caller's shell. `tools` names targets the command runs; `$(location)` of a
  tool is its executable.
- `alias(name, actual)` and `test_suite(name, tests)` stand for other targets.

Two more `dep(...)` options carry the last two kinds:

- `attribute = True` says the role is written as the attribute of the same
  name. Each entry of that attribute becomes a dependency in the role while
  the graph loads, and the attribute keeps its value. `genrule` `tools`,
  `alias` `actual`, and `test_suite` `tests` use it, so they are written as in
  Bazel rather than under `dependencies`.
- `forwards = True` says the target stands for the targets in the role. While
  the graph loads, an edge to such a target in any role is replaced by edges
  to what it forwards to, flattening chains; a cycle fails loading. On the
  command line, `struo build`, `run`, and `test` resolve the named target the
  same way, reading only the manifests involved. A forwarding target that
  stands for several targets is built as several roots, and tested as one
  test schedule.

## Agents and tools

`struo_query_schema` lists `files` among a kind's providers and shows the
`srcs`, `tools`, `actual`, and `tests` roles with their `attribute` and
`forwards` flags. Each new kind ships a starter (`genrule-minimal`,
`filegroup-minimal`, `alias-minimal`, `test-suite-minimal`) and `c_library`
gains `c-library-generated-header`.

## Deviations from the draft

- The draft made the `srcs` role reserved and required `files` for every kind.
  The implementation leaves the role to each kind, so a kind opts in by
  declaring it and other kinds report `unsupported_source_target`.
- The ambiguity check runs in workspace validation, and the entry stays a file
  path so the build does not silently pick one meaning.
- `alias`, `test_suite`, and `genrule` `tools` needed the `attribute` and
  `forwards` options, which the draft did not cover.

## Open questions

- Whether `glob()` should also match generated files by pattern, as Bazel's
  `glob()` does not.
- How the Rust kinds place generated modules where `rustc` finds them.
- Whether `genrule` tools should build in a separate host configuration.
- Whether `test_suite` should select tests by tags, as Bazel's can.

[target identifier]: /reference/manifest#target-identifiers
