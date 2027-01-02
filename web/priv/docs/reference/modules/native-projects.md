# Native projects

Many projects already have a file that describes them, such as `Cargo.toml` or `pyproject.toml`.
`native_project(...)` tells Struo to recognize a project by such a file, so that people can build
it without writing a `struo.star`.

Struo looks in the workspace root, and in the directories that
[`workspace(projects = [...])`](/reference/manifest#native-projects) names. Each match creates
one target, called the seed, whose [resolver](/reference/modules/resolvers) adds the rest:

```starlark
native = native_project(
    name = "native",
    target_kind = "native_workspace",
    target_name = "native",
    docs = "Recognizes a native integration.",
    markers = ["project.native"],
    inputs = ["project.lock", "config/**/*"],
    exclude = ["build"],
    input_exclude = ["build", ".git"],
    manifests = ["project.native", "project.lock", "**/module.native"],
    on_match = "stop",
    requires_tools = ["native-tool"],
)
```

What to match:

| Option | Default | Meaning |
| --- | --- | --- |
| `target_kind` | | Kind of the seed. An unknown kind fails schema loading |
| `markers` | | Files that must all exist in one directory. A segment may hold one `*`, which matches at least one character |
| `marker_exclude` | `[]` | File name patterns that the first marker never matches |
| `primary_json_pointer` | `""` | An RFC 6901 pointer that must lead to a value that is not null in the first marker, a JSON file of at most 1 MiB |
| `target_name` | `None` | Name of the seed |
| `on_match` | `"descend"` | `"stop"` keeps the outermost match, `"descend"` finds nested file markers, and `"all"` finds every matching directory, including markers with a directory such as `*.xcodeproj/project.pbxproj` |
| `max_depth` | `16` | How deep to search |
| `exclude` | `[]` | Directory names to skip while searching |
| `requires_tools` | `[]` | Tools the seed's resolver runs |
| `name`, `docs` | `None`, `""` | Name and description of the integration |

With `on_match = "descend"` and a first marker that is one file name with a `*`, the
`*` in `target_name` becomes the matched text, and each file gets its own seed.
`markers = ["project.*"]` and `target_name = "*_app"` create `web_app` for
`project.web`.

What the resolver reads:

| Option | Default | Meaning |
| --- | --- | --- |
| `inputs` | `[]` | More globs for the seed's resolver inputs. Markers are always included |
| `input_exclude` | `[]` | Directory names that never hold an input, such as build output and `.git`. Skipping them makes large workspaces load faster. Do not list a directory of vendored packages whose manifests you read |

Which project owns which files:

| Option | Default | Meaning |
| --- | --- | --- |
| `claimed_by` | `[]` | Kinds that already describe the project. A target of such a kind whose sources or resolver inputs cover the first marker prevents the seed. Its `exclude_srcs` patterns do not count as covered |
| `package_claimed_by` | `[]` | Kinds that prevent the seed in their own package, whatever they cover |
| `owns_descendants` | `False` | Other native projects beside or below a match get no seed |
| `owned_descendant_dirs` | `[]` | The same, for these package-relative directories only |
| `workspace_markers` | `[]` | Paths such as `.git` that mark the enclosing workspace; see below |
| `members` | `[]` | Globs of directories below a match that hold more projects of this kind, such as `["apps/*"]`. Struo looks in them without `workspace(projects = [...])` |
| `enclosing_on_demand` | `False` | A command in a nested project can use targets of the enclosing projects of the same family. They load only when a dependency needs them and add no default tests |

A target in a manifest whose kind has a resolver also prevents seeds for markers it
covers, without being listed. Seeds that claim each other in a circle are rejected.

`workspace_markers` lets `struo build`, `struo test`, `struo run` and `struo lint`
work inside a project without a `struo.star`. Struo uses the nearest directory above
that contains one of the paths as the workspace, and only this kind of project below
the current directory gets seeds. A `struo.star` takes priority.

What `struo query graph-repro` exports when someone reports a problem:

| Option | Default | Meaning |
| --- | --- | --- |
| `manifests` | `markers` | Globs of files to copy. Every other file is exported empty. List all files the resolver needs, and none with source code or secrets |
| `export_roots` | `[]` | Directories to export even inside an `input_exclude` directory. Links are not followed |
| `export_workspace` | `False` | Start from the workspace instead of the package |
| `export_manifest_filter` | `None` | Public function that shortens manifests which may hold secrets or source code |
| `export_filtered_manifests` | `[]` | Globs of the manifests to filter. `[]` filters all of them |

The filter is called with a path, its text, the list of exported markers and `None`,
and returns the text to export. If it returns `None`, it is called again after the
other files, with a dictionary of the exported text as the last argument. Returning
`None` again leaves the file empty. Links are handled in that second pass, with
`None` as the text of a link that leaves the workspace. On Unix, a last call passes a
list of link paths instead of one path. Return those that should become harmless
relative links.

Discovery reads file names and runs no tools. It fails when the matches need more
than 16 MiB; exclude directories in the workspace settings, or use
`on_match = "stop"`. Targets in a manifest replace seeds only in their own package.
A tool that `struo lock` pins, such as a `github_release`, can't replace a seed by
having its name; loading fails with `tool_hides_project`.
Struo never writes seeds to `struo.star`. See the result with:

```sh
struo query workspace
struo query targets
```

## Choosing an entry point

A directory can hold several entry points, such as a workspace file beside its
projects. `native_entry_point(ctx, kind, attribute, preferences)` picks one:

```starlark
def _native_workspace_resolver(ctx):
    entry = ctx["attr"].get("entry") or native_entry_point(
        ctx,
        "native_workspace",
        "entry",
        [
            "*.suite/suite.manifest",
            ["*.proj/build.manifest", "*.proj/build.v2.manifest"],
        ],
    )
    if not entry:
        fail(ctx["label"]["id"] + ": no native entry point found")
    ...
```

`preferences` lists patterns in order. An item can be a list of equal patterns. They
match only at the top of the package. The function returns the workspace-relative
path of the top-level file or directory that the first matching item found, or `None`.

If an item finds several, the seed reports `native_entry_point_ambiguous` for
`attribute`, with the exact target to declare for each choice. Other seeds still
load.
