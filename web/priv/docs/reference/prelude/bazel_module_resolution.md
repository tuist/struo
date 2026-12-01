# `bazel_module_resolution`

Experimental graph-owned selection of declared registry MODULE dependencies. Acquires module metadata in deferred rounds without invoking Bazel and emits selection.json, extension_catalog.json, a candidate MODULE.bazel.lock and a guarded source_transaction.json for explicit struo edit sources application. The catalog derives native extension and direct repository-rule identities without evaluating them. Repository overrides and injections fail explicitly. Does not yet inject Bazel built-ins, check yanked versions, evaluate extensions, acquire source repositories or replace bazel_workspace action analysis.

See [`bazel_workspace`](/reference/prelude/bazel_workspace) for the workspace entry point.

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
