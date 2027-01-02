# Starlark evaluation

Other tools also keep their configuration in Starlark, such as Bazel in its `.bzl` files.
`evaluate_starlark` runs such text and returns the values you ask for, so a
[resolver](/reference/modules/resolvers) can read a project without the tool it was written for.
The text cannot reach files, processes, the network or actions.

```starlark
values = evaluate_starlark(
    source = ctx["files"]["settings.bzl"],
    bindings = {"HOST": host_os()},
    exports = ["VERSION"],
    modules = {},
)
version = values["VERSION"]
```

`starlark_loads(source, *, keyword_only_arguments = False, top_level_statements = False)`
returns the names in the text's `load` statements, in order and with duplicates,
without running it. It accepts 1 MiB and 16,384 loads.

`evaluate_starlark(source, *, ...)` takes:

| Option | Default | Meaning |
| --- | --- | --- |
| `bindings` | | Names for the root source, with JSON values |
| `exports` | | Names to return, at most 256 |
| `modules` | | Text of every file that can be loaded, keyed by its load name |
| `load_aliases` | `{}` | For each source, load names mapped to keys of `modules`. The root is `<source>`. At most 65 sources and 16,384 aliases. Unknown names fail |
| `preamble` | `""` | Source that runs before the root |
| `module_preamble` | `""` | Source that runs before each module |
| `api` | `""` | Source that runs once, first, with the root's bindings. Its public names become globals everywhere. It cannot load modules |
| `recording` | `False` | Collect values that the source passes to `record_intent(value)` |
| `capture_errors` | `False` | Return a runtime error instead of failing |
| `keyword_only_arguments` | `False` | Accept `def f(*, name)` |
| `top_level_statements` | `False` | Accept `if` and `for` at the top level |
| `limits` | `{}` | Raise the limits below |

It returns the exports by name. With `recording = True` it returns
`{"exports": {...}, "records": [...]}`. `capture_errors = True` adds `error`, which
is `None` or text, and keeps what was collected before the error. If a loaded module
fails, `exports` is empty. Syntax, load, limit and conversion errors always fail.

| Limit | Default | At most |
| --- | --- | --- |
| `source_bytes` | 1 MiB | 64 MiB |
| `modules` | 64 | 16,384 |
| `heap_bytes` | 16 MiB | 4 GiB |
| `ticks` | 1,000,000 | 100 billion |
| `json_bytes` | 1 MiB | 512 MiB |

Loads nest 32 deep, and JSON values 64 deep with 65,536 nodes. Each call reserves 64
MiB of the memory budget, more with higher limits, and fails instead of waiting when
the memory is not free. The limits protect Struo from mistakes. They are not a
security boundary for hostile code.

The source can also use `json.encode`, `json.decode` and `set(...)` in modules, and
these functions:

| Function | Effect |
| --- | --- |
| `record_intent(value)` | Add a JSON value to `records` |
| `recorded_intents(*, match_fields = None)` | Records so far, filtered by equal top-level fields |
| `opaque_record(fields)` | A read-only record with at most 256 fields. Equal only to itself |
| `opaque_lookup(values)` | A read-only map with indexing, `in` and `get(key, default = None)`, but no iteration or length. At most 256 entries with keys up to 1,024 bytes |
| `invocation_proxy(fields, handler, *, on_export = None)` | An object with fixed fields, where calling any other member runs `handler(name, args, kwargs)`. At most 256 fields and 256 arguments, with names up to 1,024 bytes |
| `api_callable(handler, *, data = None, on_export = None)` | A function value. Calls run `handler(args, kwargs)`. Equal only to itself |
| `api_record(*, fields = {...}, items = None, data = None, identity = None, text = None, operators = False, truthy = True, structural_equality = False)` | A read-only record; see below |
| `api_data(value)` | The hidden `data` of an `api_callable` or `api_record`, or `None` |
| `api_callable_parameters(value)` | `{"names": [...], "has_kwargs": bool}`, or `None` when the value cannot be inspected |
| `evaluation_stack()` | `{"module": ..., "frames": ...}`: the current source and the calling sources, outermost first. The shared source is `<api>` |
| `loaded_symbol(module, name)` | A top-level name of a module that already ran, including private names, or `None`. A module that has not run fails |

`on_export(binding_name)` runs when the value is assigned to a top-level name, once
for each assignment. Imports do not count, but assigning an imported value to a new
name does. Handlers must be functions defined in the source.

For `api_record`, `fields` are attributes, `items` answer indexing and `in`,
`identity` decides equality, hashing and order, `text` is the result of `str`, and
`truthy` is its boolean value. `structural_equality` compares records without an
identity by data and fields. With `operators`, `+` and `|` return a record whose data
is `{"operator", "operands"}`. Without `identity` or `structural_equality`, a record
equals only itself and cannot be hashed.

These objects cannot be exported or recorded. Take the plain values out first.
