# Triggers in CI

A [trigger](/guide/infrastructure/triggers) says what to run when something happens in your repository, but Struo doesn't hear about a push or a pull request by itself. Your CI service does. A small job connects the two: it tells Struo what happened and runs the triggers that match.

On a clean checkout of the commit to test, that job does three things:

1. It activates the triggers from a commit you approved, such as the tip of `main`. If it used the commit under test, a pull request could remove its own tests.
2. It writes the [event file](/guide/infrastructure/triggers#try-it-on-your-computer) from what the CI service reports.
3. It runs each matching trigger on a machine that fits the trigger's `configuration`, and reports the result.

Below is a complete setup for [GitHub Actions](#github-actions) and one for [Buildkite](#buildkite). You copy one and look after it, so read [how to keep it safe](#keep-the-setup-safe) first.

## Keep the setup safe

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

## GitHub Actions

Commit a trigger to your default branch, and add `.struo/` to `.gitignore`, because a trigger runs only in a clean checkout. This one tests what a pull request affects:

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

Then save this as `.github/workflows/struo.yml`. The `plan` job asks Struo which triggers match the event, `run` starts one job for each, and `struo` reports a single result that you can require before merging.

Adapt your copy before you commit it:

- Add the install step from the [CI page](/guide/ci#run-struo-in-a-job) before each `Check Struo` step.
- Change `branches` to match your trigger.
- Change `RUNNERS` if you use your own machines. All the targets of one trigger need the same platform, so write one trigger per platform.

The workflow is long. What to check before you rely on it, and how to react to other events, comes after it.

```yaml
name: Struo

on:
  pull_request:
    branches: [main]

permissions:
  contents: read

concurrency:
  group: struo-${{ github.event_name }}-${{ github.event.pull_request.number || github.ref }}
  cancel-in-progress: ${{ github.event_name == 'pull_request' }}

jobs:
  plan:
    runs-on: ubuntu-latest
    outputs:
      definition: ${{ steps.plan.outputs.definition }}
      observation: ${{ steps.plan.outputs.observation }}
      triggers: ${{ steps.plan.outputs.triggers }}
    steps:
      - uses: actions/checkout@v6
        with:
          ref: ${{ github.event.pull_request.head.sha || github.sha }}
          fetch-depth: 0
          persist-credentials: false
      - name: Check Struo
        run: struo --version
      - name: Match triggers
        id: plan
        env:
          DEFAULT_BRANCH: ${{ github.event.repository.default_branch }}
          STRUO_DEFINITION_REVISION: ${{ vars.STRUO_DEFINITION_REVISION }}
        run: |
          python3 - <<'PY'
          import json, os, subprocess

          RUNNERS = {
              ("linux", "x86_64"): "ubuntu-latest",
              ("linux", "aarch64"): "ubuntu-24.04-arm",
              ("macos", "aarch64"): "macos-latest",
          }
          ALIASES = {"darwin": "macos", "arm64": "aarch64", "amd64": "x86_64"}

          def git(*args):
              return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout.strip()

          def has_commit(revision):
              return subprocess.run(["git", "cat-file", "-e", revision + "^{commit}"], capture_output=True).returncode == 0

          def struo(*args):
              return subprocess.run(["struo", "--format", "json", *args], capture_output=True, text=True)

          name = os.environ["GITHUB_EVENT_NAME"]
          with open(os.environ["GITHUB_EVENT_PATH"]) as file:
              payload = json.load(file)

          if name == "push":
              observation = {"event": "vcs.ref_changed", "ref": payload["ref"], "revision": payload["after"]}
              if not payload.get("deleted") and set(payload["before"]) != {"0"} and has_commit(payload["before"]):
                  observation["base"] = payload["before"]
          elif name == "pull_request":
              change = payload["pull_request"]
              observation = {
                  "event": "vcs.change_proposed",
                  "ref": "refs/heads/" + change["base"]["ref"],
                  "revision": change["head"]["sha"],
              }
              merge_base = subprocess.run(["git", "merge-base", change["base"]["sha"], change["head"]["sha"]],
                                          capture_output=True, text=True)
              if merge_base.returncode == 0:
                  observation["base"] = merge_base.stdout.strip()
          elif name in ("schedule", "workflow_dispatch"):
              observation = {
                  "event": "schedule" if name == "schedule" else "manual",
                  "ref": os.environ["GITHUB_REF"],
                  "revision": os.environ["GITHUB_SHA"],
              }
          else:
              raise SystemExit(f"Struo does not map the {name} event")

          triggers = []
          definition = os.environ.get("STRUO_DEFINITION_REVISION") or git(
              "rev-parse", "refs/remotes/origin/" + (os.environ.get("DEFAULT_BRANCH") or os.environ["GITHUB_REF_NAME"])
          )
          if payload.get("deleted"):
              print("::notice::The ref was deleted; no Struo trigger runs")
          elif subprocess.run(["struo", "edit", "activate-triggers", "--revision", definition], capture_output=True).returncode != 0:
              raise SystemExit(f"Struo could not activate the triggers at {definition}")
          else:
              event_path = os.path.join(os.environ["RUNNER_TEMP"], "struo-event.json")
              with open(event_path, "w") as file:
                  json.dump(observation, file)
              for trigger in json.loads(struo("query", "triggers").stdout)["activation"]["triggers"]:
                  plan = struo("query", "trigger-plan", trigger["id"], "--file", event_path)
                  if plan.returncode != 0:
                      if "trigger_event_mismatch" in plan.stdout + plan.stderr:
                          continue
                      raise SystemExit(plan.stdout + plan.stderr)
                  platforms = {
                      (ALIASES.get(c["os"], c["os"]), ALIASES.get(c["arch"], c["arch"]))
                      for c in (invocation["configuration"] for invocation in trigger["invoke"])
                  }
                  if len(platforms) != 1 or next(iter(platforms)) not in RUNNERS:
                      raise SystemExit(f"Trigger {trigger['id']} needs one of {sorted(RUNNERS)}, not {sorted(platforms)}")
                  triggers.append({"id": trigger["id"], "runner": RUNNERS[next(iter(platforms))]})

          with open(os.environ["GITHUB_OUTPUT"], "a") as output:
              output.write(f"definition={definition}\n")
              output.write(f"observation={json.dumps(observation)}\n")
              output.write(f"triggers={json.dumps(triggers)}\n")
          with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
              summary.write(f"Struo event `{observation['event']}` on `{observation['ref']}` matches "
                            f"{', '.join('`' + t['id'] + '`' for t in triggers) or 'no trigger'}.\n")
          PY

  run:
    needs: plan
    if: needs.plan.outputs.triggers != '[]'
    name: ${{ matrix.trigger.id }}
    runs-on: ${{ matrix.trigger.runner }}
    timeout-minutes: 60
    strategy:
      fail-fast: false
      matrix:
        trigger: ${{ fromJSON(needs.plan.outputs.triggers) }}
    steps:
      - uses: actions/checkout@v6
        with:
          ref: ${{ github.event.pull_request.head.sha || github.sha }}
          fetch-depth: 0
          persist-credentials: false
      - name: Check Struo
        run: struo --version
      - name: Run trigger
        env:
          DEFINITION: ${{ needs.plan.outputs.definition }}
          OBSERVATION: ${{ needs.plan.outputs.observation }}
          TRIGGER: ${{ matrix.trigger.id }}
        run: |
          struo edit activate-triggers --revision "$DEFINITION"
          printf '%s' "$OBSERVATION" > "$RUNNER_TEMP/struo-event.json"
          struo run --trigger "$TRIGGER" --event "$RUNNER_TEMP/struo-event.json"

  struo:
    needs: [plan, run]
    if: always()
    runs-on: ubuntu-latest
    steps:
      - env:
          PLAN: ${{ needs.plan.result }}
          RUN: ${{ needs.run.result }}
          TRIGGERS: ${{ needs.plan.outputs.triggers }}
        run: |
          test "$PLAN" = success || { echo "::error::Struo could not match triggers"; exit 1; }
          if [ -z "$TRIGGERS" ] || [ "$TRIGGERS" = '[]' ]; then echo "::error::No Struo trigger matches this event"; exit 1; fi
          test "$RUN" = success || { echo "::error::A Struo trigger failed"; exit 1; }
```

The workflow reads triggers from the default branch. To use one approved commit instead, set the repository variable `STRUO_DEFINITION_REVISION` to its full ID. A pull request can still edit the workflow file itself, so protect it with code owners or a ruleset.

Before you require the `struo` check, open a pull request that breaks a test and make sure the check fails. It also fails when no trigger matches. A trigger that matches but affects no tests passes, so read the job's output to see what ran.

To react to more events, add them under `on` and write triggers for them:

| GitHub event | Struo event | `ref` | `base` |
| --- | --- | --- | --- |
| `push` | `vcs.ref_changed` | the pushed ref | the previous commit, when the push has one |
| `pull_request` | `vcs.change_proposed` | the pull request's target branch | the merge base with the target branch |
| `schedule` | `schedule` | the default branch | none |
| `workflow_dispatch` | `manual` | the chosen branch | none |

`affected` compares the commit with `base`. Without one, as on a schedule, it runs every test. After a failed push, the next push tests only its own changes, so rerun the failed job.

## Buildkite

On Buildkite, a script adds one job to the running build for each trigger that matches a push. This example handles pushes to branches on Linux x86-64. It doesn't handle pull requests or tags.

::: danger Isolate the jobs first
Jobs run your project's code with all the permissions of the agent. Default agent settings, queues and `env` entries don't isolate it. Make sure project code can't read agent tokens, secrets or other jobs' files.
:::

You need a [trigger](/guide/infrastructure/triggers#declare-a-trigger) for `vcs.ref_changed`, `.struo/` in `.gitignore`, and a pipeline that receives only branch pushes. The agent that starts the build needs Struo, Git and Python 3. The jobs run on a queue called `struo-linux`, whose agents need Struo, Git, jq and your project's compilers.

In the pipeline's settings, set `STRUO_DEFINITION_REVISION` to the full, lowercase ID of the commit whose triggers you approve. Update it yourself when you approve a change. If you set it to the commit being tested, a push can remove its own tests.

Save this script as `struo-buildkite-pipeline` on the agent that starts builds, outside the repository so that a push can't change it:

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

It stops with an error when no trigger matches or a trigger needs another platform. `--memory-limit 2GiB` limits how much work Struo starts at once. It isn't a hard limit on the job, so set one on your agents too.

Make this the pipeline's command in its Buildkite settings:

```sh
set -eu
pipeline=$(mktemp)
trap 'rm -f "$pipeline"' EXIT
struo-buildkite-pipeline > "$pipeline"
buildkite-agent pipeline upload --no-interpolation "$pipeline"
```

`--no-interpolation` leaves the variables for the job to fill in. Don't retry this step automatically, because a second attempt fails if the first one already added the jobs.

You can check the generated steps before using them. In a clean checkout, set the variables that Buildkite would, then run the script:

```sh
export BUILDKITE_SOURCE=webhook BUILDKITE_PULL_REQUEST=false BUILDKITE_BRANCH=main
export BUILDKITE_COMMIT=$(git rev-parse HEAD)
export STRUO_DEFINITION_REVISION=$BUILDKITE_COMMIT
struo-buildkite-pipeline > /tmp/struo-pipeline.json
buildkite-agent pipeline upload --no-interpolation --dry-run --format json \
  /tmp/struo-pipeline.json
```

This checks only the format. Use a test pipeline to confirm that a failing test fails the build. Then require the result of the whole build before merging, so that a missing job blocks it too.

## Other services

Any service that can create jobs while a pipeline runs can work the same way. This is the feature to look for:

| Service | Feature |
| --- | --- |
| Woodpecker | [Configuration extensions](https://woodpecker-ci.org/docs/usage/extensions/configuration-extension) |
| Jenkins | [Scripted Pipelines](https://www.jenkins.io/doc/book/pipeline/getting-started/) |
| GitLab | [Dynamic child pipelines](https://docs.gitlab.com/ci/pipelines/downstream_pipelines/#dynamic-child-pipelines) |
| CircleCI | [Dynamic configuration](https://circleci.com/docs/guides/orchestrate/dynamic-config/) |
| Azure Pipelines | [Matrices](https://learn.microsoft.com/en-us/azure/devops/pipelines/process/phases?view=azure-devops#multi-job-configuration) |

## Read next

- [CI](/guide/ci): a plain workflow that runs `struo build` and `struo test` and can share a cache.
- [Triggers](/guide/infrastructure/triggers#choose-events-and-refs): choose other events, branches and tags.
- [Test selection](/guide/graph/test-selection): see how Struo decides which tests a change affects.
