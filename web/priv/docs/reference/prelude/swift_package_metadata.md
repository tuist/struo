# `swift_package_metadata`

Swift package resolver metadata action. Lists Git references without selecting versions, snapshots explicit source files, evaluates a manifest from explicit sources, or writes an immutable settled selection and native lock proposal. Does not publish source-file updates.

See [`swift_package_workspace`](/reference/prelude/swift_package_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `operation` | string | yes |  |  |
| `location` | string | no | `` |  |
| `revision` | string | no | `` |  |
| `checksum` | string | no | `` |  |
| `trust_identity` | string | no | `` |  |
| `refresh_identity` | string | no | `` |  |
| `cache_only` | bool | no | `false` |  |
| `source` | string | no | `` |  |
| `source_inputs` | list&lt;string&gt; | no | `[]` |  |
| `discovery` | bool | no | `false` | Permit an unreadable optional discovery manifest to produce no package metadata. Referenced manifests remain required. |
| `swift` | string | no | `swift` |  |
| `toolchain_identity` | string | no | `` |  |
| `environment` | map&lt;string,string&gt; | no | `{}` |  |
| `selection` | string | no | `{}` |  |

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `swift_package_metadata` | Metadata and explicit source producers retained for availability and invalidation. |

## Providers and capabilities

Providers: `swift_package_metadata`.

- `build`: output groups `default`.
