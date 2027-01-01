# `github_job`

A `github_job` is one job of a [GitHub Actions](https://docs.github.com/actions) workflow.
[`github_workflows`](/reference/prelude/github_workflows) adds one for each job. You don't declare
it yourself.

Its name is the workflow's file name and the job's identifier: the job `test` in
`.github/workflows/ci.yml` is `ci.yml.test`. It depends on the jobs in its `needs`.

## Example

```sh
struo run ci.yml.test --event event.json
```

This [runs the job](/reference/prelude/github_workflows#run-workflows-for-an-event) after the jobs
it needs. When one of those fails and this job is skipped for it, the command fails too and
shows what went wrong there.

Print a repository with a job:

```sh
struo query example github_job github-job
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `title` | string | no | | The job's own `name` |
| `runs_on` | list&lt;string&gt; | no | `[]` | The runner labels in `runs-on` |
| `uses` | string | no | | The reusable workflow the job calls instead of running steps |
| `not_started` | string | no | | Why the event given to `struo run` does not start the job's workflow |
| `result` | string | no | | How the job ended, as JSON |

A job with a matrix is one target. Expressions such as `${{ matrix.os }}` depend on the
run, so attributes show them as written.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | any target | The jobs that must finish first. After a run, what the job did |

## Providers and verbs

The target emits `result`, `job` and `artifacts`. Its verb is `run`, with the `default` output
group.

## Sources

- [Workflow syntax for GitHub Actions](https://docs.github.com/actions/reference/workflows-and-actions/workflow-syntax#jobs)
  describes jobs and `needs`.
