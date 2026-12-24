# `github_action`

The files of a GitHub action at one commit.

## Description

Struo fetches a commit without credentials, once, and reuses it in every job and run.

Struo adds this target while [a workflow
runs](/reference/prelude/github_workflows#run-workflows-for-an-event). You never
declare one.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `repository` | string | yes | | Owner and name of the repository on GitHub |
| `commit` | string | yes | | The full commit ID |

## Providers

The target emits `source` and `archive`.

## Example

```sh
struo query example github_action github-action
```

## Sources

- [Metadata syntax for GitHub Actions](https://docs.github.com/actions/reference/workflows-and-actions/metadata-syntax)
  describes `action.yml`.
