# Built-in helpers

Built-in kinds export functions that select versions and write lockfiles. They read
only their arguments and never change source files. To use
one, write its name in your module. They are experimental, so a later version may change them.

| Function | Returns |
| --- | --- |
| `gradle_lockfile_encode(previous, updates)` | Lock text. `previous` is the existing text or `None`. `updates` maps a configuration to its coordinates, to `[]` when it is empty, or to `None` to remove it. Returns `None` when no configuration is left. Conflicting versions fail |
| `gradle_verification_metadata_encode(previous, additions)` | Verification metadata with added SHA-256 values, by coordinate and file name. A different existing value fails |
| `zig_update_manifest(source, edits)` | New `build.zig.zon` text. `edits` maps an alias to `url`, `hash`, `path` and `lazy`, or to `None` to remove it. A new `url` needs a `hash`. `path` replaces `url` and `hash`. Comments and unknown fields stay |
| `mix_resolve`, `mix_version_matches`, `mix_encode_lock` | See [`mix_dependencies`](/reference/prelude/mix_dependencies#resolution-functions) |

```starlark
proposed = gradle_lockfile_encode(None, {"compileClasspath": ["org.example:library:1.2.0"]})
```

## JavaScript resolution callbacks

Each function does one round of version selection for a package manager:

| Function | Lockfile |
| --- | --- |
| `javascript_resolve_pnpm(manifests, metadata, lock = None)` | pnpm, version 9 |
| `javascript_resolve_npm(manifests, metadata, lock = None, active_members = None, node_version = "")` | npm, version 3 |
| `javascript_resolve_yarn_classic(manifests, metadata, lock = "", active_members = None)` | Yarn Classic. `lock` is text |
| `javascript_resolve_bun(manifests, metadata, lock = None, active_members = None, registries = None)` | Bun text lockfile |
| `javascript_resolve_berry(manifests, metadata, lock = None, active_members = None, registries = None)` | Yarn Berry |

| Argument | Value |
| --- | --- |
| `manifests` | Decoded `package.json` objects by member directory, with `""` for the root |
| `metadata` | Decoded registry responses by package name, with `versions` and `dist-tags` |
| `lock` | The previous lockfile, decoded |
| `active_members` | Members to resolve. Other members are skipped unless one of these links to them |
| `registries` | Registry addresses by scope, with `""` for the default |
| `node_version` | Required when the metadata has Node.js version requirements |

The result has a `status`:

| `status` | Other fields |
| --- | --- |
| `metadata` | `packages`: names whose registry response you must add before the next call |
| `conflict` | `code` and `message`: a version conflict or a feature that is not supported |
| `resolved` | The selection. pnpm returns `lock` and `lockfile`, npm and Bun add `members`, and Yarn Berry returns `entries`, `archives` and `members`. Yarn Classic returns its entries, metadata, members and lock text |

```starlark
round = javascript_resolve_pnpm(manifests, metadata)
if round["status"] == "metadata":
    missing = round["packages"]
```

`javascript_select_version(metadata, spec, locked = "")` picks one version as pnpm
does: a locked version that still matches, then a matching `latest`, then the highest
matching release that is not deprecated. The other package managers have their own
rules, so use their functions.

`javascript_resolve_registry_round` is a ready-made
[deferred callback](/reference/modules/deferred#the-deferred-callback) that repeats these rounds. The
[`javascript_dependencies`](/reference/prelude/javascript_dependencies) kind uses it
when `resolution = "update"`.

## Swift package selection callbacks

These functions select Swift package versions and turn the result into targets:

| Function | Use |
| --- | --- |
| `swift_package_resolution_round(ctx)` | A [deferred callback](/reference/modules/deferred#the-deferred-callback). It returns `swift_package_metadata` targets to fetch until the selection is complete |
| `swift_package_lower_selected_graph(ctx)` | A deferred callback that defines the targets of one package from a finished selection |
| `swift_package_selected_target_name(identity, name, target_prefix = "SwiftPackage")` | The name to promise for a package's target |
| `swift_package_xcode_roots(objects, project, project_path = "")` | The package requirements of one decoded Xcode project. Supports exact versions, ranges, next major or minor, branches, revisions and local paths |

`swift_package_resolution_round` reads these `args`:

| Argument | Value |
| --- | --- |
| `roots`, `packages`, `pins` | The requirements, the known packages and the locked versions |
| `selection_name` | Name of the target that writes `selection.json`, and `Package.resolved` when needed |
| `tools_version` | Swift tools version of the root package, which selects the lockfile format |
| `current_tools_version` | Version of the running toolchain, which selects version-specific Git tags |
| `swift`, `toolchain_identity` | The compiler and its identity |
| `previous_lock`, `origin_hash`, `mirrors` | Values to keep from the existing lockfile and settings |

`swift_package_lower_selected_graph` reads the finished `selection`, the package's
`identity`, its `sources`, and optional `attrs` and `target_prefix`. The two built-in
kinds that use these functions,
[`swift_package_workspace`](/reference/prelude/swift_package_workspace) and
[`xcode_workspace`](/reference/prelude/xcode_workspace), suit most projects.

## JavaScript workspace builds

[`pnpm_workspace`](/reference/prelude/pnpm_workspace) runs the `build` and `test`
scripts of a pnpm workspace. Name the files each build writes, and the builds that a
test reads:

```starlark
pnpm_workspace(
    name = "pnpm",
    build_outputs = {"library": ["packages/library/dist"]},
    test_builds = {"app": ["library__build"]},
)
```

Paths are relative to the workspace root, and keys are package names.

A kind that runs scripts in an installed workspace asks for the
`javascript_dependency_set` provider:

| Field | Value |
| --- | --- |
| `javascript_root` | The installation directory. Copy it before you run scripts, because they may write to it |
| `javascript_source_root` | The package's own directory in the workspace, or `""` for the root |
| `javascript_sources` | Workspace files to place over the installation at the same relative paths, and to declare as inputs |
| `javascript_workspace_bins` | Files to make executable in your copy |
| `javascript_tools` | The package manager: `name`, `executable`, `version` when known, and `identity` for `toolchain_identity` |

In `javascript_tools`, a nonempty `staged_launcher` is the program's path inside the
installation, so run it from your copy. `ignore_workspace` is true when pnpm must not
look for a workspace above the directory.
[`javascript_build`](/reference/prelude/javascript_build) does all this and suits most
builds. It returns its outputs as `products`.

## Go requirement previews

[`go_module_resolution`](/reference/prelude/go_module_resolution) shows what an
update of `go.mod` and `go.sum` would change:

```starlark
go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "go.sum"],
    propose_updates = True,
)
```

Building it writes the new files to a `proposed` directory in the target's output,
with a `transaction.json` beside it. Your files do not change. Validate the proposal,
then apply it by running the command again without `--check`:

```sh
struo edit sources --file <transaction.json> --outputs <result-directory> --check
```

If a file changed since the build, the whole proposal is refused. A kind of your own
can offer the same with a [source update](/reference/modules/resolvers#propose-changes-to-source-files).
