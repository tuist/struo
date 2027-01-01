# `github_action_revision`

A `github_action_revision` looks up the commit that a tag or branch of an action's repository
names. Struo adds these targets while
[a workflow runs](/reference/prelude/github_workflows#run-workflows-for-an-event). Tags such as
`v4` move, so each run looks them up again, and all jobs of a run use the same commit. You don't
declare them yourself.

To see a repository that leads to one, print its starter:

```sh
struo query example github_action_revision github-action-revision
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `repository` | string | yes | | Owner and name of the repository on GitHub |
| `ref` | string | yes | | The tag or branch, as written after `@` |
| `run_id` | string | yes | | The run that asks |

## Providers and verbs

The target emits `response`. Its verb is `build`, with the `default` output group.

## Sources

- [Using versions of actions](https://docs.github.com/actions/how-tos/write-workflows/choose-what-workflows-do/find-and-customize-actions#using-release-management-for-your-custom-actions)
  describes references to actions.
