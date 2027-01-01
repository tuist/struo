# `github_step`

A `github_step` is one operation on the machine of a GitHub Actions job, such as a step of the
workflow. Struo adds these targets while
[a workflow runs](/reference/prelude/github_workflows#run-workflows-for-an-event). You don't
declare them yourself.

The steps of a job share one virtual machine and run in order, so each one depends on the
one before it. Struo decides on the next step after the last one ended, because its
condition and inputs can use what earlier steps wrote. A step is never cached.

To see a repository that leads to one, print its starter:

```sh
struo query example github_step github-step
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `title` | string | yes | | What the operation is called in the log |
| `spec` | string | yes | | The operation, as JSON for the program inside the machine |
| `machine` | string | yes | | Names the job's machine |
| `user` | string | yes | | The user that runs the operation |
| `image` | string | no | | The image the machine starts from. Only the first operation of a job sets it |
| `stop` | bool | no | | Whether this is the job's last operation |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | any target | The operation before this one, and what this one copies into the machine |

## Providers and verbs

The target emits `result`, and `artifacts` from the last operation of a job. Its verb is `build`,
with the `default` output group.

## Sources

- [Workflow syntax for GitHub Actions](https://docs.github.com/actions/reference/workflows-and-actions/workflow-syntax#jobsjob_idsteps)
  describes steps.
