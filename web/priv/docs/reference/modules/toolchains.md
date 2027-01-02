# Toolchains

A toolchain family describes a tool installation, such as an SDK, that sits in
different places on different computers. The project commits a record of facts about
it. Analysis reads the record, never the installation, and the action finds the
matching installation where it runs. The root manifest declares each
[toolchain instance](/reference/manifest#toolchain-instances).

```starlark
facts = toolchain_facts("acme-sdk", schema = "acme.sdk.v1")
version = facts["variants"]["linux-x86_64"]["record"]["version"]
headers = toolchain_path("acme", "sdk", "include")
run_action(
    argv = [compiler, toolchain_arg("--include={}", headers), "-o", out, "main.c"],
    inputs = ["main.c"],
    outputs = [out],
    requires_toolchain = [toolchain_requirement("acme", "linux-x86_64", [])],
    display_name = "Compile with Acme " + version,
)
```

`toolchain_facts(family, *, schema, reads = [], instance = None)` returns the
record of the instance the target uses, or `None` when the workspace declares none.
`schema` is the record format the family writes, and `reads` lists older formats
that load with a warning. `instance` names one instance, usually from an attribute
called `toolchain`. The family's own fields are in `variants`, by platform, under
`record`. Files that belong to the record are in `sidecars`, by name.

| Error | Cause |
| --- | --- |
| `toolchain_facts_stale` | The record does not match the instance, its digest or a sidecar. The message names the refresh command |
| `toolchain_facts_unsupported` | The record has a newer format |

Paths and requirements:

| Function | Returns |
| --- | --- |
| `toolchain_path(instance, root, path)` | A path inside one root directory of an instance. The facts must cover it. It has `parent()` and `join(relative)`, and can be compared, sorted and used as a key. String operations fail |
| `toolchain_arg(template, *paths)` | One argument with each `{}` replaced by a path |
| `toolchain_text(value)` | Text for a path or argument, for code that joins strings |
| `is_toolchain_path(value)` | Whether the value is such a path |
| `toolchain_path_parts(value)` | `(instance, root, path)` |
| `toolchain_requirement(instance, platform, components, *, identity = "evidence")` | An entry for `requires_toolchain`. `components` lists the parts the action uses, or `[]` |

Use the paths in `argv`, `env` and argument files. Text from `toolchain_text` is
checked the same way: a path in it ends at whitespace or one of `:;,="'(){}` and
`#`. Host functions and `write_path` reject it.

An action must require each instance it names and each component whose roots it uses,
and all its requirements name the same platform. The digests of the installation's
files, its `action_env` and the instances it depends on enter the cache key.
`identity = "values"` adds the checked selector values. Refreshing the record of an
unchanged installation keeps the results. `env` cannot set a variable that the
record's `action_env` controls.

| `run_action` option | Meaning |
| --- | --- |
| `requires_toolchain` | List of requirements |
| `relocatable` | `True` promises that no output contains the installation's location, so other computers can reuse them |
| `normalize_roots` | Outputs in which Struo replaces those locations with placeholders |

Struo checks the installation before and after the command, sets its `action_env`,
and gives the command a new `TMPDIR` unless `env` sets one. These errors are never
cached:

| Error | Cause |
| --- | --- |
| `toolchain_unavailable` | No installation here matches the record. The message lists those found |
| `toolchain_changed` | The installation changed while the command ran. The outputs are deleted |
| `toolchain_path_leak` | A relocatable action wrote the location into an output that `normalize_roots` does not list. The outputs are deleted |
| `toolchain_guard_unavailable` | Struo cannot supervise commands on the selected executor, the action names an instance it does not require, or the helper program is missing |

The helper program is installed beside `struo`. Set `STRUO_TOOLCHAIN_GUARD` if it is
somewhere else, or if you [build from an SDK](/reference/sdk#pinned-toolchains).

## Declare a toolchain family

`toolchain_family(name, schema, roots, evidence, producer, components = {}, default_components = [], read = {}, action_env = {}, accepts = None, actions = None, docs = "")`
tells `struo edit refresh-toolchain-facts` how to write a record. Export it from a
module:

```starlark
acme_sdk = toolchain_family(
    name = "acme-sdk",
    schema = "acme.sdk.v1",
    roots = {"sdk": {"env": "ACME_SDK", "candidates": ["/opt/acme-*"]}},
    evidence = {"sdk": [{"kind": "tree", "path": "include"}, {"kind": "file", "path": "VERSION"}]},
    read = {"sdk": ["VERSION"]},
    producer = lambda selector, installation: {
        "record": {"version": installation["files"]["sdk"]["VERSION"].strip()},
    },
)
```

| Option | Meaning |
| --- | --- |
| `roots` | Each root's name mapped to `{"env": ..., "candidates": [...]}` with absolute globs, or to `{"within": root, "path": relative}` for a place inside another root. Names are unique in the family |
| `evidence` | Each root mapped to `{"kind": "file" \| "tree" \| "glob", "path": relative}` entries: the files that identify an installation |
| `read` | Each root mapped to files, inside its evidence, whose text the functions receive. A file that is missing, not UTF-8 or over 1 MiB is left out |
| `components` | Optional parts, each with its own `roots`, `evidence` and `read` |
| `default_components` | Components of an instance that lists none |
| `action_env` | Variables mapped to a list of `{"root": ..., "path": ...}` entries, or to `None` to remove the variable |
| `accepts(selector, candidates)` | Chooses an installation. `candidates` maps each root to a list of `{"files": {path: text}}`. Returns root names mapped to list positions, or text that says why none fits. Without it, the first candidate wins |
| `actions(selector, installation)` | Returns names mapped to `producer_action(...)` values, for facts that need a command's output. Names use lowercase letters, digits and `_` |
| `producer(selector, installation)` | Returns the record |

`installation` has `files`, `components` and `paths`, which maps each root to a
placeholder. `producer` also gets `outputs`, the text of each action. It returns
`{"record": {...}, "components": {name: {...}}, "sidecars": {name: value}}` with
every path relative to a root. Struo adds the roots, digests and `action_env`.

`producer_action(argv, env = {}, normalize = False)` runs without inputs or network
access, with an empty `HOME` and `TMPDIR`. Write each root with its placeholder.
Output is UTF-8 text up to 16 MiB. `normalize = True` replaces locations in the
output with placeholders; otherwise a location in the output fails with
`toolchain_path_leak`. A failing command stops the refresh with
`toolchain_producer_failed`.

These functions see only their arguments. The same installation must always give the
same record.

## Write and refresh the facts

`struo edit refresh-toolchain-facts` writes the facts file of each instance and commits it. It
finds the installations on this computer, lets the family pick the one that `select` names, and
reads the files that identify it. `struo query toolchain-facts` tells you which files are valid,
missing, stale or unsupported.

To refresh from a computer without the toolchain, let a worker do it:

```sh
struo edit refresh-toolchain-facts --executor workers
```

`workers` is the name of an `infrastructure` whose commands Struo supervises, which that
provider's page says. A refresh covers only the platform it runs on, so an instance refreshed this
way lists that one platform.

### Check the facts on two computers

A record is only useful when every matching installation gives the same one. These commands
measure two installations at once, without any cache, and compare the results:

```sh
struo query check-toolchain-facts --executor workers
struo edit refresh-toolchain-facts --verify --executor workers
```

The first only checks. The second also commits the result. With one `--executor`, the other
installation is the one on this computer. Give the option twice to compare two providers.

| Error | Cause |
| --- | --- |
| `toolchain_facts_disagree` | The two records differ. The installations differ in something the `evidence` leaves out, or `producer` doesn't always return the same record |
| `toolchain_facts_stale` | The two agree with each other but not with the committed file |
| `toolchain_facts_unverifiable` | There are no two sources with different images to compare |

## Run toolchain actions on workers

Only this computer, and providers whose commands Struo supervises, can run an action that requires
a toolchain. Others reject it with `toolchain_guard_unavailable`.

Most of these actions depend on where the toolchain is installed, so their cache keys include the
place. List the places your workers use in `toolchain_roots`:

```starlark
use_infrastructure(
    execution = {
        "provider": "workers",
        "properties": {
            "toolchain_roots": [
                {"compiler-12": {"home": "/opt/compiler-12.4"}},
                {"compiler-12": {"home": "/usr/local/compiler-12.4"}},
            ],
        },
    },
)
```

Each entry maps instances to the paths of their roots. Struo uses the first entry that names every
root an action needs. When a worker has the toolchain somewhere else, or a different one, Struo
tries the next entry and skips the first for the rest of the run. When none is left, the action
fails with `toolchain_unavailable` and lists what each worker had. A root inside another one, such
as a directory in an application bundle, needs no path of its own.
