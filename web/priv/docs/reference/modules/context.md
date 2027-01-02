# Implementation context

An implementation is the function that turns one target into the commands to run. Struo calls it
with `ctx`, a dictionary that holds everything it may know about the target: its attributes, its
dependencies and the system to build for.

| Field | Value |
| --- | --- |
| `ctx["label"]` | `package`, `name` and `id`, the target's stable identifier |
| `ctx["attr"]` | Attributes from the manifest, with `select` and `concat` unresolved |
| `ctx["srcs"]` | Source patterns, followed by the `files` of [`srcs` dependencies](/reference/modules/schema#generated-sources) |
| `ctx["deps"]` | Provider fields of each target in `deps` |
| `ctx["deps_by_role"]` | The same, grouped by role. Its `deps` entry is `ctx["deps"]` |
| `ctx["build_dir"]` | Workspace-relative directory for the target's outputs |
| `ctx["scratch_dir"]` | Workspace-relative directory for helper files that are not outputs |
| `ctx["verb"]` | The command being analyzed, such as `build` |
| `ctx["configuration"]` | `os`, `arch` and `tokens` of the target platform, with tokens in the order `select` tries them |
| `ctx["execution"]` | Where commands will run, or `None`; see [below](#selected-execution-context) |
| `ctx["run"]["visible"]` | True when `struo run --visible` was used |
| `ctx["run"]["args"]` | Arguments after `--` in `struo run`, and `[]` for other commands |
| `ctx["test"]["filters"]` | Identifiers of the tests to run, or `[]` for all |
| `ctx["test"]["batch_id"]` | Identifier of the batch when Struo splits a test target, or `None` |

The implementation returns a dictionary of [provider fields](/reference/modules/providers). Read
fields from `ctx["deps"]` and `ctx["deps_by_role"]`, and do not branch on a
dependency's name or kind.

Each dependency gives you your own copy of its lists and dictionaries, so changing
one does not affect another target. Within one call, `ctx["deps"]` and
`ctx["deps_by_role"]["deps"]` are the same objects.

## Selected execution context

`ctx["execution"]` and the global `execution_context()` return the same dictionary
when an infrastructure provider runs the commands, and `None` otherwise.
`execution_context()` also returns `None` while a schema loads. Resolvers, deferred
callbacks and planners can read both.

| Key | Present |
| --- | --- |
| `provider` | Always |
| `executor`, `environment`, `account`, `project` | When configured |
| `properties` | When not empty. Data from the `properties` of `use_infrastructure(execution = ...)` that your kind reads and checks |

If you select a provider for one command, it receives the properties only when it
is the configured execution provider. The values are part of each action's cache
key.

For [Apple builds on Linux](/guide/graph/apple/linux#send-a-workspace-sdk-through-the-cache),
`properties.apple.workspace_sdk` declares a workspace-relative Swift SDK bundle
as an input to compilation, linking, archiving and signing. It replaces the
worker's `developer_dir`, `tools` and `sdks` settings. The entire directory goes
to the remote cache. Only use a bundle you may share with the provider.

`host_os()`, `host_arch()` and the other `host_*` functions still describe the
computer that runs Struo. `execution_platform()` returns the machine that runs the
commands, such as `{"os": "linux", "arch": "x86_64"}` in the same spelling. It is
`None` when nothing says what that machine is, and the project can then set
`OSFamily` and `Arch` in the `platform` property. When commands run elsewhere, take
tool paths from the properties.

## Report a failure

To report an error with a repair, call `fail` with `struo.diagnostic.v1 ` followed
by one JSON object:

```starlark
fail("struo.diagnostic.v1 " + json_encode({
    "code": "stamp_text_empty",
    "message": ctx["label"]["id"] + ": `text` is empty",
    "attribute": "text",
    "repairs": ["Set `text` to the line to write."],
}))
```

`code` and `message` are required. Struo adds the target. Any other text is
reported as a general analysis failure.

An error with this form from a resolver stays with its target, so unrelated
targets still load. Building that target, or one that depends on it, reports the
error. Any other resolver failure stops graph loading.
