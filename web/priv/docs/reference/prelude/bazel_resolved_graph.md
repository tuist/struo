# `bazel_resolved_graph`

Graph-resolved Bazel workspace build roots. Native tools do not select its module versions.

See [`bazel_workspace`](/reference/prelude/bazel_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `_default_test_roots` | list&lt;string&gt; | no | `[]` | Resolver-owned test roots. |

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `bazel_target` |  |

## Providers and capabilities

Providers: `bazel_workspace`, `bazel_target`.

- `build`: no named output groups.
