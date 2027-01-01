# `github_workflows`

A `github_workflows` target finds the [GitHub Actions](https://docs.github.com/actions) workflows
of a repository, so that you can run them on your own computer. Struo creates it, with the name
`github_actions`, when the repository has a `.github/workflows` directory. Declare it yourself only
to change a setting, such as the image of a runner.

## Example

```starlark
github_workflows(
    name = "github_actions",
    srcs = [".github/workflows/*.yml"],
    images = {"ubuntu-latest": "catthehacker/ubuntu:rust-24.04"},
)
```

Print a repository with a workflow:

```sh
struo query example github_workflows github-actions-workflows
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Package-relative globs of the workflow files to read |
| `images` | map&lt;string, string&gt; | no | `{}` | The image a job's machine starts from, by a label in the job's `runs-on` |
| `not_started` | string | no | | Why the event given to `struo run` cannot be used |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `jobs` | The workflows found in the repository |

## Providers and verbs

The target emits `summary`, a JSON file with the result and outputs of each job. Its verb is
`run`, with the `default` output group.

## Targets it creates

Struo reads the `.yml` and `.yaml` files in `.github/workflows` at the root of the repository. It
adds one [`github_workflow`](/reference/prelude/github_workflow) target per file and one
[`github_job`](/reference/prelude/github_job) target per job:

```sh
struo query targets
```

```text
targets:
  github_actions (github_workflows) [run]
  ci.yml (github_workflow) [run]
  ci.yml.lint (github_job) [run]
  ci.yml.test (github_job) [run]
```

Reading a workflow never runs anything in it, and `struo build` and `struo test` leave
these targets out.

A file that GitHub would reject, such as one whose job needs a job that doesn't exist,
keeps its `github_workflow` target but gets no jobs.
`struo query validate-workspace` reports what is wrong with it. The rest of the graph
still works.

To leave all workflows out of the graph, exclude their directory:

```starlark
workspace(exclude = [".github/workflows"])
```

## Run workflows for an event

Describe what happened in a JSON file:

```json
{
  "event": "vcs.ref_changed",
  "ref": "refs/heads/main",
  "revision": "0123456789012345678901234567890123456789",
  "repository": {"owner": "octo", "name": "app", "default_branch": "main"}
}
```

Then run every workflow that the event starts, one workflow, or one job with the jobs it
needs:

```sh
struo run github_actions --event event.json
struo run ci.yml --event event.json
struo run ci.yml.test --event event.json
```

| Field | Meaning |
| --- | --- |
| `event` | `vcs.ref_changed` is a push, `vcs.change_proposed` a pull request, `manual` a `workflow_dispatch`, and `schedule` a schedule |
| `ref` | The full ref that was pushed, or a pull request's target branch |
| `revision` | The full commit ID to run. It must be on GitHub, because jobs check it out from there |
| `repository` | `owner`, `name` and `default_branch` on GitHub |
| `base` | The commit the change starts from |
| `changed_paths` | The changed files, for `paths` filters. Without it, those filters match |
| `change` | `number`, `head_ref`, `title` and `action` of a pull request |
| `inputs` | The inputs of a `workflow_dispatch` |

Struo never caches a step or runs it twice. Add `-vv` to see each step's output as it runs.

## The machine of a job

Each job whose `runs-on` has a label with `ubuntu` or `linux` in it runs in its own small virtual
machine on your computer, with 4 processors and 16 GiB of memory, like GitHub's. When your
[memory limit](/guide/local-execution/memory-limits) is lower, the machine gets what fits, and jobs
that don't fit side by side wait for each other.

On Linux this needs hardware virtualization (`/dev/kvm`). Install
[Microsandbox](https://github.com/superradcompany/microsandbox) 0.5.1, or set `MSB_PATH` to its
`msb` program.

The machine's image has fewer tools than GitHub's own machines, and a step that needs a missing
one fails. To start from another image, or to run jobs whose label Struo doesn't know, name an
image for each label in `images`, as in the [example](#example). Jobs reach the public internet,
and not your network.

A machine has its own Docker, so `docker` commands, service containers and container
actions work without Docker on your computer.

## Secrets and artifacts

Jobs get no credentials. Secrets are empty, and `GITHUB_TOKEN` is a placeholder. Actions
such as `actions/checkout` can read public repositories with it, but GitHub refuses it
with status 401 when a program sends it to `api.github.com` itself. Artifacts pass between the jobs of one run. GitHub's cache
is always empty.

## Differences from GitHub

Struo does not run jobs that need macOS, Windows or another processor type than your
computer's, deploy to an `environment`, call a reusable workflow, or use both `container`
and `services`. Such a job is reported as `unsupported`. It fails its workflow, and jobs
that need it don't run.

Some things work differently:

- A failed row of a matrix does not cancel the others, and `max-parallel` is ignored.
- A `pre` step of an action runs right before the action, not at the start of the job.
- A machine's kernel has no Landlock, so a program that insists on it fails. It also lacks
  the `kernel.apparmor_restrict_unprivileged_userns` setting that Ubuntu adds, so a step
  that changes that setting fails.

## Sources

- [Workflow syntax for GitHub Actions](https://docs.github.com/actions/reference/workflows-and-actions/workflow-syntax)
  describes the files Struo reads.
