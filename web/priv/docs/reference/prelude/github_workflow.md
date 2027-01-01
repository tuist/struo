# `github_workflow`

A `github_workflow` is one [GitHub Actions](https://docs.github.com/actions) workflow file.
[`github_workflows`](/reference/prelude/github_workflows) adds one for each file. You don't
declare it yourself.

Its name is the file's name, which is also how GitHub's own command line names a workflow:
`.github/workflows/ci.yml` is `ci.yml`. It depends on the workflow's jobs.

## Example

```sh
struo run ci.yml --event event.json
```

This [runs the workflow](/reference/prelude/github_workflows#run-workflows-for-an-event). It fails
when a job failed or could not run, or when the event does not start the workflow.

Print a repository with a workflow:

```sh
struo query example github_workflow github-workflow
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `title` | string | no | | The workflow's own `name` |
| `events` | list&lt;string&gt; | no | `[]` | The GitHub events in the workflow's `on`, such as `push` |
| `invalid` | string | no | | Why GitHub would reject the file |
| `not_started` | string | no | | Why the event given to `struo run` does not start the workflow |
| `_optional_resolution` | bool | no | `false` | Set on a file GitHub would reject, so that it does not stop queries about the rest of the graph |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `job` | The jobs of the workflow |

## Providers and verbs

The target emits `jobs`, the result of each job, and `summary` when you run it. Its verb is `run`,
with the `default` output group.

## Sources

- [Events that trigger workflows](https://docs.github.com/actions/reference/workflows-and-actions/events-that-trigger-workflows)
  lists the names in `events`.
