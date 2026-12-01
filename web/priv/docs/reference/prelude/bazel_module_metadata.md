# `bazel_module_metadata`

Resolver-generated metadata acquisition or settled-selection stage for bazel_module_resolution.

See [`bazel_workspace`](/reference/prelude/bazel_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `_phase` | string | no | `"metadata"` | Resolver-owned graph stage. |
| `_native_source` | string | no | `""` | Resolver-owned source tree path. |
| `_native_source_host` | bool | no | `false` | Resolver-owned explicit host tool source. |
| `_native_repository` | string | no | `""` | Resolver-owned canonical repository identity. |
| `_native_result_path` | string | no | `""` | Resolver-owned validated native producer result path. |
| `_native_tool` | map&lt;string,string&gt; | no | `{}` | Resolver-owned pinned native evaluation tool paths. |
| `_native_request` | map&lt;string,any&gt; | no | `{}` | Resolver-owned selected native operation, never native module selection. |
| `_native_files` | map&lt;string,string&gt; | no | `{}` | Resolver-owned normalized main-workspace relative destinations and package-relative source paths. |
| `_native_trees` | map&lt;string,string&gt; | no | `{}` | Resolver-owned ready-tree relative destinations and producer output paths. |
| `_url` | string | no |  | Resolver-owned metadata URL. |
| `_trust` | string | no |  | Resolver-owned registry trust identity. |
| `_selected` | map&lt;string,any&gt; | no | `{}` | Resolver-owned settled module mapping. |
| `_lock` | string | no | `""` | Resolver-owned native lock candidate. |
| `_reads` | list&lt;any&gt; | no | `[]` | Resolver-owned exact source and configuration preimages. |
| `_lock_path` | string | no | `""` | Workspace-relative native lock destination. |
| `_lock_expected` | map&lt;string,string&gt; | no | `{}` | Resolver-owned native lock preimage or explicit absence. |
| `refresh_identity` | string | no | `"initial"` | Resolver-owned metadata observation generation. |
| `cache_only` | bool | no | `false` | Resolver-owned offline acquisition policy. |

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `artifact` |  |

## Providers and capabilities

Providers: `artifact`, `bazel_module_metadata`.

- `build`: output groups `default`, `artifact`.
