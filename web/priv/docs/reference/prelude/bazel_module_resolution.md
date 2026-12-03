# `bazel_module_resolution`

Experimental graph-owned selection of declared registry MODULE dependencies. Acquires module metadata in deferred rounds without running native Bazel resolution and emits selection.json, extension_catalog.json, a candidate MODULE.bazel.lock and a guarded source_transaction.json for explicit struo edit sources application. The catalog derives native extension and direct repository-rule identities without evaluating them. Repository overrides and injections fail explicitly. Does not yet inject Bazel built-ins, check yanked versions, evaluate extensions, acquire source repositories or replace bazel_workspace action analysis.

See [`bazel_workspace`](/reference/prelude/bazel_workspace) for the workspace entry point.

Registry-backed `single_version_override` can apply an ordered list of UTF-8
patch files from regular files in the main repository, using `patch_strip`.
Configure `STRUO_BAZEL_INSTALL_BASE` and `STRUO_BAZEL_BRIDGE_CLASSPATH` for
the pinned Bazel 9.3.3 patch engine. Only `MODULE.bazel` hunks affect module
selection. The workspace build then applies the complete patches to the
fetched repository after installing the original registry module file, and
checks that the patch bytes still match those used during selection. Use
normalized main-repository file labels. Across all overrides, the resolver
admits at most 256 patch entries and has a conservative 4 MiB input budget.
Patch commands, patches from external repositories, and custom package
lookup via `REPO.bazel` are unsupported.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `registries` | list&lt;string&gt; | no | `["https://bcr.bazel.build"]` | Ordered native registry URLs, including absolute file URLs. |
| `bazel_version` | string | no | `"9.3.3"` | Explicit native semantics version for MODULE evaluation and selection. |
| `ignore_dev_dependencies` | bool | no | `false` | Exclude the root module's dev dependencies. |
| `refresh_identity` | string | no | `"initial"` | Explicit metadata observation generation. Change it to authorize fresh observations. |
| `cache_only` | bool | no | `false` | Restore recorded metadata without contacting registries. |
| `resolver_inputs` | list&lt;string&gt; | no | `["MODULE.bazel", "MODULE.bazel.lock"]` | Native manifest and optional lockfile text consumed by resolution. |

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `bazel_module_metadata` |  |

## Providers and capabilities

Providers: `artifact`, `bazel_module_resolution`.

- `build`: output groups `default`, `artifact`.
