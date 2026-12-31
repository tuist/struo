# Triggers

Change which tests run without editing your CI workflow each time. A trigger is a rule in `struo.star` that pairs an event with work to run. For example, `verify-main` can test `checks/core` when someone pushes to `main`.

Triggers are experimental. You maintain the CI job that passes events to Struo, and trigger runs don't use your shared cache.

::: cards
- checkup_list [Draft and inspect a trigger](/reference/cli/run): Check event matching and approved definitions locally.

  Read https://struo.run/docs-markdown/guide/infrastructure/triggers for the exact steps. Draft a trigger for an existing local test target and a synthetic event file outside the repository. Keep changes local and reversible; use no real secrets, remote writes, provisioning, commits, CI dispatches, or trigger execution. Verify the draft with the documented validation command. If an approved trigger is already active, inspect matching and nonmatching events with trigger-plan; do not change activation state without asking. Confirm the target supports the selected verb and explain how base affects affected-test selection. Report command outputs and any checks blocked by the uncommitted draft.
:::

<!-- reference -->

You don't need triggers to use Struo in CI. A normal workflow that runs `struo build` and `struo test` is simpler and can use a shared cache. [Use Struo in CI](/guide/ci) shows one, and most projects should start there.

Compared with a normal workflow:

- You change what CI runs without editing the workflow file.
- CI follows the rules from a commit you approved, so a pull request can't skip
  its own tests by editing them.
- The same rules work on any CI service you connect.

On a fresh CI machine a trigger run starts with an empty local cache and does all the work. Choose an adapter from the [examples below](#connect-a-ci-service).

## Declare a trigger

Add a trigger to the `struo.star` at the root of your repository:

```starlark
trigger(
    id = "verify-main",
    on = {"event": "vcs.ref_changed", "refs": ["refs/heads/main"]},
    invoke = [
        {
            "target": "checks/core",
            "verb": "test",
            "configuration": {"os": "linux", "arch": "x86_64", "tokens": []},
        },
    ],
)
```

This tests the target `checks/core` when `main` changes.

- `id` is a name you choose.
- `on` says which event starts the trigger, and for which branches or tags.
- `target` is an existing target, and `verb` is the command to run on it:
  `build`, `test`, or `run`. `struo query verbs <target>` lists what a target
  supports. A trigger can't run a [loop](/guide/loops); the trigger fails if you
  ask it to.
- `configuration` is the system to build for. The CI machine must match it.

Add more entries to `invoke` to run more targets.

## Try it on your computer

Commit the trigger, make sure `.struo/` is in `.gitignore`, and activate the
triggers from that commit:

```sh
struo edit activate-triggers --revision "$(git rev-parse HEAD)"
```

Triggers take effect only when you activate them from a commit, never from
uncommitted edits. Next, describe the event in a file outside the repository:

```sh
cat > /tmp/event.json <<EVENT
{
  "event": "vcs.ref_changed",
  "ref": "refs/heads/main",
  "revision": "$(git rev-parse HEAD)"
}
EVENT
```

Run the trigger:

```sh
struo run --trigger verify-main --event /tmp/event.json
```

Struo runs the test and prints a JSON record with `"status": "passed"`. The
command fails when the test fails, when the event doesn't match the trigger, when
the repository has uncommitted changes, or when `revision` isn't the commit you
have checked out.

To see whether an event matches without running anything, use
`struo query trigger-plan verify-main --file /tmp/event.json`.

## Choose events and refs

Struo uses its own event names, so triggers don't depend on one CI service:

| Event | When it happens | `ref` in the event file |
| --- | --- | --- |
| `vcs.ref_changed` | A branch or tag points at a new commit | The branch or tag |
| `vcs.change_proposed` | Someone opens or updates a pull request | The branch it targets |
| `schedule` | A scheduled run starts | The branch to check |
| `manual` | A person starts a run | The branch to check |

Write full names in `refs`, such as `refs/heads/main`. A `*` matches within one
part of the name, and `**` matches any number of parts. `refs/heads/release/*`
matches `refs/heads/release/2.0` but not `refs/heads/release/2/0`, and
`refs/tags/**` matches every tag.

## Run the tests a change affects

Set `"affected": True` instead of naming a target:

```starlark
trigger(
    id = "verify-changes",
    on = {"event": "vcs.change_proposed", "refs": ["refs/heads/main"]},
    invoke = [
        {
            "affected": True,
            "verb": "test",
            "configuration": {"os": "linux", "arch": "x86_64", "tokens": []},
        },
    ],
)
```

Add the commit the change started from to the event file, as `base`. Struo
compares it with `revision` and runs the tests that use a changed file, directly
or through a dependency. A changed file that no target lists counts for the tests
of the nearest package, and a change to `struo.star` runs every test.
Without `base`, every test runs. When nothing is affected, the run passes.

If a change deletes a test, `affected` stops running it. Name a test that must
always run as its own `target`: when a change removes it, the run fails.

## Build for another platform

`configuration` can also name a [platform and flags](/guide/graph/configuration)
from your `struo.star`:

```starlark
"configuration": {
    "os": "linux",
    "arch": "x86_64",
    "tokens": [],
    "platform": "linux_musl",
    "flags": {"mode": "opt"},
},
```

This matches `--config platform=linux_musl --config mode=opt` on the command line.
The platform must have the same `os` and `arch`. Flags you leave out keep their
defaults.

## Inspect and edit triggers

```sh
struo query triggers
struo query validate-trigger --file draft.json
struo edit triggers --file changes.json
```

`query triggers` prints the declared and the active triggers, and the JSON format
of a trigger and an event. `edit triggers` takes
`{ "operations": [...] }` with `create`, `update`, or `delete` operations, and
changes nothing if one of them is invalid. Coding agents can use the same
operations as [MCP tools](/reference/mcp/tools). Editing, activating, and running
need `struo mcp --allow-run`.

## List what a repository offers

A service that hosts repositories can ask which triggers and
[loops](/guide/loops) one has, at any commit:

```sh
struo query workflows --at main
```

```text
verify-main          trigger  vcs.ref_changed refs/heads/main
fix-issue            loop     inputs: issue
```

Struo reads `struo.star` and the files it loads. It doesn't run your build tools, and
with `--at` it doesn't need a checkout, so a bare repository works. Add `--format json` for each workflow's inputs and
the command that starts it.

Pass an event file to see which workflows it starts, and why the others don't:

```sh
struo query workflows --at main --event /tmp/event.json
```

`--at` names the commit the rules come from, and `revision` in the event is the
commit to test. Use an approved commit for `--at`, so a pull request can't remove
its own tests. The command fails if it can't read a definition, after it lists the
others. If `struo.star` itself is broken, it lists nothing.

## Connect a CI service

Your CI job must do three things on a clean checkout of the commit to test:

1. Activate the triggers from an approved commit, such as the tip of `main`. Never
   use the commit under test, or a pull request can remove its own tests.
2. Write the event file from what the CI service reports.
3. Run each matching trigger, on a machine that fits its `configuration`, and
   report the result.

Copy a complete example and adapt it:

- [GitHub Actions](/guide/infrastructure/github-actions) uses one workflow file
  for pushes, pull requests, schedules, and manual runs.
- [Buildkite](/guide/infrastructure/buildkite) adds one job per trigger to a
  running build.

Other services can work the same way, but Struo has no example for them. Consult their workflow-generation features:

| Service | Feature |
| --- | --- |
| Woodpecker | [Configuration extensions](https://woodpecker-ci.org/docs/usage/extensions/configuration-extension) |
| Jenkins | [Scripted Pipelines](https://www.jenkins.io/doc/book/pipeline/getting-started/) |
| GitLab | [Dynamic child pipelines](https://docs.gitlab.com/ci/pipelines/downstream_pipelines/#dynamic-child-pipelines) |
| CircleCI | [Dynamic configuration](https://circleci.com/docs/guides/orchestrate/dynamic-config/) |
| Azure Pipelines | [Matrices](https://learn.microsoft.com/en-us/azure/devops/pipelines/process/phases?view=azure-devops#multi-job-configuration) |

Protect the setup before you require it for merging:

- A trigger runs your project's code with all the permissions of the CI machine.
  Struo doesn't isolate it. Keep credentials and the script that selects triggers
  away from jobs that run code from pull requests.
- Struo can't tell whether an event file is genuine. Create it only from data your
  CI service has authenticated.
- Add one final required check that fails when selecting triggers or any job
  fails. Decide what it does when no trigger matches, because some services don't
  handle an empty list of jobs reliably.
- Don't deploy or publish from a trigger. An interrupted run isn't resumed, so the
  work could happen twice or only in part.

## Next steps

- [Use Struo in CI](/guide/ci): set up a normal workflow with a shared cache.
- [GitHub Actions](/guide/infrastructure/github-actions) and
  [Buildkite](/guide/infrastructure/buildkite): copy a complete setup.
- [Run Tests](/guide/graph/testing): define the tests a trigger runs.
- [`struo run` reference](/reference/cli/run): see the trigger and event options.
