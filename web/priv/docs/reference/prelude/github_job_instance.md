# `github_job_instance`

A `github_job_instance` records how one row of a GitHub Actions job's matrix ended. Struo adds
these targets while
[a workflow runs](/reference/prelude/github_workflows#run-workflows-for-an-event). You don't
declare them yourself.

A job without a matrix has one. The job `test` in `ci.yml` has the rows `ci.yml.test.1`,
`ci.yml.test.2` and so on.

To see a repository that leads to one, print its starter:

```sh
struo query example github_job_instance github-job-instance
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `title` | string | yes | | The job's name and the values of its row |
| `result` | string | yes | | The result, outputs and failed steps, as JSON |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | any target | The last operation of the job, or the jobs it waited for when it did not run |

## Providers and verbs

The target emits `result` and `artifacts`. Its verb is `build`, with the `default` output group.

## Sources

- [Running variations of jobs](https://docs.github.com/actions/how-tos/write-workflows/choose-what-workflows-do/run-job-variations)
  describes the matrix.
