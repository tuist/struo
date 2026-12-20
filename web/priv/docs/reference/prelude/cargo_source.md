# `cargo_source`

One Cargo source acquired by its native archive checksum or exact Git commit.

See [`cargo_workspace`](/reference/prelude/cargo_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  |  |
| `checksum` | string | yes |  |  |
| `directory` | string | no |  | Workspace-relative selected package directory to snapshot for deferred checksum validation. Set `url` to an empty string in this mode. |
| `revision` | string | no |  | Exact Git commit instead of an archive checksum, including recursively pinned Git submodules. |

## Providers and verbs

Providers: `cargo_source`.

- `build`: no named output groups.

For directory sources, `cargo_workspace` validates the captured native manifest,
checksum metadata, and present declared files before emitting compiler targets.
The source snapshot itself does not resolve dependencies or validate the
selected package graph.
