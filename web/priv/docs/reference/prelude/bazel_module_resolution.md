# `bazel_module_resolution`

A `bazel_module_resolution` chooses the Bazel modules that a `MODULE.bazel` asks for, without
running Bazel, and proposes a `MODULE.bazel.lock`. Declare one only to see or update that
choice. To build the project, use [`bazel_workspace`](/reference/prelude/bazel_workspace).
This kind is experimental.

## Example

```starlark
bazel_module_resolution(
    name = "Modules",
    srcs = ["MODULE.bazel"],
)
```

Print the complete starter, with its source files:

```sh
struo query example bazel_module_resolution bazel-module-resolution
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `registries` | list&lt;string&gt; | no | `["https://bcr.bazel.build"]` | Registries to search, in order. `file:` URLs have to be absolute. |
| `bazel_version` | string | no | `"9.3.3"` | Bazel version whose rules for `MODULE.bazel` apply. |
| `ignore_dev_dependencies` | bool | no | `false` | Leave out the dev dependencies of the root module. |
| `refresh_identity` | string | no | `"initial"` | Change this value to ask the registries again instead of reusing saved answers. |
| `cache_only` | bool | no | `false` | Use saved metadata only, and never contact a registry. |
| `resolver_inputs` | list&lt;string&gt; | no | `["MODULE.bazel", "MODULE.bazel.lock"]` | The manifest and lockfile to read. |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `bazel_module_metadata` | Set by Struo to the metadata it looked up |

## Providers, verbs, and outputs

The target emits `artifact` and `bazel_module_resolution`. Its verb is `build`, with the
`default` and `artifact` output groups. Building it writes:

| File | Content |
| --- | --- |
| `selection.json` | The modules that were chosen |
| `extension_catalog.json` | The module extensions and repository rules that the modules use. Struo lists them and doesn't run them |
| `MODULE.bazel.lock` | The proposed lockfile |
| `source_transaction.json` | The change to your lockfile. Nothing is written to your sources until you apply it with `struo edit sources` |

Repository overrides and injections stop the build. Struo doesn't check whether a registry
withdrew ("yanked") a version, and it doesn't add the modules that are built into Bazel.

## Patch a module

A `single_version_override` of a module from a registry can apply patches. List UTF-8 files of the main
repository in order, by label, and set `patch_strip` as in Bazel. This needs Bazel 9.3.3: set
`STRUO_BAZEL_INSTALL_BASE` and `STRUO_BAZEL_BRIDGE_CLASSPATH` to its parts.

Only the changes to `MODULE.bazel` affect which modules are chosen. Building the workspace later applies
the complete patches, and fails when a patch file changed since then. All overrides together can have 256
patches and 4 MiB. Patch commands, patches from other repositories, and package lookup through
`REPO.bazel` aren't supported.
