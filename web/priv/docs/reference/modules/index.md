# Modules

A module is a Starlark file, ending in `.star`, that adds target kinds to a
project. A target kind has a schema that says what a target may set, an
implementation that declares the commands to run, and sometimes a resolver that
adds targets from a lockfile or another native manifest. Built-in kinds and your
own use the same functions, so you can add a kind without changing Struo.

To learn by building one, start with
[Write your own target kind](/guide/syntax#write-your-own-target-kind). These pages list every
function, field and option:

- [Target kind schema](/reference/modules/schema): `target_kind`, `attr`, `dep`, `verb`, `tool`, `example`, `source_reference`
- [Implementation context](/reference/modules/context): `ctx` fields and errors
- [Actions](/reference/modules/actions): `run_action`, `cmd_args`, sandboxes, memory and CPU
- [File and download actions](/reference/modules/file-actions): `copy_path`, `write_archive`, `download`, `git_acquire`, `fetch_response`
- [Deferred planning](/reference/modules/deferred): `expand_actions`, `defer_graph`
- [Local execution state](/reference/modules/local-state): keeping a compiler's own files between builds
- [Providers](/reference/modules/providers): fields that other targets and commands read, `transitive_set`
- [Host functions](/reference/modules/host-functions): reading the computer, matching files, decoding data
- [Starlark evaluation](/reference/modules/evaluation): `evaluate_starlark`
- [Toolchains](/reference/modules/toolchains): `toolchain_facts`, `toolchain_family`
- [Secrets in modules](/reference/modules/secrets): `secret` and its sources
- [Resolvers](/reference/modules/resolvers): adding targets from a lockfile
- [Native projects](/reference/modules/native-projects): `native_project`, `native_entry_point`
- [Test kinds](/reference/modules/tests): kinds that run tests
- [Lint kinds](/reference/modules/linting): kinds that run an analyzer
- [Built-in helpers](/reference/modules/helpers): functions that built-in kinds export
- [Loop helpers](/reference/modules/loops): helpers for writing `loop` targets

The installed version can print its own contract, with complete starters for a
build, a test and a lint kind:

```sh
struo query module-contract --format json
```

## Load a module

To declare a target of your own kind, load the kind in `struo.star`:

```starlark
load("modules/copy.star", "copy_generated")

copy_generated(name = "copy", srcs = ["notes.txt"])
```

A file that exports a target kind is a project module. Files that only define macros
are evaluated where they are loaded and are not project modules.

Some kinds never appear in `struo.star`, because a [resolver](/reference/modules/resolvers)
or a [native project](/reference/modules/native-projects) creates their targets. If
`struo.star` loads nothing from the file of such a kind, list the file:

```starlark
modules(paths = ["modules/*.star"])
```

This makes the kinds known to Struo and its queries. It does not make their names
available in `struo.star`, so a kind you call there still needs `load`.

Each file exports one or more target kinds as public symbols, which are module
globals that do not start with `_`. The symbol's name becomes the kind's name
unless the kind sets `kind`:

```starlark
def _copy_impl(ctx):
    out = declare_output("copied.txt")
    srcs = glob(ctx["srcs"])
    copy_path(
        srcs[0],
        out,
        inputs = srcs,
        identifier = ctx["label"]["id"] + ":copy",
    )
    return {
        "label_id": ctx["label"]["id"],
        "copied_file": out,
    }

copy_generated = target_kind(
    docs = "Copy one declared source file into the target output directory.",
    attrs = [],
    providers = ["copied_file"],
    verbs = [verb("build", ["default"])],
    impl = _copy_impl,
)
```

A project kind cannot reuse the name of a built-in kind.

Top-level names are shared between the files that define kinds. If two files both
define `_copy_impl` or a variable such as `token`, both use the one that loaded last, so
give each a name that no other file uses.

Module globals cannot change once a module has loaded. A resolver or
implementation that assigns into a module-level list or dictionary fails with
`Immutable`. Keep state in local values. Calling a host global again is cheap,
because Struo remembers the answer to a repeated question.

Check a module without running anything:

```sh
struo query validate-module modules/copy.star --format json
```

### Helpers every module can call

These functions are always available, without a `load`:

| Helper | Returns |
| --- | --- |
| `_configured_attr(ctx, name, default, extra_tokens = [])` | One attribute with `select` and `concat` resolved, or `default` when it is unset |
| `_configured_attrs(ctx, extra_tokens = [])` | Every attribute, resolved the same way |
| `_transitive_list(value)` | The items of a field that holds a list, a transitive set or `None` |
| `_test_output_dir(ctx)` | The directory for this test run's files, separate for each batch |
| `_portable_test_configuration(ctx, tool_attributes, tool_identity, env)` | The record described in [Portable test runs](/reference/modules/tests#portable-test-runs) |
| `_glob_literal(path)` | A glob that matches `path` itself, with `[`, `]`, `*` and `?` escaped |
| `_action_source_files(paths)` | A value for `source_files`; see [Name and describe actions](/reference/modules/actions#name-and-describe-actions) |
| `_action_metadata`, `_action_package`, `_action_platform`, `_action_context` | Parts of a `presentation` record |
| `_linkopt_groups`, `_dep_linkopt_groups`, `_linkopts_of_groups` | Link options grouped by library; see [Transitive sets](/reference/modules/providers#transitive-sets) |

Public functions and target kinds that built-in kinds export are available too.
Naming one in your code, outside a comment or string, loads it and everything it
needs. [Built-in helpers](/reference/modules/helpers) lists the
functions.
