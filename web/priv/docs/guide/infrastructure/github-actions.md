# GitHub Actions

Run the Struo triggers your repository declares from one fixed GitHub Actions
workflow. Adding, changing, or removing a trigger edits `struo.star`, never the
workflow.

**Capabilities:** CI orchestration through the workflow below. GitHub Actions
is not a Struo execution or shared-cache provider.

::: warning Example adapter, not a native integration
This workflow connects GitHub Actions to the experimental
[trigger](/guide/infrastructure/triggers) worker interface. Struo ships no
GitHub App and does not receive webhooks; GitHub still needs this one workflow
file to subscribe to events.
:::

## Prerequisites

Declare at least one trigger in your root `struo.star` and commit it to the
default branch:

```python
trigger(
    id = "verify-changes",
    on = {"event": "vcs.change_proposed", "refs": ["refs/heads/main"]},
    invoke = [{
        "affected": True,
        "capability": "test",
        "configuration": {"os": "linux", "arch": "x86_64", "tokens": []},
    }],
)
```

The workflow reads triggers from the default branch, not from the commit it
tests, so narrowing a trigger in a pull request does not change what that pull
request runs. GitHub runs a pull request's own copy of the workflow file, so
protect `.github/workflows/struo.yml` with code owners or a ruleset as well. To
pin an approved revision instead, set the repository variable
`STRUO_DEFINITION_REVISION` to a full commit ID.

## Configuration

Save this file as `.github/workflows/struo.yml`. It maps GitHub's events to
Struo's forge-neutral ones, asks Struo which triggers match, and runs each
match as one job:

| GitHub event | Struo event | `ref` | `base` |
| --- | --- | --- | --- |
| `push` | `vcs.ref_changed` | the pushed ref | the previous commit, when the push has one |
| `pull_request` | `vcs.change_proposed` | the pull request's target branch | the merge base with the target branch |
| `schedule` | `schedule` | the default branch | none |
| `workflow_dispatch` | `manual` | the chosen branch | none |

```yaml
name: Struo

on:
  push:
  pull_request:
  workflow_dispatch:
  schedule:
    - cron: "0 4 * * *"

permissions:
  contents: read

concurrency:
  group: struo-${{ github.event_name }}-${{ github.event.pull_request.number || github.ref }}
  cancel-in-progress: ${{ github.event_name == 'pull_request' }}

env:
  STRUO_VERSION: latest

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
      - name: Install Struo
        run: |
          curl -fsSL https://mise.run | sh
          cd "$HOME" && ~/.local/bin/mise use -g "github:tuist/struo@$STRUO_VERSION"
          echo "$HOME/.local/share/mise/shims" >> "$GITHUB_PATH"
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
      - name: Install Struo
        run: |
          curl -fsSL https://mise.run | sh
          cd "$HOME" && ~/.local/bin/mise use -g "github:tuist/struo@$STRUO_VERSION"
          echo "$HOME/.local/share/mise/shims" >> "$GITHUB_PATH"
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
          if [ "$TRIGGERS" = '[]' ]; then echo "::notice::No Struo trigger matches this event"; exit 0; fi
          test "$RUN" = success || { echo "::error::A Struo trigger failed"; exit 1; }
```

Edit the `schedule` cron to change when scheduled triggers run, and
`STRUO_VERSION` to pin a Struo release. A trigger whose configuration names
Linux on x86-64 or ARM, or macOS on ARM, runs on the matching GitHub-hosted
runner. Extend `RUNNERS` to route other configurations to your own runners.

## Usage

Open a pull request against `main`. The `plan` job lists the matching triggers
in the run summary, one job runs per trigger, and the `struo` job reports the
combined result. Make `struo` the required status check: it fails when
matching fails or any trigger fails, and passes when no trigger matches.

A trigger with `affected = True` runs only the tests the change reaches
through declared inputs and dependencies. Without a `base`, such as on a
schedule or the first push of a new branch, it runs every test. On a push, the
base is the commit the branch pointed at before, so a push after a failed push
tests only its own changes. A newer push cancels an older run only for pull
requests; pushes, schedules, and manual runs each finish.

## Limits and cleanup

- Pull requests from forks run with read-only permissions and no secrets, as
  GitHub runs any `pull_request` workflow.
- Each trigger runs as one job. Struo builds the dependencies inside that job;
  the workflow never generates a job per action.
- Trigger runs use a dedicated local cache, not a shared cache, so each job
  starts cold.
- A trigger whose invocations need different platforms fails the plan. Split
  it into one trigger per platform.

To stop using the workflow, delete `.github/workflows/struo.yml`. The triggers
in `struo.star` stay valid for other adapters.

## Next steps

- [Triggers](/guide/infrastructure/triggers), for events, ref patterns, and
  affected selection.
- [Buildkite Dynamic Pipelines](/guide/infrastructure/buildkite), for an
  adapter that generates pipeline steps.
