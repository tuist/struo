# Starlark Build Files

Declare a whole Struo build in Starlark. Each package's `struo.star` declares
its targets the way a Bazel `BUILD` file does, `load()` shares macros and
target kinds between packages, and the root `struo.star` holds workspace
settings. No `struo.toml` is needed.

A `struo.star` declares exactly what a `struo.toml` in the same directory
would. Struo evaluates it to that manifest, so `struo query`, validation, the
[MCP server](/reference/mcp/), and builds see the same targets whichever
format a package uses. A package has one or the other: a directory with both
fails to load. Discovery, `include`, and `exclude` treat both files alike.

## Declare targets

Every target kind is a function named after the kind. Call it with keyword
arguments:

```python
rust_library(
    name = "greeting",
    srcs = glob(["src/**/*.rs"]),
    crate_name = "greeting",
    edition = "2021",
    crate_features = select({"release": ["release"], "default": []}),
    deps = ["native/answer/answer"],
    visibility = ["subtree:apps"],
)
```

The arguments map onto the [manifest](/reference/manifest#targets) fields:

| Argument | Becomes |
| --- | --- |
| `name`, `srcs`, `deps`, `dependencies`, `visibility` | The target field of the same name |
| Any other keyword | An entry in `[target.attrs]` |
| `attrs = {...}` | Entries in `[target.attrs]`, for an attribute named like a target field |
| A keyword set to `None` | Nothing; the attribute keeps its default |

Dependencies use Struo [target identifiers](/reference/manifest#target-identifiers):
`native/answer/answer` from the workspace root, or `./answer` and
`../native/answer` from the package. Bazel labels such as `//native/answer`
are not target identifiers.

These functions are also available:

- `select({token: value, ...})` chooses a value by configuration token, as
  `{ select = {...} }` does in TOML. It works for `deps` and for configurable
  attributes. See [Configurations](/guide/graph/configuration).
- `glob(patterns)` returns `patterns` unchanged, because `srcs` already take
  glob patterns. It rejects `exclude`.
- `package_name()` returns the package being evaluated, such as
  `crates/greeting`.

Files use the standard Starlark dialect, like a Bazel `BUILD` file: `def` is
allowed, `if` and `for` are not allowed at the top level.

## Share macros with load

Put functions that several packages use in a `.star` file and load them:

```python
# rules/macros.star
def rust_crate(name, deps = [], **kwargs):
    rust_library(name = name, srcs = glob(["src/**/*.rs"]), crate_name = name, deps = deps, **kwargs)
    rust_test(
        name = name + "_test",
        srcs = glob(["tests/**/*.rs"]),
        crate_name = name + "_test",
        crate_root = "tests/" + name + "_test.rs",
        deps = ["./" + name],
    )
```

```python
# crates/greeting/struo.star
load("rules/macros.star", "rust_crate")

rust_crate(name = "greeting", edition = "2021", deps = ["native/answer/answer"])
```

A `load()` path is relative to the workspace root, or starts with `./` or
`../` to resolve from the loading file's directory, and names a `.star` file.
A macro declares its targets in the package whose `struo.star` calls it. A
loaded file can define functions and constants, but calling a target kind at
its top level fails.

## Define target kinds

A loaded file that defines target kinds with `target_kind(...)` or
`rule(...)` is a project module. Loading it registers the module, so its kinds
are callable without a `[modules]` table:

```python
# rules/stamp.star
def _stamp_impl(ctx):
    out = declare_output(ctx["label"]["name"] + ".txt")
    write_path(out, ctx["attr"]["text"] + "\n")
    return {"label_id": ctx["label"]["id"], "default_output": out}

stamp = target_kind(
    docs = "Writes `text` to <name>.txt.",
    attrs = [attr("text", "string", required = True)],
    providers = ["default_output"],
    capabilities = [capability("build", ["default"])],
    impl = _stamp_impl,
)
```

```python
# apps/hello/struo.star
load("rules/stamp.star", "stamp")

stamp(name = "version", text = "hello 0.1.0")
```

Only the target kinds of a module can be loaded from it; keep macros in a
separate file. The [Modules reference](/reference/modules/) covers the target
kind contract. When the workspace root has a `struo.toml` instead of a
`struo.star`, list the module in its `[modules]` table as well.

## Configure the workspace

The root `struo.star` sets workspace settings with functions that write the
root [manifest tables](/reference/manifest#root-only-tables). Each takes the
same keys as its table:

| Function | Table |
| --- | --- |
| `workspace(...)` | `[workspace]`, including `configuration` |
| `modules(...)` | `[modules]` |
| `toolchain(name = "...", ...)` | `[toolchains.<name>]` |
| `infrastructure(name = "...", ...)` | `[infrastructures.<name>]` |
| `use_infrastructure(cache = {...}, execution = {...}, artifacts = {...})` | `[infrastructure.cache]`, `[infrastructure.execution]`, `[infrastructure.artifacts]` |
| `reporting(...)`, `local_cache(...)`, `local_execution_state(...)`, `coverage(...)`, `test_selection(...)` | The table of the same name |
| `trigger(...)` | One `[[trigger]]` entry |

```python
workspace(
    exclude = ["vendor"],
    configuration = {"tokens": ["release"]},
)
infrastructure(name = "remote", kind = "reapi", url = "grpcs://remote.example.com")
use_infrastructure(cache = {"provider": "remote"})
```

Only the root `struo.star` can call these functions, and each one except
`toolchain`, `infrastructure`, and `trigger` once. An empty root `struo.star`
is valid. Tool versions, such as the Rust compiler a `rust_library` uses, come
from the workspace `mise.toml`. See [Tool Requirements](/reference/modules/#tool-requirements).

## Build, run, and test

The commands do not change:

```sh
struo query targets
struo build apps/hello/version
struo run apps/hello/hello --config token=release
struo test crates/greeting/greeting_test
```

Struo evaluates `struo.star` files and the files they load whenever it loads
the workspace, and an edit to any of them changes the graph.

## Limits

- `struo edit`, the MCP edit tools, `struo edit toolchain`, and
  `struo connect` write `struo.toml`. They refuse a package declared in
  `struo.star`; change the Starlark file instead.
- `glob` has no `exclude`, because `srcs` patterns have no exclusion form.
- A `struo.star` does not read Bazel files. To build an unchanged Bazel
  workspace, see [Bazel Workspaces](/guide/graph/bazel). To compare the two
  approaches feature by feature, see [Bazel Parity](/guide/graph/bazel-parity).
