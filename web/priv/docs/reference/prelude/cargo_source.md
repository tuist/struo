# `cargo_source`

One Cargo source acquired by its native archive checksum or exact Git commit.

See [`cargo_workspace`](/reference/prelude/cargo_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  |  |
| `checksum` | string | yes |  |  |
| `revision` | string | no |  | Exact Git commit instead of an archive checksum, including recursively pinned Git submodules. |

## Providers and capabilities

Providers: `cargo_source`.

- `build`: no named output groups.
