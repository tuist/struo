# Resolvers

A resolver is a function that reads a file such as a lockfile while the graph loads and returns
a target for each thing it finds. People then keep their dependencies in the file they already
have, and Struo can build, cache and query every one of them separately. The target whose kind
has the resolver is called the owner.

Set the function with `target_kind(resolver = ...)`:

```starlark
def _resolve(ctx):
    lock = json_decode(ctx["files"]["project.lock"])
    return {
        "targets": [
            {
                "name": package["name"] + "-" + package["version"],
                "kind": "ecosystem_package",
                "deps": ["./" + dependency for dependency in package["deps"]],
                "attrs": {
                    "version": package["version"],
                    "content_hash": package["hash"],
                },
            }
            for package in lock["packages"]
        ],
        "roots": lock["roots"],
    }

ecosystem_project = target_kind(
    attrs = [attr("resolver_inputs", "list<string>", default = "[]")],
    deps = [dep("deps", [], "Packages from the lockfile.")],
    resolver = _resolve,
    impl = _ecosystem_project_impl,
)
```

`ecosystem_package` is another kind in the same file, which builds one package. Write it and
`_ecosystem_project_impl` like [any other implementation](/reference/modules/context). The owner's can
return only its `label_id`.

The owner has to accept dependencies, because it depends on the targets it creates. That is what
the `deps` role above is for. In `struo.star`, the owner names the file to read:

```starlark
ecosystem_project(name = "packages", resolver_inputs = ["project.lock"])
```

The function receives a smaller `ctx` than an implementation does:

| Field | Value |
| --- | --- |
| `ctx["label"]` | `package`, `name` and `id` |
| `ctx["attr"]` | The target's attributes. `ctx["attrs"]` is the same |
| `ctx["srcs"]` | Source patterns relative to the package. Paths that start with `.struo/` are relative to the workspace root |
| `ctx["files"]` | Text of the input files, keyed by path relative to the package |
| `ctx["configuration"]` | `os`, `arch` and `tokens` |
| `ctx["execution"]` | See [Selected execution context](/reference/modules/context#selected-execution-context) |
| `ctx["event"]` | The document given to `struo run --event`, or `None` for every other command |
| `ctx["requested_targets"]` | Sorted, deduplicated list of target IDs requested by the current command, or `[]` when loading the full workspace graph (such as `struo query` or `struo lock`). Resolvers may scope feature activation or emitted targets to the requested selection while keeping workspace-wide version pins unchanged |
| `ctx["configuration_preimages"]` | Paths of `struo.star` and the files it loads, mapped to the SHA-256 of the bytes Struo read, or `None` for a file that was absent. A missing key means unknown. The whole value is `None` when nothing was recorded |

`ctx["files"]` holds the files that match the target's `resolver_inputs`, or `srcs`
when that is empty. Declare `resolver_inputs` as a `list<string>` attribute to keep
binary or large sources out. A file may have 16 MiB and all files together 64 MiB.

`declared_targets(package)` returns the targets that `struo.star` declares in a
directory, before any resolver runs. Each one is a dictionary with its `name`, `kind`,
`attrs` and other fields. Pass `ctx["label"]["package"]` to read the targets declared
beside the owner.

A resolver cannot declare actions or outputs. It can run a discovery command with
the [host functions](/reference/modules/host-functions). The result must depend only on its inputs. For
downloads, return targets that fetch and a
[deferred graph](/reference/modules/deferred#add-targets-during-a-build-experimental) that reads them. Never
change source files while loading; use a [source update](#propose-changes-to-source-files).

When the owner's `target_compatible_with` rules out the current system, Struo lists the owner as
incompatible without calling its resolver. Put the same condition on targets that refer to the
ones it would have created.

## What a resolver returns

Return a list of target records, or a dictionary:

| Key | Meaning |
| --- | --- |
| `targets` | Target records |
| `roots` | Names of the emitted targets that the owner depends on. Without it, the owner depends on all of them. They fill the owner's `deps` role |
| `attrs` | Extra attributes for the owner. They cannot replace a value set in the manifest |
| `owner_srcs` | Literal package-relative paths to add to the owner's sources |
| `dependents` | Which emitted target a dependent uses instead of the owner. See [Give each dependent its own target](#give-each-dependent-its-own-target) |
| `fallback_targets` | Records without dependencies or a resolver of their own, used only where no other target has the same name. The first one wins, and extra ones are dropped when the graph is full. They are never roots |
| `deferred` | [`defer_graph`](/reference/modules/deferred#add-targets-during-a-build-experimental) requests |

A target record accepts `name`, `kind`, `deps`, `dependencies`, `srcs`,
`visibility` and `attrs`. References are written as in a manifest, with `./name` for
a target in the same package. `dependencies` maps other roles to lists. Every
attribute that a resolver sets must be declared in the kind's schema. A workspace
holds at most 100,000 targets.

## Give each dependent its own target

When every target depends on one owner, each waits for everything the owner resolved.
`dependents` points a dependent at an emitted target that holds only its share:

```starlark
"dependents": [
    {"attr": "package", "kinds": ["ecosystem_test"], "targets": {"app": "./app-test-deps"}},
    {"attr": "package", "targets": {"app": "./app-deps"}},
],
```

Struo reads the attribute `attr` of each target that depends on the owner and looks its
value up in `targets`. `kinds` limits an entry to those target kinds. The first entry
that matches wins, and a target that matches none keeps its dependency on the owner. The
manifest does not change, and targets the owner emitted are left alone. The selected
target gets the owner's `visibility`. Set `_affected_deps` on it to the owner, so a
change to the owner's inputs still selects the dependent's tests.

A deferred graph callback cannot return `dependents`; the resolver returns it and
promises the targets it names.

## Attributes Struo reads

A resolver can set these on its owner or on the targets it emits. Declare each one
with `configurable = False`.

| Attribute | Type | Effect |
| --- | --- | --- |
| `_default_test_roots` | `list<string>` | On the owner: tests that `struo test` runs without a target, so tests of dependencies stay out. A changed file that only the owner covers selects them |
| `_workspace_test_inputs` | `list<string>` | On the owner: package-relative globs. A matching change selects all of `_default_test_roots` |
| `_default_build` | `bool` | `False` leaves the target out of `struo build` without a target. It still builds by name, with `--all`, or as a dependency |
| `_display_name` | `string` | On the owner: the name shown in run reports |
| `srcs_respect_gitignore` | `bool` | `struo query graph-fingerprint` skips untracked sources that a `.gitignore` in the workspace matches |
| `srcs_ignore_exceptions` | `list<string>` | Workspace-relative globs of ignored files to keep in the fingerprint |

These decide which changed files select a target's tests in
`struo query affected-tests`:

| Attribute | Type | Effect |
| --- | --- | --- |
| `_affected_srcs` | `list<string>` | Package-relative globs that count instead of `srcs`, minus `srcs_exclude` |
| `_affected_mentions` | `list<string>` | Globs of files to search. A path in `srcs` that `_affected_srcs` leaves out selects the tests when one of these files names it or its directory |
| `_affected_mentions_exclude` | `list<string>` | Globs to leave out of that search |
| `_affected_extra_srcs` | `map<string, list<string>>` | `include` and `exclude` globs of additional inputs, also for deleted files |
| `_affected_deps` | `list<string>` | Targets whose changes select this target's tests, without building them. Followed through `deps` and further `_affected_deps` |

Set `_affected_srcs` when `srcs` covers a whole directory but only some files can
change the tests. An owner may set `_affected_srcs = ["**/*"]` to say that a file no
emitted target covers, such as a README, changes no tests. It then selects nothing
for its own files and leaves files outside its `srcs` to other targets. A searched
file can name a path relative to the workspace, to the directory where the glob
starts, or to a directory above that one.

To compute the answer in code, declare `verb("affected-inputs", [])` and return
`affected_inputs`, `affected_input_patterns`, `affected_test_entry` or `{}`. This replaces what the
`metadata` verb says about affected tests, and declares no actions.

## Report the packages a build uses

An infrastructure provider that supports it can list the packages a build uses.
Report them on the targets you emit, with `_dependency_inventory`, a
`map<string, string>`, or `_dependency_inventories`, a
`list<map<string, string>>`, when one target uses several packages. A target can
have both.

```starlark
"attrs": {
    "_dependency_inventory": {
        "resolver_id": content_sha256("acme.v1\n" + ctx["label"]["id"]),
        "resolver_family": "acme.v1",
        "namespace": "acme",
        "name": "left-pad",
        "version": "1.3.0",
        "source_id": content_sha256("acme.source.v1\nhttps://registry.example.com"),
    },
}
```

| Field | Value |
| --- | --- |
| `resolver_id` | Required. SHA-256, as 64 hexadecimal characters, that identifies the resolver instance |
| `resolver_family` | Required. Versioned name of the reporting rules, at most 128 bytes |
| `complete` | `"false"` when you cannot list everything. Leave it out or use `"true"` otherwise. Any other value counts as incomplete |
| `namespace`, `name` | Name of the package. Both are nonempty for a package. Leave `name` out to say only that the resolver ran and found none |
| `version` | Exact version, or `""` |
| `source_id` | SHA-256 of a versioned description of the source, without credentials |
| `revision` | Optional source revision |
| `osv_ecosystem`, `osv_name`, `osv_version` | The package's name in the public [OSV](https://osv.dev/) database. Set all three, and only when you have checked that the package comes from that source |
| `license_declaration`, `license_provenance` | The license exactly as the package states it, and where, such as `Cargo.toml#package.license`. Set both |

All values are strings of at most 1,024 UTF-8 bytes without control characters, and
a record has at most 16 fields. Never put addresses, credentials or local paths in a
record. An invalid or conflicting record makes the report incomplete. Invalid
license fields are left out, and the package stays.

Struo reads the records of targets that the selected target reaches through its
dependencies. They do not change cache keys. A target without a record does not
prove that it has no dependencies.

## Propose changes to source files

A target can propose changes to source files, such as a new lockfile. A build writes
the proposal as an output, and someone applies it:

```sh
struo edit sources --file proposal.json --outputs .struo/out/update --check
struo edit sources --file proposal.json --outputs .struo/out/update
```

`--check` validates without writing. Builds, queries and restored caches never
change source files. Write the proposal with `write_path` and `json_encode`:

```json
{
  "reads": [{"path": "manifest.json", "expected": {"kind": "sha256", "digest": "<raw-byte SHA-256>"}}],
  "directories": [{"path": "", "entries": ["manifest.json", "native.lock"], "exclude": [".struo"]}],
  "guards": [
    {"kind": "file", "root": "/absolute/config", "read": {"path": "settings", "expected": {"kind": "absent"}}},
    {"kind": "directory", "root": "/absolute/config", "directory": {"path": "", "entries": [], "exclude": []}},
    {"kind": "environment", "name": "RESOLUTION_POLICY", "expected": {"kind": "sha256", "digest": "<raw-value SHA-256>"}}
  ],
  "updates": [{
    "destination": "native.lock",
    "expected": {"kind": "sha256", "digest": "<original raw-byte SHA-256>"},
    "change": {"kind": "output", "path": "proposed.lock", "digest": "<proposed raw-byte BLAKE3>"}
  }]
}
```

| Key | Meaning |
| --- | --- |
| `updates` | Required. Files to write, with a `path` relative to `--outputs`, or to remove with `"change": {"kind": "delete"}` |
| `reads` | Workspace files that must still have the same content |
| `directories` | Directories that must still have the same names, sorted and not recursive |
| `guards` | Files and directories outside the workspace, which are only read, and environment variables. Each `root` is a canonical absolute directory |

`expected` is `{"kind": "sha256", "digest": ...}` or `{"kind": "absent"}`. An unset
variable differs from an empty one. A read of an existing file and a directory guard
may add `mode`, the permission bits from `host_file_mode` or `host_path_mode`, from 0
to 4095. Two different guards for the same path are rejected.

Take every expectation from the data your resolver used. Hash the original text with
`content_digest(ctx["files"][path], "sha256")` before you change it, use
`ctx["configuration_preimages"]` for manifests, and `host_env_snapshot` for
variables. A digest read later cannot show what the resolver saw.

Struo checks every expectation and output before it writes. Stop other programs that
write these files first, because a reader can see some files changed and others not.
After an interruption, run `struo edit recover-sources`, which does not overwrite
files that someone else changed. Symbolic links, hard-linked destinations, missing
parent directories and a destination on another file system fail. The JSON may have
512 KiB, and this needs Linux or macOS.

## Pin dependencies with `struo lock`

Set `lock = "crates"` on `target_kind`, with your ecosystem's directory name, when
the resolver can pin its project's dependencies. `struo lock` then calls the
resolver with a request, and the resolver returns or promises one
[`lock_proposal`](/reference/prelude/lock_proposal) target as a root. Struo writes
that target's `files` to `struo.lock/<ecosystem>/<package>/` and removes files it
no longer lists.

With `lock_per_target = True`, a target may only write `<its name>.toml`, and
`struo lock --update` also accepts the target's name.

| Function | Returns |
| --- | --- |
| `struo_lock_request(ctx)` | `None` while building. During `struo lock`, `update` and `refresh`. `update` lists the packages to move as `name` or `name@version`, or `"*"` for all. `refresh` is an identity that makes registry observations new |
| `struo_lock_read(ctx, ecosystem, name = None)` | The tables of every pinned package by package name, or only those of `name`. `None` without pins |
| `struo_lock_files(entries)` | File contents by file name, from a list of `(package, table, fields)` |
| `struo_lock_stale(ctx, ecosystem, message)` | Doesn't return. Stops with `lock.stale` |

In `struo_lock_files`, name a table by its version, or `member` for a package of
the workspace itself. The fields are `source` and `sha256`, which are strings, and
`uses`, a list of strings. A resolver can record several acceptable SHA-256
digests in `hashes` and the condition that selects a version in `marker`. For
example, [`python_dependencies`](/reference/prelude/python_dependencies) uses
these fields for distribution hashes and Python environment markers.
A version whose files differ by platform has `platforms`
instead: a dictionary by platform name with `asset`, `url`, `sha256`,
`strip_components` and `executables`. While building, a resolver must use only these pins, and
call `struo_lock_stale` when they don't satisfy the manifests.
