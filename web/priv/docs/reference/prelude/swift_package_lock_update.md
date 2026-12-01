# `swift_package_lock_update`

Propose a native Package.resolved from a bounded static Package.swift grammar, without executing Swift. Every selected source manifest must use the same grammar. Source publication is blocked pending external native-configuration preconditions; publication-requirements.json is not an apply-authorized transaction.

See [`swift_package_workspace`](/reference/prelude/swift_package_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `dependency_refresh_identity` | string | no | `initial` |  |
| `dependency_cache_only` | bool | no | `false` |  |

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `swift_package_metadata` |  |

## Providers and capabilities

Providers: `artifact`.

- `build`: output groups `default`.
