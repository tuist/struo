# Deferred planning

Usually an implementation declares every command, and a resolver every target, before anything
runs. Sometimes they can't, because the answer is in a file that a command has yet to write. Struo
has two ways to wait for it:

- `expand_actions` declares more commands for one target, such as after a compiler has listed the
  files it will read.
- `defer_graph` adds targets, such as after the metadata of a package has been downloaded.

## Declare actions during a build

`expand_actions(implementation, inputs, outputs, args, *, presentation = None, read_artifacts = None)`
declares actions that depend on the result of an earlier one, such as a compiler's
dependency scan:

```starlark
def finish_plan(ctx):
    scan = json_decode(host_file_read(workspace_root() + "/" + ctx["inputs"][0]))
    run_action(
        argv = [ctx["args"]["compiler"]] + scan["arguments"],
        inputs = scan["inputs"],
        outputs = ctx["outputs"],
    )

def _compile_impl(ctx):
    scan = declare_output("scan.json")
    out = declare_output("app")
    run_action(argv = ["scanner", "-o", scan], inputs = glob(ctx["srcs"]), outputs = [scan])
    expand_actions("finish_plan", [scan], [out], {"compiler": "compiler"})
    return {"label_id": ctx["label"]["id"], "default_output": out}
```

`implementation` is the name of a public function in the same module. Struo calls
it after the earlier actions finish. List every file it reads in `inputs`,
including files from dependencies, because Struo restores only those from the
cache.

The function receives `ctx["args"]`, `ctx["inputs"]`, `ctx["outputs"]`,
`ctx["build_dir"]`, `ctx["execution"]`, and `ctx["label"]` with `id` and `package`.
It declares ordinary actions that write every promised output. It returns `None`,
or one diagnostic with `code`, `message`, `target`, `attribute` and `repairs`. It
cannot call `expand_actions` again.

`struo query` shows the scan and the planning step, not the actions they lead to.
The planner runs on every build, and its actions use the cache as usual.

### Read a file from the command that wrote it

Use `read_artifacts` when the planner must read exactly what a command wrote, not a
file that something else may have changed. It maps paths to byte limits:

```starlark
expand_actions("finish_plan", [scan], [out], {}, read_artifacts = {scan: 1024 * 1024})
```

The planner then reads `ctx["artifacts"][scan]["text"]` and
`ctx["artifacts"][scan]["digest"]`.

- Each path must be in `inputs` and must be an output of an earlier command in the
  target. One call reads up to 64 files and 8 MiB of UTF-8 text.
- The command must have `cacheable = False` and `sandbox = "off"`, with network
  access, and without `intermediate`, `inherit_parent_env`, `stdout`, `stderr` or
  argument files. All its outputs must be regular files.
- Struo runs it in a new directory with copies of its inputs. This does not protect
  the rest of the computer.

If the command must run in the workspace itself, set
`private_artifact_outputs = True` and pass `private_path(output)` as one whole
argument. The same rules apply, `success_exit_codes` must be `[0]`, and `stdout`
and `stderr` may be separate declared outputs. If the command fails, changes it made
to the workspace remain.

## Add targets during a build (experimental)

Use a deferred graph when the targets depend on something a build must fetch first,
such as package metadata. A resolver promises targets, and a callback defines them
after the fetch:

```starlark
def _resolver(ctx):
    return {
        "targets": [{
            "name": "package-metadata",
            "kind": "package_metadata",
            "attrs": {"url": ctx["attr"]["registry"]},
        }],
        "roots": ["package"],
        "deferred": [defer_graph(
            key = "discover-package",
            after = ["./package-metadata"],
            implementation = "expand_package",
            promises = {"package": "package_library"},
            args = {"selected_version": "1.2.3"},
            read = {"./package-metadata": ["manifest.json"]},
        )],
    }

def expand_package(ctx):
    producer = ctx["after"][0]
    files = ctx["inputs"][producer][0]["files"]
    manifest = json_decode(files["manifest.json"])
    return {
        "targets": [{
            "name": "package",
            "kind": "package_library",
            "attrs": {"version": ctx["args"]["selected_version"], "hash": manifest["hash"]},
        }],
        "deferred": [],
    }
```

`defer_graph` takes named options and returns a value for `deferred`:

| Option | Default | Meaning |
| --- | --- | --- |
| `key` | | Name of the request. The callback runs once per key |
| `after` | | References to the targets to build first |
| `after_any` | `False` | Call back when one of `after` is done. `after` must not be empty |
| `fallback` | `None` | Name of a callback to run with the original `args`, empty `after` and no inputs if a producer fails or the callback cannot evaluate the batch. Requires nonempty `after` and `after_any = False`. A failed producer still fails the build if another target needs it or the fallback requests it. |
| `implementation` | | Name of a public function |
| `promises` | | Local target names mapped to their kinds |
| `args` | `None` | JSON data for the callback, copied when `defer_graph` is called |
| `read` | `None` | For each target in `after`, globs of the output files to read |
| `read_if_contains` | `None` | Map output-relative globs to lists of case-sensitive substrings. For each matching glob, a file selected by `read` must contain at least one listed substring or its text becomes `""`. |
| `follow_directory_links` | `False` | List files under directory links by their linked paths. Struo rejects cycles and links outside the producer output. Linked paths count toward the same inventory limits. |
| `build_deps` | `None` | Promised names mapped to references that the target will need. They build early and do not delay the callback |
| `selectors` | `None` | Target-name prefixes mapped to promises; see below |

Only requests that the command needs run, and targets that do not depend on one build
meanwhile.

### The deferred callback

| Field | Value |
| --- | --- |
| `ctx["args"]` | The `args` of the request |
| `ctx["after"]` | All references in `after`, in full form without `./`. Use these as keys below |
| `ctx["label"]`, `ctx["configuration"]`, `ctx["execution"]` | As in a resolver, for the owner |
| `ctx["inputs"]` | For each finished target, a sorted list of outputs with `output`, `kind` (`"file"` or `"tree"`), `entries` and `files` |
| `ctx["outputs"]`, `ctx["digests"]` | Output paths and digests of the finished targets |

`entries` lists all file paths in the output, and `files` holds the text of those
that `read` matches. Names are relative to the output, and a single file uses its
own name. Empty directories are not listed. Links that leave the output fail.

For example, `read_if_contains = {"*.txt": ["include", "require"]}` keeps the
full text of matching files that contain either word and leaves other file types
alone. Struo scans one file at a time. The 16 MiB per-file limit still applies.
Only retained text counts toward the 64 MiB limit shared with `args`.

The callback returns `{"targets": [...], "deferred": [...]}`. It cannot declare
actions, run commands, or change the owner's roots or attributes. When it needs more
data, it returns a target that fetches it and a request with a new key that promises
the same names. Two different requests with the same key fail.

With `after_any = True`, `ctx["inputs"]`, `ctx["outputs"]` and `ctx["digests"]` cover
the finished targets only. Pass unfinished promises on in a new request whose
`after` holds the rest. The order in which targets finish must not change the
result, so publish a definition only when nothing can change it. Struo does not
choose versions for you.

Rules for `build_deps`: name targets or promises that exist, and only ones you are
sure to need. Each later request must repeat them, and the final definition must have
them as dependencies.

`selectors` lets someone build a target whose name is not known yet. With
`{"generated_": "./ready"}`, asking for `generated_parser` first completes the
promise `ready`, which must have published the target by then. Prefixes and promises
are single name segments of at most 1,024 bytes. A request holds 64 of them, 16 KiB in
total, and a workspace 1,024. Two owners cannot claim overlapping prefixes. Queries
never start this.

| Per callback | At most |
| --- | --- |
| Text of one file | 16 MiB |
| Text of all files, and `args` | 64 MiB |
| File paths | 100,000 entries and 16 MiB |

`args` counts its text and keys plus 512 bytes for each JSON value. A build runs at
most 1,024 callbacks that saw all of `after` and 1,024 that saw a part. After that,
`after_any` requests wait for all their targets.

### Queries and deferred graphs

A build saves the finished graph. `struo query` and affected-test selection use it
while everything it was built from is unchanged, and never run actions. Before the
first build, or after a change, they report `deferred_graph_incomplete`.

They also report it when Struo cannot check what the graph was built from. That
happens when a target that feeds a callback uses `cacheable = False` or
`inherit_parent_env = True`, caches stdout at the original workspace path,
or when a resolver runs `host_command`. A
[read-only command](/reference/modules/actions#read-only-commands) whose reads Struo records avoids this.

Checkouts that use the same cache directory share finished graphs. A target that
feeds a callback must therefore write the same output for the same inputs.

Use [`fetch_response`](/reference/modules/file-actions#look-up-changing-data) for metadata, so that people decide
when to look again.
