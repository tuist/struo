# `nix_store_derivation`

Resolver-owned derivation that passes its built output to the derivations
that depend on it. [`nix_closure`](/reference/prelude/nix_closure) emits
one per missing prerequisite; you don't declare it yourself.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `derivation` | string | yes |  | Exact derivation path in the frozen store |
| `system` | string | yes |  | Platform of the derivations and the remote worker |

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `nix_store_export` | Prerequisite derivations. |

## Providers and capabilities

Providers: `nix_store_export`.

- `build`: no named output groups.
