# `mix_resolved_dependencies`

Settled Mix dependency closure with a proposed native lockfile and an explicit source transaction.

See [`mix_dependencies`](/reference/prelude/mix_dependencies) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `lock_text` | string | yes |  |  |
| `previous_text` | string | yes |  |  |
| `lock_exists` | bool | yes |  |  |
| `destination` | string | yes |  |  |
| `path_destinations` | map&lt;string, string&gt; | no | `{}` | Settled workspace-relative path dependency source roots. |
| `_mix_publication` | string | no | `{}` | Resolver-owned semantic read and membership preconditions for explicit lock publication. |

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `elixir_app` |  |

## Providers and capabilities

Providers: `elixir_app`, `mix_dependency_set`.

- `build`: output groups `default`.
