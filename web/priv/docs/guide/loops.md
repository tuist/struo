# Loops

If you need a teammate's approval after the tests pass, you can pause the work and resume without running those tests again. Write a loop to say which steps to run, when to repeat them, and where to stop for an answer.

You decide what must pass. Agent answers can differ between attempts, and a passing test does not grant permission to publish or merge a change.

::: cards
- reload [Draft a test-and-confirm loop](/reference/prelude/loop): Stop on failure and wait for a person to confirm on success.

  Read https://struo.run/docs-markdown/guide/loops for the exact steps and linked references. Draft the smallest test-and-confirm loop using an existing test target in this repository. Keep it local: no agent calls, credentials, pull requests, merges, or shared infrastructure changes.

  Inspect the test target for side effects and confirm its name with `struo query targets`. Validate the manifest and run only the chosen safe tests. Report the commands and test results, and show how the loop fails on unsuccessful tests and waits for a person's answer after successful tests. The loop runs committed code, so do not claim an uncommitted draft ran. Do not commit or push; leave the draft for my review and say which runtime behavior remains unverified.
:::

<!-- reference -->

## What a loop is

A loop is a function you write in a `struo.star` file. It calls steps, looks at
what they returned, and decides what to do next: try again, go on, ask someone, or
stop. There are five kinds of steps, and none of them is required:

- **Checks** build, test, and lint, the same way `struo build` and `struo test` do.
- **Commands** change code in a fixed way, such as updating a lockfile.
- **Agents** change code, review it, or answer a question.
- **People** answer questions, give permission, and approve.
- **Actions** reach outside the repository, such as opening a pull request.

A loop isn't the same as the [graph](/guide/graph/). The graph says what exists and
what depends on what, and Struo works out the order. A loop sets its own order and can
go back and try again. Its checks still use the graph, so each attempt reruns only
what the last change affects. That is why loops are part of Struo: the graph
already knows how to validate a change, whoever or whatever made it.

Agents need that most, because they have to
[close the loop](https://pepicrft.me/blog/the-automation-graph-agents-need) on their
own work. They also aren't deterministic: ask one the same thing twice and you can
get two different answers. So Struo never treats an answer as a finished result the
way it does with a build. Agents propose, checks and people judge, and your function
decides. An agent can't change those rules or declare itself done.

## What you can do with it

You combine the steps, so a loop can be as small or as long as the work needs:

- **Check and confirm.** The tests run, a person looks at the result, and the loop
  goes on only if they agree.
- **Update dependencies.** A command changes the versions, the tests run, and the loop
  opens a pull request. Add an agent if you want one to repair what broke.
- **Fix something until it passes.** An agent edits, the tests run, and the failures
  go back to the agent.
- **Review a change.** Agents read a commit while the tests run, without editing it.
- **Plan first, then build.** An agent splits the work into tasks, a person confirms
  the plan, and the loop goes through the tasks.

## Write your first loop

Start with tests and a person, then add agents until the loop takes an issue to a
merged pull request. Stop at whichever version does what you need.

You need a Git repository with a [`struo.star`](/guide/syntax) at its root and a test
target, called `app/tests` here. `struo query targets` lists yours. Add `.struo/` to
`.gitignore`. Only the last version, which opens a pull request, needs the repository
to be on GitHub.

### Run the tests and ask a person

The smallest loop goes through its steps once. Add this to `struo.star`:

```starlark
def check(inputs):
    tests = test(["app/tests"])
    if not tests.ok:
        fail("the tests do not pass")
    answer = ask_person(
        "confirm",
        question = "Ready to share?",
        sees = [tests],
    )
    if not answer.ok:
        fail("not ready: %s" % answer.note)

loop(name = "check", run = check)
```

Commit it and run it. It needs no account or API key:

```sh
struo run check
```

```text
loop check (main) waiting: waiting for an answer to `confirm`: Ready to share?
  test                     passed  0/1 from cache
```

The loop checks your latest commit and stops at the question. The full output also
shows the command that answers it. Answer, then run the loop again to continue:

```sh
struo loop answer check confirm yes
struo run check
```

### Let an agent try until the tests pass

An agent can make the change that the tests check. This version fixes an issue.

Tell the agent what to do in `prompts/write.md`:

```md
Fix the issue in the task data.
Add a test that fails without the fix.
Address every reason from an earlier attempt.
```

Describe what an issue looks like in `schemas/issue.json`:

```json
{
  "type": "object",
  "required": ["number", "title", "body"],
  "properties": {
    "number": { "type": "integer" },
    "title": { "type": "string" },
    "body": { "type": "string" }
  }
}
```

Then replace the loop with one that has an agent and the tests:

```starlark
writer = amp(prompt = "prompts/write.md")

def fix_issue(inputs):
    feedback = None
    for attempt in range(4):
        edit("write", agent = writer, feedback = feedback)
        tests = test(["app/tests"])
        if tests.ok:
            return
        feedback = tests
    fail("no attempt passed the tests")

loop(
    name = "fix-issue",
    inputs = {"issue": "schemas/issue.json"},
    key = "issue.number",
    run = fix_issue,
)
```

`edit` gives the agent its own copy of the code and turns what it changed into a
commit on a separate branch, so your checkout stays as it was. `test` checks that
commit. When the tests fail, `feedback` tells the agent why, and the `for` gives
it another attempt. After four, the loop gives up.

`inputs` checks each issue against the schema, and `key` gives each issue a run of
its own.

`amp` starts [Amp](https://ampcode.com), and `claude` starts
[Claude Code](https://code.claude.com). Use whichever you have.

### Add a second opinion

Tests only catch what somebody thought to test. Ask another agent to read the
commit, and send its findings back with the test failures. Its prompt goes in
`prompts/review.md`:

```md
Review the latest commit against the issue in the task data.
Report bugs, missing tests, and unrelated changes.
```

```starlark
reviewer = claude(prompt = "prompts/review.md")

def fix_issue(inputs):
    feedback = None
    for attempt in range(4):
        edit("write", agent = writer, feedback = feedback)
        tests = test(["app/tests"])
        findings = review("review", agent = reviewer, target = "app/tests")
        if tests.ok and findings.ok:
            return
        feedback = [tests, findings]
    fail("no attempt was accepted")
```

The tests and the review run at the same time, because the function waits only
when it reads `.ok`. Each new commit gets a new review.

### Leave the merge to a person

Passing every check doesn't mean the change should ship. Open a
pull request and wait for someone to decide:

```starlark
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
```

If the person requests changes, the text of their review becomes the feedback for
the next attempt. Comments on single lines don't reach the agent, so put what
matters in the review itself. `merge` accepts only the commit they approved. Someone can still merge
on GitHub directly, so keep your branch protection.

If you forget to look at a result, Struo refuses to open the pull request. For a
check that shouldn't block anything, pass `advisory = True`.

## Run the loop

The agents and the pull request need credentials. Set `AMP_API_KEY` for Amp and
`ANTHROPIC_API_KEY` for Claude Code, or read them from a
[password manager](/guide/security/secret-sources#per-machine-overrides) under the
names `amp` and `anthropic`. Opening a pull request uses the
[GitHub CLI](https://cli.github.com), so sign in with `gh auth login`.

Commit the loop and start a run for one of your issues, such as number 12:

```sh
struo run fix-issue \
  --input issue="$(gh issue view 12 --json number,title,body)"
```

`--input` takes a name and a value. The value can be text, a number, JSON, or a JSON
file, as in `issue=@issue.json`. For a loop that declares simple inputs, repeat the
option: `--input version=2.1 --input channel=beta`.

You start each run with this command, or from a script that calls it. A new issue
doesn't start one yet.

When the loop needs a person, the command prints what it is waiting for and
exits. Close your terminal if you like. Once the pull request has a review, run
the same command again, and the loop continues where it stopped.
`struo query loop-runs` shows every run and why it stopped.

To list your loops with what each one needs, run `struo query workflows`.

## Keep loops in a file of their own

A loop and its prompts can move out of `struo.star`. Put them in a directory, such as
`workflows/`, with the loop inside a function:

```starlark
# workflows/fix_issue.star
writer = amp(prompt = "prompts/write.md")

def fix_issue(inputs):
    ...

def loops():
    loop(
        name = "fix-issue",
        inputs = {"issue": "schemas/issue.json"},
        key = "issue.number",
        run = fix_issue,
    )
```

Then load it and say which directory it belongs to:

```starlark
# struo.star
load("workflows/fix_issue.star", "loops")

directory("workflows", loops)
```

Paths now start from `workflows/`, so move `prompts/` and `schemas/` there. You call a
loop by its directory and name, which makes this one `workflows/fix-issue`.

## Let an agent's answer change the path

Our first version of loops was a list of steps. When a check failed,
`else_back_to = "write"` sent the run back to the step with that name. It read
oddly, and it couldn't take another path when an issue turned out to be a
question, or repeat steps for each task in a plan. Each of those needed one more
special word. Starlark, the language of `struo.star`, already has `if` and `for`,
so we made a loop a function.

`ask_agent` returns data in a shape you define, and the function acts on it:

```starlark
planner = claude(prompt = "prompts/plan.md")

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

`do_task` is a function you write, with an `edit` and a `test` like the loop that
[fixes an issue](#let-an-agent-try-until-the-tests-pass). Pass it the plan with
`edit(..., sees = [plan])`. To use it in several loops, put it in its own `.star` file
and `load` it.

If you wrote a loop as a list of steps, it keeps working. The
[loop reference](/reference/prelude/loop#move-a-list-of-steps-to-a-function) shows
how to move it to a function.

## Ask a person along the way

The question from the first loop works anywhere in a longer one. Here a person agrees
to the plan before any agent starts on it:

```starlark
answer = ask_person(
    "confirm",
    question = "Go ahead with this plan?",
    sees = [plan],
)
if not answer.ok:
    fail("the plan was turned down: %s" % answer.note)
```

The run waits until someone answers. The issue number is enough to find it:

```sh
struo loop answer fix-issue confirm no \
  --note "Keep the old API" --input issue='{"number": 12}'
```

Agents send your code to a model service. If someone should agree to that first,
call `permission` before the agents it covers:

```starlark
permission("send-code", by = "maintainers", agents = [writer, reviewer])
```

The run stops and lists the services those agents can reach and the secrets they
use. A person allows it from a terminal:

```sh
struo loop grant fix-issue send-code --input issue='{"number": 12}'
```

After an answer or a permission, start the loop again with the same `struo run`
command.

## What an agent can reach

Nobody has accepted an agent's code when its tests first run, so its results
don't belong in the cache your team shares. Struo keeps them with the run. Later
attempts reuse them, so a second fix reruns only the tests it affects. The first
attempt can take longer, because it doesn't read your shared cache either.

An agent can write only to its own copy of the code, and it never sees your
credentials. Struo adds them to its requests to the model service. If your
computer can't isolate the agent this way, Struo stops the run and says so.

Every use of a credential is recorded. To see what each step of a run accessed,
take the run's ID from `struo query loop-runs`:

```sh
struo query loop-audit <run>
```

## Next steps

- [Loop reference](/reference/prelude/loop): every setting of a loop.
- [Loop steps](/reference/modules/#loops): every step a loop can call.
- [Reviews](/guide/memory/reviews): find out whether a review still applies after
  the code changes.
