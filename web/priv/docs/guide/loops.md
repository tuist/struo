# Let Agents Change Code Under Your Rules

A loop lets an agent change your code while Struo decides what happens next.
You write the loop as a function in a `struo.star` file: an agent writes the
change, Struo builds and tests it, another agent reviews it, and the loop tries
again with the reasons until every check passes. Only then does it open a pull
request.

## Why a loop

Say issue 412 reports that the greeting drops the user's name. You ask an agent
to fix it. It edits two files and says it is done. Now you check its work by
hand: you run the tests, read the diff, ask another agent to review it, paste
the review back into the first agent, and run the tests again. Every round, you
decide what runs next, and every round reruns tests the fix could not affect.

A loop writes that routine down once:

- **The rules come from your file, never from the agent.** An agent can change
  code. It cannot skip a test, edit the loop, or decide that it is finished.
- **The agent works on its own copy.** Each change lands as a commit on the
  run's own branch. Your checkout and your main branch are untouched.
- **Tests reuse the cache.** A second round reruns only the tests the fix could
  reach and restores the rest, just like `struo test`.
- **A review counts only for the commit it read.** After the agent changes the
  code again, the loop asks for a fresh review.
- **Nothing leaves the repository without approval.** Merging needs a person's
  approval of the exact commit being merged.

## Write a loop

A loop is a Starlark function and a `loop` target that names it:

```python
# loops/struo.star
writer = amp(prompt = "prompts/write.md")
reviewer = claude(prompt = "prompts/review.md")

def fix_issue(inputs):
    feedback = None
    for attempt in range(4):
        edit("write", agent = writer, feedback = feedback)
        tests = test(["app/tests"])
        findings = review("review", agent = reviewer, target = "app/tests")
        if not (tests.ok and findings.ok):
            feedback = [tests, findings]
            continue

        open_pull_request(title = "Fix #%s" % inputs["issue"]["number"])
        decision = wait_for_approval()
        if decision.ok:
            return merge()
        feedback = decision
    fail("no attempt was accepted")

loop(
    name = "fix-issue",
    inputs = {"issue": "schemas/issue.json"},
    key = "issue.number",
    run = fix_issue,
)
```

Read it top to bottom:

1. `edit` asks an agent to change the code. Struo turns what it changed into a
   commit.
2. `test` and `review` check that commit. A check starts at once, and the
   function waits only when it reads a result, so both run at the same time.
3. Every result has `.ok`. When the tests fail or the review has findings,
   `continue` starts the next attempt, and `feedback` hands the agent the
   reasons. `range(4)` caps the attempts.
4. `open_pull_request` pushes the run's branch and opens a pull request.
5. `wait_for_approval` waits until a person approves the pull request or
   requests changes. Requested changes become the feedback of the next attempt.
6. `merge` merges, but only the commit the person approved.

`for`, `if`, `continue`, `return`, and `fail` are ordinary Starlark, so the file
shows everything a retry repeats. Starlark has no `while`, so every loop ends.

`amp(...)` and `claude(...)` describe how to start each agent: the program, its
prompt, and the model service it talks to. The prompt is a file next to the
loop. `inputs` names a JSON Schema for each input, and `key` picks the input
that names the run, so one issue is one run.

The [loop reference](/reference/prelude/loop) lists every attribute, and the
[loop helpers](/reference/modules/#loops) list every step.

### Follow what an agent answers

`ask_agent` returns data that matches a JSON Schema, as `.output`. The function
can branch on it and run steps for each item:

```python
def do_task(task, plan):
    feedback = None
    for attempt in range(3):
        edit("write-" + task["id"], agent = writer, sees = [plan], feedback = feedback)
        feedback = test(["app/tests"], name = "test-" + task["id"])
        if feedback.ok:
            return
    fail("task %s never passed its tests" % task["id"])

def build_feature(inputs):
    plan = ask_agent("plan", agent = planner, output = "schemas/plan.json")
    if plan.output["kind"] == "question":
        comment_on_issue(plan.output["answer"])
        return

    for task in plan.output["tasks"]:
        do_task(task, plan)

    open_pull_request(title = plan.output["title"])
    if not wait_for_approval().ok:
        fail("changes were requested")
    merge()
```

`do_task` is a plain function. Put it in its own `.star` file and several loops
can `load` it.

### Mistakes Struo catches

Struo refuses to open a pull request, comment, or merge while a check of the
latest commit has a result the function never read, because that is usually a
forgotten `if`. Pass `advisory = True` to a check that is for information only.
A merge always needs a person's approval of the exact commit.

### Keep files where they fit

A loop can live in any directory of the workspace, and one `struo.star` can
declare several. You call it by its directory and name, so the loop above is
`loops/fix-issue`. Prompts and schemas are paths from the loop's own directory.

## Run it

Start a run, or continue it, with `struo run` and the loop's inputs:

```sh
struo run loops/fix-issue --input issue=@issue.json
```

```text
loop loops/fix-issue (412) waiting: `approval` is pending
  latest 4be1c09d2a71e5f3c0b8d9a6e2f417c3b5d8a901  retries 1
  write                    changed
  test                     passed  41/43 from cache
  review                   passed
  open_pull_request        done
```

This run went back to `write` once, because the first fix failed a test. The
second round restored 41 of the 43 test actions from the cache. Run the same
command again after the person approves, and the loop merges.

A run stops whenever it has to wait, so you can close your terminal. It keeps
its state in the workspace. The next `struo run` evaluates the function again,
answers the steps that already ran from what the run recorded, and picks up
where it left off.

`ask_person` asks a yes or no question. The run shows the question and what it
`sees`, and you answer it, with a note when the answer needs a reason:

```python
feedback = None
for attempt in range(4):
    plan = ask_agent("plan", agent = planner, output = "schemas/plan.json", feedback = feedback)
    answer = ask_person("confirm", question = "Go ahead with this plan?", sees = [plan])
    if answer.ok:
        break
    feedback = answer
if not answer.ok:
    fail("no plan was confirmed")
```

```sh
struo loop answer loops/fix-issue confirm no --note "Keep the old API" --input issue=@issue.json
struo run loops/fix-issue --input issue=@issue.json
```

Each call to `ask_person` is a new question, so a new plan always asks again.
The second question of the step is `confirm:2`, and the waiting run says which
one it asks. An answer counts only for the question it names. To ask once, call
`ask_person` before the `for`.

`struo query loop-runs` lists runs and why each one stopped.

## Ask a person before agents start

Some agents should not start until someone agrees, such as one that sends your
code to a model service. Call `permission` before them:

```python
def fix_issue(inputs):
    permission("send-code-to-claude", by = "maintainers", agents = [writer])
    edit("write", agent = writer)
```

The run stops there and shows what the agents can reach: which services each one
talks to and which secrets it reads. The list comes from your file, never from
what an agent wrote. On your machine, a person grants it at a terminal:

```sh
struo loop grant loops/fix-issue send-code-to-claude --input issue=@issue.json
```

Each call asks once. Call `permission` before the `for` to ask for the whole run,
or inside it to ask before every attempt. Struo reads the grant again before each
agent it covers, so a person can take it back on a server.

## Run loops on a server

A server can run a loop for you, so a run keeps going after you close your
laptop and the team can follow it. With a server configured for your
workspace, publish the loops it may run from your main branch, then ask it for
a run:

```sh
struo loop activation --publish
struo loop start loops/fix-issue --at main --input issue=@issue.json
```

The server reads the loop's rules from what you published, never from the
commit it checks, so a change to a loop takes effect only once you publish it
again. It starts a worker that advances the run as `struo run` would, and the
run's page shows each step as it happens: what an agent changed, which tests
came from the cache, why a check sent the run back, and every secret a step
read. The server keeps what the run needs to continue, such as what agents
reported, but never receives prompts, diffs, or secret values.

On a server, only a person on the server can grant a `permission`, and
only people with the role the file names. When a run waits for an answer,
answer it there or from your terminal:

```sh
struo loop answer loops/fix-issue confirm yes --run <run>
struo loop continue <run>
```

Only one worker advances a run at a time. A worker that loses its hold on the
run, for example because the server moved the run to another machine, stops
before its next step and before pushing or opening anything.

Each worker signs in with a login that works only for its run, and only while
it holds the run. It keeps that login to itself, so builds and tests it runs
cannot read it, and the server refuses any other login for the run's state.
A build script that finds your own credentials on the worker still cannot
change a run, skip a grant, or take a run over.

## Shape a workflow around what can be trusted

Agents do not give the same answer twice, and builds and tests do. A loop keeps
the two apart, and the rest of this page follows from that. When you turn a
workflow into a loop, such as investigating an issue, fixing it, and checking
the fix, these rules decide where each part goes:

- **An agent is a step.** Use `edit`, `review`, or `ask_agent`. What an agent
  hands the rest of the loop is a commit or findings, never a cached result.
- **Check the agent's work with builds and tests.** `build`, `test`, and `lint`
  run the same cached actions as the commands of the same name, so the
  repeatable part of the workflow stays fast.
- **Let the function decide.** An agent reports what it found; the loop's file
  says what that means and what runs next.
- **Tie every judgment to a commit.** A review or an approval counts only for
  the commit it saw, so a new commit asks for a fresh one.
- **Ask before anything leaves the repository.** Pushing, opening a pull
  request, and merging are actions, and an action that changes something
  outside the repository needs a person's approval. Call `permission` before
  agents that send your code to a model service.

## What the cache keeps

Builds and tests in a loop are the same actions `struo test` runs. At a commit
a person made, they use the cache you already have, and share their results as
usual.

Commits an agent made are code no person has accepted yet, so their builds and
tests use a cache of the run's own. Nothing from it reaches your shared or
remote cache, and it is deleted when the run ends. The first round at an
agent's commit builds what it needs from scratch. Later rounds reuse it: when
the agent's second fix leaves a test's inputs unchanged, the test is restored,
not rerun.

A review is reused within a run only while the commit, the prompt, the model,
and everything the review read are the same. Each review is recorded as a
[review that knows what it covers](/docs/guide/memory/reviews), so you can tell
later whether it still applies.

## Agents never see secrets

An agent never sees your model credentials. Struo starts each agent in a
sandbox that can write only to its copy of the code, and routes its requests to
the model service through a proxy that adds the credential on the way out.
Where Struo cannot enforce the sandbox, the step does not run.

Struo looks up each credential the first way that works. For the built-in
agents, that is your Struo configuration on this machine, then an environment
variable such as `ANTHROPIC_API_KEY`. To read one from a password manager
instead, point it at a command in `~/.config/struo/config.toml`:

```toml
[secrets.anthropic]
command = ["op", "read", "op://Engineering/Anthropic/api-key"]
```

A team can name a shared secrets service once in the root `struo.toml`, and
loops ask it for secrets by reference:

```toml
[secret_providers.team-vault]
kind = "vault"
address = "https://vault.example.com"
```

```python
secret("deploy", source = secret_from_provider("team-vault", "ci/deploy#token"))
```

## Every access is recorded

Every time a step reads a secret or sends a request through its proxy, the run
records it, attributed to the step and the attempt. The record names the secret
and where it came from, or the host, method, path, and status of the request.
It never holds a secret's value, a request body, or a query string.

```sh
struo query loop-audit 019b3c5e-7d2a-7c41-9e0b-2f6a8d1c4e77 --step open_pull_request
```

That answers questions such as "which step read the forge token, and what did
it send?" after the run has ended.

## What loops do not do yet

- **Nothing starts a run for you.** A new issue does not start a run on its
  own yet; a person, a script, or a CI job runs `struo run` or
  `struo loop start`.
- **A server runs only what you published.** It starts runs at commits on the
  branch you published from, not at a pull request from someone else.
- **Builds on a worker are not sandboxed.** Builds and tests at a person's
  commit cannot touch the run, but they can use anything else the worker
  machine can reach, so give workers only what their builds need.
- **Agent steps run where the run does.** Builds and tests at an agent's
  commits run on that machine too, because no remote cache keeps their
  results apart yet.
- **One edit at a time.** Edits run one after another, never side by side.
- **Waits have no deadline.** A run waits for a person until someone answers.
- **A first round at an agent's commit starts cold.** It does not read your
  shared cache yet, only what the run built before.
- **A run does not follow your main branch.** It works from the commit it
  started at; start a new run to pick up later changes.
- **The loop cannot stop a merge elsewhere.** Someone can still merge the pull
  request on the forge directly; branch protection stays the forge's job.

## Loops written as a list of steps

Struo 4.1.0 introduced loops as a `steps` list with `require(...,
else_back_to = ...)`. Those loops keep working, and a run that is under way
continues after you upgrade. Write new loops as functions. To move one over:

| In a `steps` list | In a function |
| --- | --- |
| `require(passed("test"), clear("review"))` | `if tests.ok and findings.ok:` |
| `else_back_to = "write"` | `continue` in a `for` around the steps |
| Reasons sent back on their own | `feedback = [tests, findings]` |
| `max_retries = 3` | `for attempt in range(4):` |
| `require(approved(), no_requested_changes())` | `decision = wait_for_approval()` |
| `require(granted("send", by = "leads"))` | `permission("send", by = "leads", agents = [writer])` |
| `when = touches("auth/**")` | `if changed("auth/**"):` |
| `sees = ["plan"]` | `sees = [plan]` |
| `"Fix #{input:issue.number}"` | `"Fix #%s" % inputs["issue"]["number"]` |
| `on_failure = [...]` | Call the actions before `fail(...)` |

In a `steps` list, an answer to `ask_person` holds until something the step
`sees` changes; then the run asks again.

Changing the file starts a new run for each key, as any change to a loop does.
