# `mix_hex_metadata`

Acquires a signed Hex registry record without selecting dependency versions.

See [`mix_dependencies`](/reference/prelude/mix_dependencies) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package` | string | yes |  |  |
| `url` | string | yes |  |  |
| `public_key` | string | yes |  |  |
| `offline` | bool | no | `false` | Reject metadata requests without network access when no replayable record exists. |
| `refresh_identity` | string | no | `initial` | Explicit retained signed-registry observation generation. |

## Providers and capabilities

Providers: `mix_metadata`.

- `build`: output groups `default`.
