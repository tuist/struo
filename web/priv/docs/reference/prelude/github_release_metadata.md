# `github_release_metadata`

A `github_release_metadata` target holds what GitHub says about one release. `struo lock` creates
it for a [`github_release`](/reference/prelude/github_release) target, and builds never do. You
don't declare it yourself.

To see a project that leads to one, print its starter:

```sh
struo query example github_release_metadata github-release-lookup
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  | API address of the release |
| `refresh` | string | yes |  | Identity of this lookup. A new one asks GitHub again |
| `authorization` | string | no |  | Authorization scheme and the environment variable that holds the token |

## Providers and verbs

The target emits `github_release_metadata`. Its verb is `build`, without named output groups.
