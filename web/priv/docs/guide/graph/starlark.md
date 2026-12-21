# Starlark Build Files

You can declare a whole Struo build in [Starlark](https://starlark-lang.org/),
the Python-like language Bazel uses for `BUILD` files, without writing any
`struo.toml`. Each package gets a `struo.star` that declares its targets,
shared `.star` files hold macros and custom target kinds, and the `struo.star`
at the workspace root holds workspace settings.

A `struo.star` accepts the same targets and settings as a
[`struo.toml`](/reference/manifest), and every command treats the two alike.
Pick Starlark when packages repeat the same declarations or you want logic
such as functions and loops. A package uses one file or the other, never both,
and one workspace can mix packages of each kind.

This page builds one small workspace step by step: a C library, a Rust library
that calls it, a release configuration, a macro, and a custom target kind.

## Start with one target

Every target kind is a function with the kind's name. Call it with the target
name and the kind's attributes as keyword arguments. This is
`native/answer/struo.star`:

```python
c_library(
    name = "answer",
    srcs = ["answer.c"],
    hdrs = ["answer.h"],
    includes = ["."],
)
```

The file's directory and the target name form the target id
`native/answer/answer`. Ask Struo what it loaded, then build:

```sh
struo query targets
struo build native/answer/answer
```

`struo query schema c_library` lists every attribute the kind accepts, with
its type and whether it is required.

## Depend on other targets

`deps` names the targets a target consumes. This Rust library in
`crates/greeting/struo.star` calls the C library:

```python
rust_library(
    name = "greeting",
    srcs = glob(["src/**/*.rs"]),
    crate_name = "greeting",
    edition = "2021",
    deps = ["native/answer/answer"],
)
```

A dependency is a [target id](/reference/manifest#target-identifiers):
`native/answer/answer` from the workspace root, or `./answer` and
`../answer/answer` relative to the package. `glob()` returns the
package files that match its patterns, so it works for any list of paths,
including headers. To leave files out, pass `exclude`, as in
`glob(["src/**/*.rs"], exclude = ["src/**/*_test.rs"])`. Struo notices when a
file starts or stops matching.

C sources can include a dependency's public headers by workspace path, such
as `#include "native/answer/answer.h"`, as in Bazel. `include_prefix` and
`strip_include_prefix` on a `c_library` change the path dependents use.

`visibility` limits which packages may depend on a target, for example
`visibility = ["subtree:apps"]`. See
[Connect targets with dependencies](/guide/graph/#connect-targets-with-dependencies).

## Choose values by configuration

`select()` picks a value from the active configuration. Here a `release`
token turns on a Rust feature:

```python
rust_library(
    name = "greeting",
    srcs = glob(["src/**/*.rs"]),
    crate_name = "greeting",
    edition = "2021",
    crate_features = select({
        "release": ["release"],
        "default": [],
    }),
    deps = ["native/answer/answer"],
)
```

Pass the token on the command line to build the release variant:

```sh
struo build crates/greeting/greeting --config token=release
```

As in Bazel, `+` adds a list or another `select()` to a select, as in
`["-Wall"] + select({"release": ["-O2"], "default": []})`. Each select picks
its branch on its own, and the results are joined in order. Strings add the
same way, so a `genrule` command can be
`"echo " + select({"release": "opt", "default": "fast"}) + " > $@"`.

`select()` works for `deps`, `srcs`, and any attribute the schema marks as
configurable, which includes `c_library` headers, include directories, and
compiler and linker flags, and the Rust kinds' `rustc_flags` and
`linker_flags`. [Configurations](/guide/graph/configuration) covers tokens,
platforms, and workspace defaults.

The root `struo.star` can declare typed flags and named conditions as in
Bazel. `string_flag`, `bool_flag`, and `int_flag` add a token such as
`mode=opt` that `--config mode=opt` sets, `config_setting(name = "linux_opt",
match_all = ["linux", "mode=opt"])` names a combination that wins over the
tokens it combines, and `platform(...)` names a configuration that
`--config platform=<name>` applies and other platforms can extend with
`parents`. A `genrule`'s `tools` build for the host. Any target can set
`target_compatible_with`, and the Bazel idiom
`select({"linux": [], "default": ["incompatible"]})` works.

## Generate files

A `genrule` runs a shell command that reads `srcs` and writes `outs`. Name it
in another target's `srcs` to compile what it writes. Here a header is filled
in from a template, and a C library includes it:

```python
# native/config/struo.star
genrule(
    name = "config_header",
    srcs = ["config.h.in"],
    outs = ["config.h"],
    cmd = "sed 's/@ANSWER@/42/' $< > $@",
)

c_library(
    name = "answer",
    srcs = glob(["src/*.c"]) + ["./config_header"],
)
```

```sh
struo build native/config/answer
```

The command uses Bazel's substitutions: `$<` is the only source, `$@` the
only output, `$(location ./tool)` the path of a file or target, and `$$` a
literal dollar sign. A program built in the workspace goes in `tools`, so
`cmd = "$(location ./count) $< > $@"` with `tools = ["./count"]` runs it.
Changing a file the command reads rebuilds the targets that use its output.
Use `cmd_bash` when the command needs Bash. If it writes a program, set
`executable = True` and list just one output. You can then run it with
`struo run` or use it in another rule's `tools`. See the
[generated tool example](/reference/prelude/genrule#generate-a-tool).

Three more kinds name other targets. `filegroup(name, srcs)` groups files,
including another target's outputs, so several targets can list them once.
`alias(name, actual)` is a second name for a target: building, running, or
testing it, and depending on it, use `actual`. `test_suite(name, tests)` names
a set of tests. Omit `tests` to run the package's tests except those labeled
`manual`. For example, `test_suite(name = "quick", tags = ["small", "-slow"])`
selects `rust_test` targets with `size = "small"` and no `slow` label.

`c_library`, `genrule`, `filegroup`, the Rust kinds, and target kinds you write with a
`srcs` dependency role (see the [Modules reference](/reference/modules/#generated-sources))
can take targets in `srcs`. A Rust crate can use a generated file as its
`crate_root` or import a generated module from a checked-in root. When an
entry such as `"./gen"` names both a file and a target, validation reports
`ambiguous_source` and shows how to write each.

## Reuse declarations with macros

A macro is a function that declares targets. Put it in a `.star` file and
`load()` it where you need it. This macro declares a library and its
integration test:

```python
# rules/macros.star
def rust_crate(name, deps = [], **kwargs):
    rust_library(
        name = name,
        srcs = glob(["src/**/*.rs"]),
        crate_name = name,
        edition = "2021",
        deps = deps,
        **kwargs
    )
    rust_test(
        name = name + "_test",
        srcs = glob(["tests/**/*.rs"]),
        crate_name = name + "_test",
        crate_root = "tests/" + name + "_test.rs",
        edition = "2021",
        deps = ["./" + name],
    )
```

`crates/greeting/struo.star` shrinks to one call, and the package gains a
test target:

```python
load("rules/macros.star", "rust_crate")

rust_crate(
    name = "greeting",
    crate_features = select({"release": ["release"], "default": []}),
    deps = ["native/answer/answer"],
)
```

```sh
struo test crates/greeting/greeting_test
```

To run the `#[cfg(test)]` unit tests inside the library as well, the macro
can add `rust_test(name = name + "_unit_test", crate = "./" + name)`, which
compiles the library's sources, flags, and dependencies as a test without
repeating them.

A `load()` path starts from the workspace root, or from the loading file's
directory when it begins with `./` or `../`. The targets a macro declares
belong to the package that calls it. Files follow the standard Starlark
dialect: `def` is allowed, while `if` and `for` work only inside functions.
`package_name()` returns the package being declared, such as
`crates/greeting`.

### Keep Bazel macro idioms

Macros written for Bazel can keep their `native.` calls. `native.glob`,
`native.package_name()`, and `native.repository_name()`, which returns `"@"`,
work as in Bazel, and `native.<kind>(...)` declares a target of any built-in
kind or of a kind the file loads. `native.existing_rules()` returns the
targets declared so far in the package, by name, and
`native.existing_rule(name)` returns one of them or `None`. A macro can use it
to declare a shared target only once:

```python
def c_lib_once(name, srcs):
    if native.existing_rule(name) == None:
        native.c_library(name = name, srcs = srcs)
```

`package(default_visibility = ["private"])` sets the visibility of every
target in the package that does not set its own. Call it once, before the
first target. `//visibility:public` and `//visibility:private` mean `public`
and `private`.

`depset(direct, transitive = [...], order = "default")` collects items across
macros, and `.to_list()` returns each item once, in `default`, `postorder`,
`preorder`, or `topological` order. Pass the list, not the depset, to a
target. `glob()` also takes `exclude_directories = 0`, which returns matching
directories as well as files, and `allow_empty = False`, which stops loading
when a pattern matches nothing.

## Write your own target kind

When no built-in kind fits, define one with `target_kind()`. This kind writes
a text file:

```python
# rules/stamp.star
def _stamp_impl(ctx):
    out = declare_output(ctx["label"]["name"] + ".txt")
    write_path(out, ctx["attr"]["text"] + "\n")
    return {"label_id": ctx["label"]["id"], "default_output": out}

stamp = target_kind(
    docs = "Writes `text` to <name>.txt.",
    attrs = [attr("text", "string", required = True, docs = "Text to write.")],
    providers = ["default_output"],
    verbs = [verb("build", ["default"])],
    impl = _stamp_impl,
)
```

Load it like a macro and call it like a built-in kind:

```python
# apps/hello/struo.star
load("rules/stamp.star", "stamp")

stamp(name = "version", text = "hello 0.1.0")
```

With a root `struo.star`, loading the file is enough to register the kind,
so `struo query schema stamp` and validation see it like any built-in kind. In
a workspace whose root is still a `struo.toml`, list the file in `[modules]
paths` there instead. Keep target kinds and
macros in separate files, because only target kinds can be loaded from a file
that defines them. The [Modules reference](/reference/modules/) covers
attributes, actions, providers, and verbs.

## Configure the workspace

The `struo.star` at the workspace root marks the workspace and holds its
settings. Each setting is a function that takes the keys of the matching
[root manifest table](/reference/manifest#root-only-tables):

```python
workspace(
    exclude = ["vendor"],
    configuration = {"tokens": ["release"]},
)
infrastructure(name = "remote", kind = "reapi", url = "grpcs://remote.example.com")
use_infrastructure(cache = {"provider": "remote"})
```

| Function | Sets |
| --- | --- |
| `workspace(...)` | Packages to include or exclude, and the default configuration |
| `toolchain(name = "...", ...)` | One toolchain instance |
| `secret_provider(name = "...", kind = "...", settings = {...})` | One secrets manager that `secret_from_provider` reads from |
| `infrastructure(name = "...", ...)` | One cache, execution, or artifact provider |
| `use_infrastructure(cache = ..., execution = ..., artifacts = ...)` | Which providers the workspace uses |
| `reporting(...)`, `local_cache(...)`, `local_execution_state(...)`, `coverage(...)`, `test_selection(...)` | The setting of the same name |
| `trigger(...)` | One trigger |

Only the root file can call these functions, and each one except
`toolchain`, `secret_provider`, `infrastructure`, and `trigger` at most once. An empty root
`struo.star` is valid. Tool versions, such as the Rust compiler, come from the
workspace `mise.toml`; see [Tool Requirements](/reference/modules/#tool-requirements).

## Let agents author the graph

Agents author and maintain a Starlark graph through the
[MCP server](/guide/harness) or the matching CLI commands, in this loop:

1. Find a target kind with `struo_list_target_kinds` and read its contract
   with `struo_query_schema` (`struo query target-kinds`,
   `struo query schema <kind>`).
2. Start from a runnable starter with `struo_materialize_example` and
   `starlark: true` (`struo edit materialize-example <kind> <slug> --starlark`).
   To read a starter before adapting it, call `struo_query_example` with
   `starlark: true` (`struo query example <kind> <slug> --starlark`).
3. Add, change, or remove targets with `struo_apply_edit` (`struo edit apply`).
   In a `struo.star` it rewrites only the arguments that change, so `glob()`,
   `select()`, and comments elsewhere stay as written. Targets that a macro or
   loop declares are refused with `declared_indirectly`; change those calls,
   and the macros in `.star` files, by editing the files directly. Check a new
   target kind with `struo_validate_module` (`struo query validate-module <path>`).
4. Check the whole graph with `struo_validate_workspace`
   (`struo query validate-workspace`) and repair each diagnostic.
5. Confirm what loaded with `struo_query_targets` (`struo query targets`),
   then build, run, or test.

Every built-in starter can be written as `struo.star`, and it declares the
same targets as its `struo.toml` form. A new package in a workspace whose root
uses `struo.star` gets a `struo.star` too. `struo edit toolchain`,
`struo edit triggers`, and `struo connect` edit the root `struo.star` the same
way.

## Limits

- Structural edits change only calls written directly in a `struo.star`. A
  target that a macro, a loop, or `**kwargs` declares is edited by hand.
- Attributes named `name`, `srcs`, `deps`, `dependencies`, or `visibility`
  mean the target fields of those names. A target kind attribute with one of
  those names goes in `attrs = {...}` instead.
- `package()` takes only `default_visibility`. `native.existing_rules()`
  shows a `select()` as `{"select": {...}}`, and a directory that
  `glob(exclude_directories = 0)` returns cannot be a source.
- A `struo.star` does not read Bazel files. To build an unchanged Bazel
  workspace, see [Bazel Workspaces](/guide/graph/bazel).
