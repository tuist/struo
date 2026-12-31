# Starlark

If a Rust library needs a C library, you shouldn't have to remember which to build first. Describe the connection in `struo.star` using Starlark, a small language similar to Python. Then ask Struo to build the Rust library.

::: cards
- checkup_list [Connect two targets](/reference/modules/): Add a missing dependency and check that both parts build together.

  Help me connect two local build targets with Starlark. Read https://struo.run/docs-markdown/guide/graph/starlark for the exact steps. Inspect the existing root struo.star and loaded helpers, and query the target-kind schemas before choosing attributes or dependency roles.

  Add only the missing declaration or dependency. Validate the edited graph, list the resolved targets, and build the consuming target. Run its existing safe tests and repeat the build to check reuse. Report the dependency relationship, commands, and output paths.

  Keep changes local and preserve existing comments and targets. Do not push, publish, deploy, or change shared infrastructure. Show the diff and any unsupported or unverified behavior.
:::

<!-- reference -->

[Starlark](https://starlark-lang.org/) is a small language that resembles
Python. Bazel uses it for `BUILD` files. Struo uses it for everything you can
express in its [language](/guide/language): targets, your own target kinds,
workspace settings, and [loops](/guide/loops).

The code goes in two kinds of files:

- One `struo.star`, at the root of the workspace, declares its targets and holds
  its settings.
- Other `.star` files hold functions that `struo.star` loads.

[Loops](/guide/loops) has its own page.

## Start with one target

You need a C compiler and Rust. Start in an empty directory and create a C
library with one function:

```c
// native/answer/answer.h
int answer(void);
```

```c
// native/answer/answer.c
#include "answer.h"

int answer(void) { return 42; }
```

Every target kind is a function with the kind's name. Call it with the target
name and the kind's attributes as keyword arguments. `directory` says where the
targets of a function live. Save this as `struo.star`:

```starlark
def answer():
    c_library(
        name = "answer",
        srcs = ["answer.c"],
        hdrs = ["answer.h"],
        includes = ["."],
    )

directory("native/answer", answer)
```

The directory, called a **package**, and the target name form the target id
`native/answer/answer`. Ask Struo what it loaded, then build:

```sh
struo query targets
struo build native/answer/answer
```

`struo query schema c_library` lists every attribute the kind accepts, with
its type and whether it is required.

## Depend on other targets

`deps` names the targets a target consumes. This Rust library calls the C
library:

```rust
// crates/greeting/src/lib.rs
extern "C" {
    fn answer() -> i32;
}

pub fn greeting() -> String {
    let release = cfg!(feature = "release");
    format!("answer {}, release {release}", unsafe { answer() })
}
```

Declare it at the end of `struo.star`, and name the C library in `deps`:

```starlark
def greeting():
    rust_library(
        name = "greeting",
        srcs = glob(["src/**/*.rs"]),
        crate_name = "greeting",
        edition = "2021",
        deps = ["native/answer/answer"],
    )

directory("crates/greeting", greeting)
```

```sh
struo build crates/greeting/greeting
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
token turns on a Rust feature of the library:

```starlark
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

`struo.star` can also declare [flags, named conditions, and
platforms](/guide/graph/configuration#declare-typed-flags). The functions follow
Bazel's names.

## Generate files

A `genrule` runs a shell command that reads `srcs` and writes `outs`. Name it
in another target's `srcs` to compile what it writes. Here a header is filled
in from a template, and a C library includes it:

```c
// native/config/config.h.in
#define ANSWER @ANSWER@
```

```c
// native/config/src/config.c
#include "config.h"

int configured_answer(void) { return ANSWER; }
```

```starlark
def config():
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

directory("native/config", config)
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

```starlark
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

Add a test for the library:

```rust
// crates/greeting/tests/greeting_test.rs
#[test]
fn includes_the_answer() {
    assert!(greeting::greeting().contains("42"));
}
```

In `struo.star`, add the `load` line at the top and replace the `greeting` function
and its `directory` line with one call. `directory` passes the arguments after the
function on to it, and the package gains a test target:

```starlark
load("rules/macros.star", "rust_crate")

directory(
    "crates/greeting",
    rust_crate,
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
belong to the package that calls it. `struo.star` and the files it loads can
use `if` and `for` at the top level, and f-strings such as `f"{name}_test"`.
Files that define target kinds follow the standard Starlark dialect, where
`if` and `for` work only inside functions.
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

```starlark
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

```starlark
# rules/stamp.star
def _stamp_impl(ctx):
    out = declare_output(ctx["label"]["name"] + ".txt")
    write_path(out, ctx["attr"]["text"] + "\n")
    return {"label_id": ctx["label"]["id"], "default_output": out, "files": [out]}

stamp = target_kind(
    docs = "Writes `text` to <name>.txt.",
    attrs = [attr("text", "string", required = True, docs = "Text to write.")],
    providers = ["default_output", "files"],
    verbs = [verb("build", ["default"])],
    impl = _stamp_impl,
)
```

`providers` names what other targets can use. `files` lets them name a `stamp`
target in their `srcs`. If your kind has an attribute called `name`, `srcs`,
`deps`, `dependencies`, or `visibility`, set it through `attrs = {...}`, because
those names belong to every target.

Load it like a macro and call it like a built-in kind:

```starlark
# struo.star
load("rules/stamp.star", "stamp")

stamp(name = "version", text = "hello 0.1.0")
```

Loading the file is enough to register the kind, so `struo query schema stamp` and
validation see it like any built-in kind. Keep target kinds and
macros in separate files, because only target kinds can be loaded from a file
that defines them. The [Modules reference](/reference/modules/) covers
attributes, actions, providers, and verbs.

## Configure the workspace

`struo.star` marks the root of the workspace and holds its settings. Each setting is a
function:

```starlark
workspace(
    projects = [".", "ios"],
    configuration = {"tokens": ["release"]},
)
infrastructure(name = "remote", kind = "reapi", url = "grpcs://remote.example.com")
use_infrastructure(cache = {"provider": "remote"})
```

The [manifest reference](/reference/manifest#settings) lists every setting. Call them
outside `directory(...)`, and each one except those with a `name` and `trigger` at
most once. An empty `struo.star` is valid. Declare the
[tools your targets use](/guide/graph/system-dependencies) in the same file. See [Tool Requirements](/reference/modules/#tool-requirements) for how Struo resolves tools you don't declare.

## Edit the file from a tool

`struo edit apply` and its [MCP tool](/guide/agent-playbook#create-and-run-a-typed-graph)
add, change, and remove targets in `struo.star`. They keep your comments and
rewrite only what changes. You edit a target by hand when code creates it, such
as a macro.

To see a working declaration of a kind, print one of its examples:

```sh
struo query example rust_binary rust-binary-minimal
```

## Next steps

- [Modules reference](/reference/modules/): everything a target kind can do.
- [Loops](/guide/loops): write a workflow as a function.
- [Configurations](/guide/graph/configuration): platforms, flags, and `select`.
- [Bazel](/guide/graph/bazel): build a workspace that has Bazel files.
