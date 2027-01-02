# CI

Your CI service already runs commands on every change, and Struo's are commands like any other. Put `struo build` and `struo test` in the job you have. Nothing about your targets changes, so a failure in CI is one you can repeat on your computer with the same command.

A fresh CI machine has nothing to reuse, though, so a job that only runs those two does all the work every time. This page starts there, then shares results between machines and leaves out the tests a change can't affect.

## Run Struo in a job

This GitHub Actions workflow installs Struo and checks every pull request and every push to `main`:

```yaml
name: CI

on:
  pull_request:
  push:
    branches: [main]

permissions:
  contents: read

jobs:
  check:
    runs-on: ubuntu-latest
    env:
      STRUO_VERSION: "4.13.0"
    steps:
      - uses: actions/checkout@v6
        with:
          fetch-depth: 0
      - name: Install Struo
        run: |
          mkdir -p ~/.local/bin
          curl -fsSL "https://github.com/tuist/struo/releases/download/$STRUO_VERSION/struo-$STRUO_VERSION-x86_64-unknown-linux-gnu.tar.gz" | tar -xz -C ~/.local/bin
          echo "$HOME/.local/bin" >> "$GITHUB_PATH"
      - run: struo build
      - run: struo test
```

Use the commands that work on your computer. `struo build` stops with an error if nothing in your project can be built, so leave it out when you only have tests. If you declared your tests in `struo.star`, write `struo test --all`, because plain `struo test` can leave them out when Struo also finds a native project or a GitHub workflow in the repository.

Use the same version of Struo in CI and on your team's computers. The job also needs the compilers and runtimes your project uses, such as Rust or Node.js, unless Struo [downloads them](/guide/tools). Keep any other checks you have where they are.

On another service, such as Buildkite or GitLab, run the same install, build and test commands in a normal step.

## Share a cache

With a shared cache, a job can download what an earlier job already built. Name a place for the results in `struo.star`. This example uses an HTTP cache server:

```starlark
infrastructure(
    name = "team_cache",
    kind = "http_cache",
    url = "https://cache.example.com",
    auth = {"kind": "bearer", "token_env": "BUILD_CACHE_TOKEN"},
)

use_infrastructure(cache = {"provider": "team_cache"})
```

The first call describes the server and gives it a name you choose. The second one selects it. It can also be a storage bucket or a hosted service, and [the list of providers](/guide/infrastructure/#available-providers) says what each needs to sign in.

If CI changes one app, it now downloads the unchanged libraries and builds only the app. Your own computer can reuse what CI built too, when both have the same operating system and architecture.

## Give CI access

Whoever can write to the cache decides what everyone else gets from it. So let only trusted jobs write, such as the ones for your protected `main` branch, and let pull requests read. Keep two tokens in your CI service's secrets, one of which the server limits to reading, and add this to the job's `env`:

```yaml
      BUILD_CACHE_TOKEN: ${{ github.event_name == 'push' && secrets.CACHE_WRITE_TOKEN || secrets.CACHE_READ_TOKEN }}
      STRUO_CACHE_READ_ONLY: ${{ github.event_name == 'push' && '0' || '1' }}
```

`STRUO_CACHE_READ_ONLY` only tells Struo not to upload. Code in the pull request could unset it, so the limit that protects you is the one on the token. If your server can't make a token that only reads, don't give pull requests one.

Pull requests from forks get no secrets from GitHub. Struo then warns that `BUILD_CACHE_TOKEN` is missing and uses only the local cache.

To check that sharing works, run the trusted job, then run the same commit again on a fresh machine. Targets should say `cached`, and scripts `cache hit`. Some kinds of test always run, such as `node_test`, so check with a build or a script. If it builds again, look for a warning about signing in, then [find out what was different](/guide/memory/evidence). For a script, compare the [versions of the programs it uses](/guide/scripted#share-results-between-computers).

## Run only the affected tests

Struo knows which targets use each file, so it can run only the tests that a change can affect. Tell it which files changed. In the workflow above, replace the `struo test` step with these two:

```yaml
      - name: Test what the pull request affects
        if: github.event_name == 'pull_request'
        shell: bash
        run: |
          git diff --name-only "origin/$GITHUB_BASE_REF...HEAD" |
            sed 's/^/--changed-path=/' > "$RUNNER_TEMP/changed"
          if [ ! -s "$RUNNER_TEMP/changed" ]; then echo "No file changed"; exit 0; fi
          xargs -d '\n' struo query affected-tests < "$RUNNER_TEMP/changed" | tee "$RUNNER_TEMP/affected"
          if grep -qx 'affected tests: none' "$RUNNER_TEMP/affected"; then exit 0; fi
          xargs -d '\n' struo test < "$RUNNER_TEMP/changed"
      - name: Test everything
        if: github.event_name == 'push'
        run: struo test
```

The first step asks which tests are affected before it runs any, because `struo test` reports an error when there are none. `shell: bash` makes the step fail if Git can't compare the two commits. In the second step, write `struo test --all` if you needed it above.

Struo can only leave out a test if the target lists the files it reads in `srcs`, which every kind of target accepts. [Test selection](/guide/graph/test-selection) explains how it chooses. If what's left is still slow, [divide it between several jobs](/guide/graph/test-sharding).

## Let your project decide what runs

Everything above puts the rules in the CI service's own file. A [trigger](/guide/infrastructure/triggers) puts them in `struo.star` instead, where they follow a commit you approved, so a pull request can't skip its own tests by editing them.

Triggers are experimental, no CI service reads them by itself, and their runs don't use a shared cache. You copy one of the two examples below and look after it. Stay with the workflow above unless you need what triggers add.

## Run triggers from GitHub Actions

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

- Add the install step from the first example before each `Check Struo` step.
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

## Run triggers from Buildkite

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

You can check the generated steps before using them. In a clean checkout with the Buildkite variables set, run:

```sh
struo-buildkite-pipeline > /tmp/struo-pipeline.json
buildkite-agent pipeline upload --no-interpolation --dry-run --format json \
  /tmp/struo-pipeline.json
```

This checks only the format. Use a test pipeline to confirm that a failing test fails the build. Then require the result of the whole build before merging, so that a missing job blocks it too.

## Read next

Once CI fills a shared cache, [Remote execution](/guide/infrastructure/remote-execution) can move the slow work off the CI machine altogether. [Triggers](/guide/infrastructure/triggers) explains the events and how to try one on your computer.
