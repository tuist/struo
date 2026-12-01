# `mix_hex_source`

Acquires and verifies one immutable Hex package before its independent Mix or Rebar compilation.

See [`mix_dependencies`](/reference/prelude/mix_dependencies) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `urls` | list&lt;string&gt; | yes |  |  |
| `package` | string | yes |  |  |
| `version` | string | yes |  |  |
| `checksum` | string | yes |  |  |
| `outer_checksum` | string | yes |  |  |

## Providers and capabilities

Providers: `mix_source`.

- `build`: output groups `default`.
