# `xcode_package_catalog`

Settled Xcode native products whose package dependencies were selected by Struo.

See [`xcode_workspace`](/reference/prelude/xcode_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `_default_test_roots` | list&lt;string&gt; | no | `[]` |  |

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `apple_application`, `apple_executable`, `apple_linkable`, `apple_test_bundle`, `native_linkable` |  |

## Providers and capabilities

Providers: `xcode_workspace`.

- `build`: output groups `default`.
