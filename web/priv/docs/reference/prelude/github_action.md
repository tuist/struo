# `github_action`

A `github_action` holds the files of a GitHub action at one commit. Struo adds these targets while
[a workflow runs](/reference/prelude/github_workflows#run-workflows-for-an-event), fetches each
commit once without credentials, and reuses it in every job and run. You don't declare them
yourself.

To see a repository that leads to one, print its starter:

```sh
struo query example github_action github-action
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `repository` | string | yes | | Owner and name of the repository on GitHub |
| `commit` | string | yes | | The full commit ID |

## Providers and verbs

The target emits `source` and `archive`. Its verb is `build`, with the `default` output group.

## Sources

- [Metadata syntax for GitHub Actions](https://docs.github.com/actions/reference/workflows-and-actions/metadata-syntax)
  describes `action.yml`.
