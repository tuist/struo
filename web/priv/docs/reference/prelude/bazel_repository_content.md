# `bazel_repository_content`

Acquires one pinned file and its canonical-ID markers in Bazel's native repository-cache layout. This target does not select modules, evaluate repository rules or extract repositories.

See [`bazel_workspace`](/reference/prelude/bazel_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `urls` | list&lt;string&gt; | yes |  | Ordered retrieval mirrors. URLs do not affect the pinned download's action identity. |
| `algorithm` | string | yes |  | Native repository-cache checksum algorithm. |
| `digest` | string | yes |  | Expected hexadecimal content digest. |
| `canonical_ids` | list&lt;string&gt; | no | `[]` | Native canonical IDs authorized to reuse these bytes; each receives an empty algorithm-hashed marker. |

## Providers and capabilities

Providers: `artifact`, `bazel_repository_content`.

- `build`: output groups `default`, `artifact`.
