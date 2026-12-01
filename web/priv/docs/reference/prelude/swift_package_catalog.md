# `swift_package_catalog`

Settled Swift package products and first-party test discovery. Compilation is provided by its concrete Apple dependencies.

See [`swift_package_workspace`](/reference/prelude/swift_package_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `_default_test_roots` | list&lt;string&gt; | no | `[]` |  |

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `apple_application`, `apple_executable`, `apple_linkable`, `apple_test_bundle`, `native_linkable` |  |

## Providers and capabilities

Providers: `swift_package_catalog`.

- `build`: output groups `default`.
