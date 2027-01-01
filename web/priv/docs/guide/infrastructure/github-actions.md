# GitHub Actions

Keep one required `struo` check on pull requests even as you change which tests run. In `struo.star`, define a trigger, a rule that tells GitHub Actions what to run for an event. For example, `verify-changes` can test the parts of your project a pull request affects.

Triggers are experimental. Their runs don't use a shared cache.

::: cards
- checkup_list [Review a trigger workflow](/reference/cli/run): Check event selection and failure handling without starting CI.

  Read https://struo.run/docs-markdown/guide/infrastructure/github-actions and draft a local workflow for my existing triggers. List which tests each event and branch would run. Flag gaps before suggesting a required check. Use synthetic events to verify the approved definition, pull request target and merge base, and runner selection. Show that an unsupported platform, no matching trigger, and a failing test each fail the check. Include a passing control. Keep changes local and reversible. Don't use secrets, provision resources, push, dispatch workflows or change repository settings. Report what you ran, what you stubbed and what needs real CI.
:::

<!-- reference -->

To run `struo build` and `struo test` in GitHub Actions, you don't need triggers. Follow [Use Struo in CI](/guide/ci) instead for a normal workflow that can use a shared cache.

::: warning Example to copy and maintain
Triggers are experimental. Struo has no GitHub App, so this workflow file is yours
to adapt.
:::

## Prerequisites

Add a trigger to the `struo.star` at the root of your repository and commit it to
the default branch. This one tests what a pull request affects:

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

Add `.struo/` to `.gitignore`, because a trigger runs only in a clean checkout.

## Configuration

Save this file as `.github/workflows/struo.yml`. It runs one job per matching
trigger. The example listens only for pull requests targeting `main`. Add other
events under `on` only when you have matching triggers in `struo.star`.

Add your team's approved installation step before each `Check Struo` step, or use runners with Struo already installed. Pin the same Struo release on every runner. The version check below does not install it.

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

You may want to change:

- The installation steps, to use your team's fixed Struo release.
- `branches`, to match the target branches in your trigger.
- `RUNNERS`, to use your own runners. The workflow covers Linux on x86-64 and ARM,
  and macOS on ARM.

If the targets of one trigger need different platforms, the `plan` job fails.
Write one trigger per platform.

The version checks cover Struo only. Add steps to the `run` job for the compilers and
runtimes your targets need.

### Protect the rules

The workflow reads triggers from the default branch, so a pull request can't
change which triggers run on it. To use one approved commit instead, set the
repository variable `STRUO_DEFINITION_REVISION` to its full ID.

A pull request can still edit the workflow file itself, and GitHub runs the edited
version. Protect `.github/workflows/struo.yml` with code owners or a ruleset.

## Usage

Open a pull request against `main`. The summary of the `plan` job lists the
matching triggers, each trigger runs as its own job, and the `struo` job reports
the combined result.

Before you require `struo` on `main`, try a change that breaks a test and check
that the job fails. The combined check also fails if planning fails or no trigger
matches. A matching trigger can still select zero affected tests. Check the job
output to see which tests ran.

If you add more events, the workflow maps them as follows:

| GitHub event | Struo event | `ref` | `base` |
| --- | --- | --- | --- |
| `push` | `vcs.ref_changed` | the pushed ref | the previous commit, when the push has one |
| `pull_request` | `vcs.change_proposed` | the pull request's target branch | the merge base with the target branch |
| `schedule` | `schedule` | the default branch | none |
| `workflow_dispatch` | `manual` | the chosen branch | none |

A trigger with `affected = true` compares the commit with `base`. Without one, as
on a schedule or the first push of a new branch, it runs every test. After a
failed push, the next push tests only its own changes, so rerun the failed job or
start a manual run to test everything.

Pull requests from forks run with read-only permissions and no secrets.

## Cleanup

To stop using the workflow, delete `.github/workflows/struo.yml` and remove
`struo` from the required checks. You can keep the triggers in `struo.star`.

## Next steps

- [Use Struo in CI](/guide/ci): run Struo in a normal workflow with a shared cache.
- [Triggers](/guide/infrastructure/triggers): choose events, branches, and
  affected tests.
- [Buildkite](/guide/infrastructure/buildkite): see the same idea
  on another service.
