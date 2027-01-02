# `loop`

A `loop` runs a Starlark function that changes code with agents, checks the result with builds,
tests, and reviews, and acts on it, for example by opening a pull request. Declare one for each
kind of change you want to repeat. The [Loops](/guide/loops) guide starts with a small one, and [Agents in loops](/guide/loops/agents) builds the one below.

## Example

```starlark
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

`test` and `review` run in parallel, because the function waits only when it reads a result.
When either is not ok, the next attempt starts with the reasons. Once a person approves the pull
request for the latest commit, `merge()` merges it.

Print the complete starter, with its source files:

```sh
struo query example loop loop-fix-issue
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `run` | function | this or `steps` | | The function that runs the loop, without parentheses. Only a `struo.star` can declare it |
| `steps` | list | this or `run` | | The steps in order, for a loop written as a list |
| `inputs` | map&lt;string, string&gt; | no | `{}` | Input name to a package-relative JSON Schema file, such as `{"issue": "schemas/issue.json"}`. A run needs every input, and a value that doesn't match its schema stops it before it starts. A schema can't refer to other files or URLs |
| `key` | string | no | the current branch | A dot path into the inputs that names the run, such as `issue.number`. A run with a key [stays at the commit it started from](/guide/loops/runs#what-a-key-changes) |
| `max_retries` | int | no | `3` | Only with `steps`: how many times `require` steps may send the run back, in total |
| `base_branch` | string | no | the remote's default branch | The branch whose merge base with the run is the run's base |
| `on_failure` | list | no | `[]` | Only with `steps`: actions that run once when the run fails |
| `protected_paths` | list&lt;string&gt; | no | `[]` | Paths a commit made for an agent may not touch, beyond the loop's own files, the root manifest, and `.struo/`. With `run`, `.github/**` and every file the loop loads are always protected too |

No attribute is configurable.

## Providers and verbs

The target emits no providers.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
| `run` | `default` |

`build` checks the loop. `run` starts a run or continues one.

## How a run works

`struo run` on a loop starts a run, or continues the run that the loop's `key` names. The
function takes one argument, the dict of the run's inputs. It decides with `if`, `for`, and
`fail` what happens next. The [loop helpers](/reference/modules/loops) section lists each step
it can call.

When a stopped run continues, Struo evaluates the function again from the start and answers
every call it already made from the run's record. Calls therefore never repeat. `print` writes
to Struo's log.

A run passes when the function returns, and fails when it calls `fail(reason)`. It also fails
when the function

- returns while a check of the latest commit failed and nothing read its result;
- runs an action before it read the result of every check of the latest commit;
- merges without a person's approval of the latest commit;
- uses a helper that belongs to a `steps` list, such as `require`;
- makes more than 1,000 calls.

A run whose edits changed nothing ends as "nothing to change" when it would open a pull request.

## Loops written as `steps`

Loops may also list their steps in `steps`, the form Struo 4.1.0 introduced. Those loops keep
working. Write new ones as functions, as the [Loops](/guide/loops) guide does.

Every step in the list has a name, unique in the loop. Agent and person steps take the name
first; verb steps default their name to the verb, so a second `test` needs `name = ...`. A
`require` without a name is named `require`, then `require_2`, `require_3`, and so on, skipping
names another step uses.

Analysis checks the steps and reports a structured diagnostic, with the corrected call as its
repair, when:

| Code | Problem |
| --- | --- |
| `loop_steps_empty` | The loop has neither `run` nor any `steps` |
| `loop_step_invalid` | An entry of `steps` or `on_failure` is not a step |
| `loop_step_name_duplicate` | Two steps share a name |
| `loop_edit_needs_agent_or_command` | An `edit` sets neither or both of `agent` and `command` |
| `loop_else_back_to_invalid` | `else_back_to` names something other than an earlier `edit` or `ask_agent` |
| `loop_condition_invalid` | A `when` or `require` holds something that is not a condition |
| `loop_condition_unknown_step` | A condition names a step the loop does not have |
| `loop_condition_step_not_before` | A condition names a step that does not come before the step that reads it |
| `loop_when_crosses_edit` | A `when` names a step with an `edit` between it and the step, so its result would describe an older commit |
| `loop_clear_step_kind` | `clear` names a step other than a `review`, `ask_agent`, or `ask_person` |
| `loop_answered_step_kind` | `answered` names a step other than an `ask_person` |
| `loop_sees_invalid` | `sees` names a step that does not come earlier |
| `loop_on_failure_not_action` | `on_failure` holds a step that is not an action |
| `loop_action_without_approval` | An action needs an approval, because it neither merges nor sets `without_approval = True`, but no earlier `require` holds an observed approval, or it sits in `on_failure` |
| `loop_merge_without_approval` | An action that merges has no earlier `require` holding an observed approval, such as `approved()`, or sits in `on_failure` |

### Move a list of steps to a function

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

In a `steps` list, an answer to `ask_person` holds until something the step `sees` changes. In a
function, each call asks again.

Changing the file starts a new run for each key, as any change to a loop does.
