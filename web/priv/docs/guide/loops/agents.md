# Agents in loops

A coding agent can write a fix, but it shouldn't be the one to decide that the fix is good. Ask it the same thing twice and you can get two different answers, and it may call its work done when the tests fail. In a loop, the agent proposes a change, your tests and other people judge it, and your function decides what happens next. The agent can't change those rules.

This page builds a [loop](/guide/loops) that takes an issue to a merged pull request. Each section gives you a loop that works by itself, so stop where it does what you need.

## Let an agent try until the tests pass

Start with what you would tell the agent, in `prompts/write.md`:

```md
Fix the issue in the task data.
Add a test that fails without the fix.
Address every reason from an earlier attempt.
```

The issue arrives as an input. Every input needs a [JSON Schema](https://json-schema.org/) that describes it, here in `schemas/issue.json`:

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

Struo checks the issue you pass against the schema before the run starts, so it refuses an issue without a body. A schema can't refer to other files or URLs.

Then write the loop in `struo.star`, with a test target of yours in place of `cart_tests`:

```starlark
writer = amp(prompt = "prompts/write.md")

def fix_issue(inputs):
    feedback = None
    for attempt in range(4):
        edit("write", agent = writer, feedback = feedback)
        tests = test(["cart_tests"])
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

`edit` gives the agent a copy of the code to work in, and turns what it changed into a commit on a branch of its own. Your checkout stays as it was. `test` checks that commit. If it fails, the next attempt gets the failures as `feedback`, and after four attempts the loop gives up.

`amp` starts [Amp](https://ampcode.com), and `claude` starts [Claude Code](https://code.claude.com). You can [describe another agent](/reference/modules/loops#agents) yourself.

## Start it for an issue

The agent needs an account with its model service. Set `AMP_API_KEY` for Amp or `ANTHROPIC_API_KEY` for Claude Code, or [read them from a password manager](/guide/security/secret-sources#per-machine-overrides) under the names `amp` and `anthropic`.

Commit the loop, its prompt and its schema. Then start it, here with issue 12 from GitHub:

```sh
struo run fix-issue \
  --input issue="$(gh issue view 12 --json number,title,body)"
```

Opening an issue doesn't start the loop by itself. Because of `key`, each issue gets a run of its own. [Loop runs](/guide/loops/runs) explains how to continue one and how to see them all.

## Add a second opinion

Tests only catch what somebody thought to test. Another agent can read the commit, with a prompt in `prompts/review.md`:

```md
Review the latest commit against the issue in the task data.
Report bugs, missing tests, and unrelated changes.
```

Add the reviewer, and go on only when it has no objections either:

```starlark
reviewer = claude(prompt = "prompts/review.md")

def fix_issue(inputs):
    feedback = None
    for attempt in range(4):
        edit("write", agent = writer, feedback = feedback)
        tests = test(["cart_tests"])
        findings = review("review", agent = reviewer, target = "cart_tests")
        if tests.ok and findings.ok:
            return
        feedback = [tests, findings]
    fail("no attempt was accepted")
```

`target` tells the reviewer which part of the project to look at. Without it, the reviewer looks at all of it. If you have an account with only one of the services, use `amp` or `claude` for both agents.

The review doesn't wait for the tests. Both start at once, and the function waits only when it reads `.ok`.

## Leave the merge to a person

A change can pass every check and still be one you don't want. Open a pull request, and let a person decide:

```starlark
def fix_issue(inputs):
    feedback = None
    for attempt in range(4):
        edit("write", agent = writer, feedback = feedback)
        tests = test(["cart_tests"])
        findings = review("review", agent = reviewer, target = "cart_tests")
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

This needs a repository on GitHub and the [GitHub CLI](https://cli.github.com), signed in with `gh auth login`. The command exits once the pull request is open. Run it again after somebody has reviewed it.

If they ask for changes, the text of their review goes to the agent for the next attempt. Comments on single lines don't, so the review itself has to say what matters. If they approve, `merge` merges the commit they approved and no other. People can still merge on GitHub directly, so keep your branch protection.

Struo refuses to open the pull request if your function never looked at a result. For a check that shouldn't block anything, pass `advisory = True`.

## Agree on a plan first

Some issues are too big for one attempt, and some turn out to be questions. `ask_agent` has an agent answer in a shape you describe in a schema, without changing any code. Your function can then act on the answer:

```starlark
planner = claude(prompt = "prompts/plan.md")

def build_feature(inputs):
    plan = ask_agent("plan", agent = planner, output = "schemas/plan.json")
    if plan.output["kind"] == "question":
        comment_on_issue(plan.output["answer"])
        return

    answer = ask_person("confirm", question = "Go ahead with this plan?", sees = [plan])
    if not answer.ok:
        fail("the plan was turned down: %s" % answer.note)

    for task in plan.output["tasks"]:
        do_task(task, plan)
```

`do_task` is a function you write, with an `edit` and a `test` like the ones above. Give the agent the plan with `edit(..., sees = [plan])`. After the tasks, open a pull request as before.

## Know what an agent can reach

An agent sends your code to its model service. If somebody should agree to that first, ask before the agents it covers:

```starlark
permission("send-code", by = "maintainers", agents = [writer, reviewer])
```

The run stops and lists the services those agents can reach and the secrets they use. A person allows it from a terminal, and then starts the loop again:

```sh
struo loop grant fix-issue send-code --input issue='{"number": 12}'
```

Whether you ask or not, an agent can write only to its own copy of the code, and it never sees your credentials. Struo adds them to its requests on the way out. If your computer can't isolate the agent like this, for example because its Linux kernel lacks Landlock, Struo stops the run and says so.

Struo also keeps the test results of an agent's commits away from the cache your team shares, because nobody has accepted that code yet. Later attempts in the same run can reuse them.

Every use of a credential is recorded. Take a run's ID from `struo query loop-runs` to see what each step used:

```sh
struo query loop-audit <run>
```

## Keep the prompts next to the loop

With a few prompts and schemas, a loop deserves a directory. Move the loop to `workflows/fix_issue.star`, and put the `loop` call in a function:

```starlark
# workflows/fix_issue.star
def loops():
    loop(
        name = "fix-issue",
        inputs = {"issue": "schemas/issue.json"},
        key = "issue.number",
        run = fix_issue,
    )
```

Then load it in `struo.star`:

```starlark
load("workflows/fix_issue.star", "loops")

directory("workflows", loops)
```

Paths now start from `workflows/`, so move `prompts/` and `schemas/` there too. The loop's name includes the directory: `struo run workflows/fix-issue`.

## Read next

- [Loop runs](/guide/loops/runs): continue a run, answer its questions, and see why it stopped.
- [Secret sources](/guide/security/secret-sources): keep the agents' keys in a password manager.
- [`loop`](/reference/prelude/loop): look up every setting, and how to protect files from agents.
