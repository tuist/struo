# `loop`

Change code with agents until checks pass, then act on the result.

## Description

A loop is a list of steps that reads as you would describe the work out loud:
an agent writes the change, Struo tests it, another agent reviews it, and the
loop goes back to the writer until everything passes. After that, actions such
as opening a pull request change something outside the repository.

`struo run` on a loop starts a run, or continues the run that the loop's `key`
names. Write the steps with the loop helpers every `struo.star` can call, such
as `edit`, `test`, `review`, `require`, and a forge's actions. The
[loop helpers](/reference/modules/#loops) section lists each one with its
arguments.

Every step has a name, unique in the loop. Agent and person steps take the
name first; verb steps default their name to the verb, so a second `test`
needs `name = ...`. A `require` without a name is named `require`, then
`require_2`, `require_3`, and so on, skipping names another step uses.

Analysis checks the steps and reports a structured diagnostic, with the
corrected call as its repair, when:

| Code | Problem |
| --- | --- |
| `loop_steps_empty` | `steps` is empty |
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

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `steps` | list | yes | | The steps in order |
| `inputs` | map&lt;string, string&gt; | no | `{}` | Input name to a package-relative JSON Schema file, such as `{"issue": "schemas/issue.json"}` |
| `key` | string | no | the current branch | A dot path into the inputs that names the run, such as `issue.number` |
| `max_retries` | int | no | `3` | How many times `require` steps may send the run back, in total |
| `base_branch` | string | no | the remote's default branch | The branch whose merge base with the run is the run's base |
| `on_failure` | list | no | `[]` | Actions that run once when the run fails |
| `protected_paths` | list&lt;string&gt; | no | `[]` | Paths a commit made for an agent may not touch, beyond the loop's own files, the root manifest, and `.struo/` |

No attribute is configurable.

## Providers and verbs

A loop emits no providers and declares no actions. It exposes `build`, which
checks the steps, and `run`, which `struo run` uses to start or continue a run.

## Example

```python
loop(
    name = "fix-issue",
    inputs = {"issue": "schemas/issue.json"},
    key = "issue.number",
    max_retries = 3,
    steps = [
        edit("write", agent = amp(prompt = "prompts/write.md")),
        test(["app/tests"]),
        review("review", agent = claude(prompt = "prompts/review.md"), target = "app/tests"),
        require(passed("test"), clear("review"), else_back_to = "write"),
        open_pull_request(title = "Fix #{input:issue.number}"),
        require(approved(), no_requested_changes(), else_back_to = "write"),
        merge(),
    ],
)
```

`test`, `review`, and nothing else run between `write` and the first
`require`, so they run in parallel. When the tests fail or the review has
findings, the run goes back to `write` with the reasons. Once a person
approves the pull request for the latest commit, `merge()` merges it.
