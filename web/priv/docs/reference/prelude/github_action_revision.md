# `github_action_revision`

The commit that a tag or branch of an action's repository names during one run.

## Description

Tags such as `v4` move, so each run looks them up again. All jobs of a run use the same
commit.

Struo adds this target while [a workflow
runs](/reference/prelude/github_workflows#run-workflows-for-an-event). You never
declare one.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `repository` | string | yes | | Owner and name of the repository on GitHub |
| `ref` | string | yes | | The tag or branch, as written after `@` |
| `run_id` | string | yes | | The run that asks |

## Providers

The target emits `response`.

## Example

```sh
struo query example github_action_revision github-action-revision
```

## Sources

- [Using versions of actions](https://docs.github.com/actions/how-tos/write-workflows/choose-what-workflows-do/find-and-customize-actions#using-release-management-for-your-custom-actions)
  describes references to actions.
