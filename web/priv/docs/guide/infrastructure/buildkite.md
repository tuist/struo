# Buildkite

Choose which tests run on a branch push in `struo.star` without keeping a Buildkite pipeline file in the repository. Define a trigger, a rule that pairs an event with work to run. Buildkite can then create one job per matching rule, such as `Struo: verify-main`.

You'll need isolated Buildkite agents for this experimental setup. Trigger runs don't use a shared cache.

::: cards
- checkup_list [Review generated Buildkite jobs](/reference/cli/run): Simulate a push without uploading a pipeline.

  Read https://struo.run/docs-markdown/guide/infrastructure/buildkite for the exact steps. Draft this adapter in a disposable local directory and inspect its generated jobs using synthetic branch-push metadata and an existing approved trigger revision. Keep changes local and reversible. Use no real secrets, remote writes, provisioning, pipeline uploads, pushes, or changes to agent settings. Verify the generated jobs use the approved definition, the intended queue, and the tested commit; check that unsupported events and unmatched refs fail. Stub external commands when needed rather than starting jobs. Report which checks were static or stubbed and what would still need an isolated test pipeline.
:::

<!-- reference -->

To run `struo build` and `struo test` in a Buildkite step, you don't need triggers. [Use Struo in CI](/guide/ci) shows the commands, which also work in a normal pipeline and can use a shared cache.

::: warning Example to copy and maintain
Triggers are experimental, and there is no Struo plugin for Buildkite. This example
handles pushes to branches on Linux x86-64 machines. It does not handle pull
requests, tags, releases, or deployments.
:::

## Prerequisites

- At least one [trigger](/guide/infrastructure/triggers#declare-a-trigger) for
  `vcs.ref_changed`, committed to your repository, and `.struo/` in `.gitignore`.
- A Buildkite pipeline that receives branch pushes only.
- Struo, Git, and Python 3 on the agent that starts the build.
- A queue named `struo-linux` whose agents have Struo, Git, jq, a POSIX shell, and
  your project's compilers and runtimes. Each job needs its own clean checkout of
  the build's commit.

::: danger Isolate the jobs first
Jobs run your project's code with all the permissions of the agent. Default agent
settings, queues, and `env` entries don't isolate it. Before you use this example,
make sure project code can't read agent tokens, secrets, or other jobs' files.
:::

## Configuration

### Approve the triggers

In the pipeline's settings on Buildkite, set `STRUO_DEFINITION_REVISION` to the full,
lowercase ID of the commit whose triggers you approve. Every checkout must have
that commit. Update the value yourself when you approve a trigger change. Never set
it to the commit being tested, or a push can remove its own tests.

### Install the generator

Save this script as `struo-buildkite-pipeline` on the agent that starts builds. Keep
it outside the repository, so a push can't change it:

```python
#!/usr/bin/env python3
import json
import os
import subprocess
import tempfile

if (os.environ.get("BUILDKITE_SOURCE") != "webhook"
        or os.environ.get("BUILDKITE_PULL_REQUEST") != "false"
        or os.environ.get("BUILDKITE_TAG")):
    raise SystemExit("This adapter accepts branch-push builds only")

approved = os.environ["STRUO_DEFINITION_REVISION"]
subprocess.run(
    ["struo", "edit", "activate-triggers", "--revision", approved],
    check=True, stdout=subprocess.DEVNULL,
)
registered = json.loads(subprocess.check_output(
    ["struo", "--format", "json", "query", "triggers"], text=True,
))["activation"]
ref = "refs/heads/" + os.environ["BUILDKITE_BRANCH"]
revision = os.environ["BUILDKITE_COMMIT"]
steps = []

with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as event:
    json.dump({"event": "vcs.ref_changed", "ref": ref, "revision": revision}, event)

def plan(trigger_id):
    return subprocess.run(
        ["struo", "--format", "json", "query", "trigger-plan", trigger_id,
         "--file", event.name],
        capture_output=True, text=True,
    )

try:
    plans = {t["id"]: plan(t["id"]) for t in registered["triggers"]}
finally:
    os.unlink(event.name)

for trigger in registered["triggers"]:
    result = plans[trigger["id"]]
    if result.returncode != 0:
        if "trigger_event_mismatch" in result.stdout + result.stderr:
            continue
        raise SystemExit(result.stdout + result.stderr)
    if any((i["configuration"]["os"], i["configuration"]["arch"])
           != ("linux", "x86_64") for i in trigger["invoke"]):
        raise SystemExit("This queue supports Linux x86-64 configurations only")
    steps.append({
        "key": "struo-" + trigger["id"],
        "label": "Struo: " + trigger["id"],
        "agents": {"queue": "struo-linux"},
        "timeout_in_minutes": 30,
        "env": {
            "STRUO_DEFINITION_REVISION": registered["revision"],
            "STRUO_REF": ref,
            "STRUO_REVISION": revision,
            "STRUO_TRIGGER": trigger["id"],
        },
        "command": [
            "set -eu",
            'struo edit activate-triggers --revision "$STRUO_DEFINITION_REVISION"',
            'observation=$(mktemp)',
            "trap 'rm -f \"$observation\"' EXIT",
            'jq -n --arg ref "$STRUO_REF" --arg revision "$STRUO_REVISION" '
            "'{event: \"vcs.ref_changed\", ref: $ref, revision: $revision}' "
            '> "$observation"',
            'struo --memory-limit 2GiB run --trigger "$STRUO_TRIGGER" '
            '--event "$observation"',
        ],
    })

if not steps:
    raise SystemExit("No approved Struo trigger matches this ref")
print(json.dumps({"steps": steps}))
```

It asks Struo which triggers match the push and prints one Buildkite step for each.
It stops with an error when no trigger matches or a trigger needs another platform.
To support more platforms, add queues and choose between them in `agents`.

`--memory-limit 2GiB` limits how much work Struo starts at once. It is not a hard
limit on the job, so also set memory limits on your agents.

### Start it from Buildkite

Set the pipeline's command in its Buildkite settings:

```sh
set -eu
pipeline=$(mktemp)
trap 'rm -f "$pipeline"' EXIT
struo-buildkite-pipeline > "$pipeline"
buildkite-agent pipeline upload --no-interpolation "$pipeline"
```

Keep `--no-interpolation`, which leaves the variables for the job to fill in. Don't
retry this step automatically: if the first attempt already added the jobs, the
second one fails.

## Usage

Check the generated steps before you use them in a real build. In a clean checkout
with the Buildkite variables set, run:

```sh
struo-buildkite-pipeline > /tmp/struo-pipeline.json
buildkite-agent pipeline upload --no-interpolation --dry-run --format json \
  /tmp/struo-pipeline.json
```

This checks the format only. Use a test pipeline to confirm that the jobs reach the
right agents and that a failing test fails the build.

Then push to a branch. Each matching trigger appears as a job named after it, such
as `Struo: verify-main`. The job fails when a target fails, the checkout has
uncommitted changes, or the checkout is at a different commit. Require the result
of the whole build before merging, so a missing or crashed job also blocks it.

## Cleanup

Run records stay in `.struo/` on the agent. Copy them elsewhere if you need them
after the agent stops.

To stop using the example, remove the command and `STRUO_DEFINITION_REVISION` from
the pipeline's settings. You can keep the triggers in your repository.

## Next steps

- [Use Struo in CI](/guide/ci): run Struo in a normal pipeline with a shared cache.
- [Triggers](/guide/infrastructure/triggers): choose events, branches, and affected
  tests.
- [`struo run` reference](/reference/cli/run): see the options the jobs use.
