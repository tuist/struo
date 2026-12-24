# `github_job_instance`

How one row of a GitHub Actions job's matrix ended.

## Description

A job without a matrix has one. The job `test` in `ci.yml` has the rows `ci.yml.test.1`,
`ci.yml.test.2` and so on.

Struo adds this target while [a workflow
runs](/reference/prelude/github_workflows#run-workflows-for-an-event). You never
declare one.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `title` | string | yes | | The job's name and the values of its row |
| `result` | string | yes | | The result, outputs and failed steps, as JSON |

## Dependency edges

| Edge | Expected providers | Description |
| --- | --- | --- |
| `deps` | any | The last operation of the job, or the jobs it waited for when it did not run |

## Providers

The target emits `result` and `artifacts`.

## Example

```sh
struo query example github_job_instance github-job-instance
```

## Sources

- [Running variations of jobs](https://docs.github.com/actions/how-tos/write-workflows/choose-what-workflows-do/run-job-variations)
  describes the matrix.
