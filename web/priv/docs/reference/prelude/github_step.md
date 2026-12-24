# `github_step`

One operation on the machine of a GitHub Actions job, such as a step.

## Description

The steps of a job share one virtual machine and run in order, so each one depends on the
one before it. Struo decides on the next step after the last one ended, because its
condition and inputs can use what earlier steps wrote. A step is never cached.

Struo adds this target while [a workflow
runs](/reference/prelude/github_workflows#run-workflows-for-an-event). You never
declare one.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `title` | string | yes | | What the operation is called in the log |
| `spec` | string | yes | | The operation, as JSON for the program inside the machine |
| `machine` | string | yes | | Names the job's machine |
| `user` | string | yes | | The user that runs the operation |
| `image` | string | no | | The image the machine starts from. Only the first operation of a job sets it |
| `stop` | bool | no | | Whether this is the job's last operation |

## Dependency edges

| Edge | Expected providers | Description |
| --- | --- | --- |
| `deps` | any | The operation before this one, and what this one copies into the machine |

## Providers

The target emits `result`, and `artifacts` from the last operation of a job.

## Example

```sh
struo query example github_step github-step
```

## Sources

- [Workflow syntax for GitHub Actions](https://docs.github.com/actions/reference/workflows-and-actions/workflow-syntax#jobsjob_idsteps)
  describes steps.
