# `github_release_metadata`

What GitHub says about one release. `struo lock` generates it for a
[`github_release`](/reference/prelude/github_release) target, and builds never do.
You don't declare it.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  | API address of the release |
| `refresh` | string | yes |  | Identity of this lookup. A new one asks GitHub again |
| `authorization` | string | no |  | Authorization scheme and the environment variable that holds the token |

## Providers and verbs

Providers: `github_release_metadata`.

- `build`: no named output groups.
