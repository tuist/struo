_LOOP_STEP_KINDS = ["edit", "review", "ask_agent", "ask_person", "verb", "require", "action"]
_LOOP_STEP_CONDITIONS = ["passed", "failed", "clear", "answered"]
_LOOP_CONDITIONS = _LOOP_STEP_CONDITIONS + ["touches", "any_of", "observed", "granted"]
_LOOP_FINDINGS_KINDS = ["review", "ask_agent", "ask_person"]

def _loop_where(attribute, index, step):
    return attribute + "[" + str(index) + "] (`" + str(step.get("name")) + "`)"

def _loop_renamed(step, name):
    kind = step.get("step")
    if kind == "verb":
        return step.get("verb") + "(..., name = \"" + name + "\")"
    if kind in ("require", "action"):
        return (step.get("name") if kind == "action" else "require") + "(..., name = \"" + name + "\")"
    return kind + "(\"" + name + "\", ...)"

def _loop_check_shape(steps, attribute):
    for index, step in enumerate(steps):
        if type(step) != "dict" or step.get("step") not in _LOOP_STEP_KINDS or type(step.get("name")) != "string" or not step.get("name"):
            _diagnostic_fail(
                "loop_step_invalid",
                attribute,
                attribute + "[" + str(index) + "] is not a loop step: " + repr(step),
                "Build every step with a step helper, such as edit(\"write\", agent = amp(prompt = \"prompts/write.md\")), test(affected = True), or require(passed(\"test\"), else_back_to = \"write\")",
            )

def _loop_check_names(steps, on_failure):
    seen = {}
    for attribute, entries in (("steps", steps), ("on_failure", on_failure)):
        for index, step in enumerate(entries):
            name = step["name"]
            if name in seen:
                _diagnostic_fail(
                    "loop_step_name_duplicate",
                    attribute,
                    _loop_where(attribute, index, step) + " reuses the name of " + seen[name] + "; every step needs its own name",
                    "Give the later step its own name, such as " + _loop_renamed(step, name + "_2"),
                )
            seen[name] = _loop_where(attribute, index, step)

def _loop_leaves(condition):
    if type(condition) == "dict" and condition.get("condition") == "any_of":
        leaves = []
        for inner in condition.get("conditions") or []:
            leaves.extend(_loop_leaves(inner))
        return leaves
    return [condition]

# `limit` is the index of the first step the condition may not read.
def _loop_check_condition(steps, positions, attribute, where, limit, condition, context):
    for leaf in _loop_leaves(condition):
        if type(leaf) != "dict" or leaf.get("condition") not in _LOOP_CONDITIONS:
            _diagnostic_fail(
                "loop_condition_invalid",
                attribute,
                where + " has " + repr(leaf) + ", which is not a condition",
                "Use a condition helper, such as passed(\"test\"), clear(\"review\"), touches(\"src/**\"), or approved()",
            )
        kind = leaf["condition"]
        if kind == "granted" and (context != "require" or condition.get("condition") == "any_of"):
            _diagnostic_fail(
                "loop_granted_placement",
                attribute,
                where + " uses granted(\"" + str(leaf.get("name")) + "\") inside " + ("any_of" if context == "require" else context) + "; a grant guards the steps after a require",
                "Put require(granted(\"" + str(leaf.get("name")) + "\", by = \"" + str(leaf.get("by")) + "\")) right before the steps it should guard",
            )
        if kind not in _LOOP_STEP_CONDITIONS:
            continue
        target = leaf.get("step")
        call = kind + "(\"" + str(target) + "\")"
        if target not in positions:
            nearest = _nearest_names(str(target), [entry["name"] for entry in steps[:limit]])
            _diagnostic_fail(
                "loop_condition_unknown_step",
                attribute,
                where + " uses " + call + ", but the loop has no step `" + str(target) + "`",
                kind + "(\"" + nearest[0] + "\") (earlier steps: " + ", ".join(nearest) + ")" if nearest else "Add the step `" + str(target) + "` before " + where + ", or remove " + call,
            )
        position = positions[target]
        referenced = steps[position]
        if position >= limit:
            _diagnostic_fail(
                "loop_condition_step_not_before",
                attribute,
                where + " uses " + call + ", but `" + target + "` is steps[" + str(position) + "]; a condition reads only earlier steps",
                "Move " + _loop_renamed(referenced, target) + " before " + where + ", or name a step that comes before it",
            )
        if context == "when":
            for between in steps[position + 1:limit]:
                if between["step"] == "edit":
                    _diagnostic_fail(
                        "loop_when_crosses_edit",
                        attribute,
                        where + " has when = " + call + ", but edit `" + between["name"] + "` comes between them, so `" + target + "` would describe an older commit",
                        "Check again after edit(\"" + between["name"] + "\", ...) and use that step in when, or move " + where + " before edit(\"" + between["name"] + "\", ...)",
                    )
        if kind == "clear" and referenced["step"] not in _LOOP_FINDINGS_KINDS:
            _diagnostic_fail(
                "loop_clear_step_kind",
                attribute,
                where + " uses " + call + ", but `" + target + "` is a " + referenced["step"] + " step; clear reads the findings of a review, ask_agent, or ask_person step",
                "passed(\"" + target + "\")" if referenced["step"] == "verb" else "Use clear on a review step, such as clear(\"review\")",
            )
        if kind == "answered" and referenced["step"] != "ask_person":
            _diagnostic_fail(
                "loop_answered_step_kind",
                attribute,
                where + " uses " + call + ", but `" + target + "` is a " + referenced["step"] + " step; answered reads an ask_person step",
                "Use answered on an ask_person step, such as answered(\"confirm\") after ask_person(\"confirm\", question = \"...\")",
            )

# Checks `entries`, which are the loop's steps or its on_failure actions.
# On-failure actions run after every step, so they may read all of them.
def _loop_check_steps(entries, steps, positions, attribute):
    for index, step in enumerate(entries):
        kind = step["step"]
        where = _loop_where(attribute, index, step)
        limit = index if attribute == "steps" else len(steps)
        if kind == "edit" and (step.get("agent") == None) == (step.get("command") == None):
            _diagnostic_fail(
                "loop_edit_needs_agent_or_command",
                attribute,
                where + " needs exactly one of `agent` or `command`",
                "edit(\"" + step["name"] + "\", agent = amp(prompt = \"prompts/" + step["name"] + ".md\")) or edit(\"" + step["name"] + "\", command = [\"cargo\", \"update\"])",
            )
        for condition in step.get("when") or []:
            _loop_check_condition(steps, positions, attribute, where, limit, condition, "when" if attribute == "steps" else "on_failure")
        if kind == "require":
            for condition in step.get("conditions") or []:
                _loop_check_condition(steps, positions, attribute, where, limit, condition, "require")
            target = step.get("else_back_to")
            if target != None:
                earlier = [entry["name"] for entry in steps[:limit] if entry["step"] in ("edit", "ask_agent")]
                if target not in earlier:
                    _diagnostic_fail(
                        "loop_else_back_to_invalid",
                        attribute,
                        where + " sends the run back to `" + str(target) + "`, which is not an earlier edit or ask_agent step",
                        "require(..., else_back_to = \"" + earlier[-1] + "\")" if earlier else "Add edit(\"write\", agent = amp(prompt = \"prompts/write.md\")) before this require, or remove else_back_to",
                    )
        earlier = [entry["name"] for entry in steps[:limit]]
        for seen in step.get("sees") or []:
            if seen not in earlier:
                nearest = _nearest_names(seen, earlier)
                _diagnostic_fail(
                    "loop_sees_invalid",
                    attribute,
                    where + " sees `" + seen + "`, which is not an earlier step",
                    "sees = [\"" + nearest[0] + "\"] (earlier steps: " + ", ".join(nearest) + ")" if nearest else "Remove `" + seen + "` from sees",
                )

def _loop_check_grants(steps):
    seen = {}
    for index, step in enumerate(steps):
        if step["step"] != "require":
            continue
        for condition in step.get("conditions") or []:
            if type(condition) != "dict" or condition.get("condition") != "granted":
                continue
            name = condition["name"]
            if name in seen:
                _diagnostic_fail(
                    "loop_grant_name_duplicate",
                    "steps",
                    _loop_where("steps", index, step) + " asks for the grant `" + name + "`, which " + seen[name] + " already asks for; every grant needs its own name",
                    "granted(\"" + name + "_2\", by = \"" + condition["by"] + "\")",
                )
            seen[name] = _loop_where("steps", index, step)

def _loop_check_approvals(steps, on_failure):
    approved = False
    for index, step in enumerate(steps):
        if step["step"] == "require":
            for condition in step.get("conditions") or []:
                if type(condition) == "dict" and condition.get("condition") == "observed" and condition.get("approval") == True:
                    approved = True
        if step["step"] == "action" and (step.get("effect") or {}).get("merges") != True and not step.get("without_approval") and not approved:
            _diagnostic_fail(
                "loop_action_without_approval",
                "steps",
                _loop_where("steps", index, step) + " needs an approval of the commit it acts on, but no earlier require holds an observed approval",
                "Add require(approved(), else_back_to = \"write\") before " + step["name"] + "(...), or pass without_approval = True to action(...)",
            )
        if step["step"] == "action" and (step.get("effect") or {}).get("merges") == True and not approved:
            _diagnostic_fail(
                "loop_merge_without_approval",
                "steps",
                _loop_where("steps", index, step) + " merges, but no earlier require holds an observed approval",
                "Add require(approved(), no_requested_changes(), else_back_to = \"write\") before " + step["name"] + "(...)",
            )
    for index, step in enumerate(on_failure):
        if step["step"] != "action":
            _diagnostic_fail(
                "loop_on_failure_not_action",
                "on_failure",
                _loop_where("on_failure", index, step) + " is a " + step["step"] + " step; on_failure holds only actions",
                "Move " + _loop_renamed(step, step["name"]) + " into steps, and keep actions such as open_pull_request(...) in on_failure",
            )
        if (step.get("effect") or {}).get("merges") != True and not step.get("without_approval"):
            _diagnostic_fail(
                "loop_action_without_approval",
                "on_failure",
                _loop_where("on_failure", index, step) + " runs after the run failed, when no approval covers it",
                "Pass without_approval = True to " + step["name"] + "(...), or remove it from on_failure",
            )
        if (step.get("effect") or {}).get("merges") == True:
            _diagnostic_fail(
                "loop_merge_without_approval",
                "on_failure",
                _loop_where("on_failure", index, step) + " merges after the run failed, which no approval covers",
                "Remove " + step["name"] + "(...) from on_failure, and merge in steps after require(approved(), ...)",
            )

def _loop_impl(ctx):
    attrs = ctx["attr"]
    steps = attrs.get("steps") or []
    on_failure = attrs.get("on_failure") or []
    if attrs.get("run") and not steps:
        return {
            "label_id": ctx["label"]["id"],
            "target_kind": "loop",
            "run": attrs["run"],
        }
    if not steps:
        _diagnostic_fail(
            "loop_steps_empty",
            "steps",
            "A loop needs a function, or at least one step",
            "run = fix_issue, with def fix_issue(inputs): in the same struo.star",
        )
    _loop_check_shape(steps, "steps")
    _loop_check_shape(on_failure, "on_failure")
    _loop_check_names(steps, on_failure)
    positions = {step["name"]: index for index, step in enumerate(steps)}
    _loop_check_steps(steps, steps, positions, "steps")
    _loop_check_steps(on_failure, steps, positions, "on_failure")
    _loop_check_grants(steps)
    _loop_check_approvals(steps, on_failure)
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "loop",
        "steps": [step["name"] for step in steps],
    }

loop = target_kind(
    docs = "A loop: a Starlark function that combines builds, tests, commands, people, and agents, none of them required, and decides with `if`, `for`, and `fail` whether to try again or go on to actions such as opening a pull request. `struo run` starts or continues a run. Call the built-in steps inside the function, such as `build`, `test`, `edit`, `review`, `ask_person`, and a forge's actions.",
    attrs = [
        attr("inputs", "map<string, string>", default = "{}", docs = "Input name to a package-relative JSON Schema file, such as `{\"issue\": \"schemas/issue.json\"}`.", configurable = False),
        attr("key", "string", docs = "A dot path into the inputs that names the run, such as `issue.number`. Without it, a run is keyed by the current branch.", configurable = False),
        attr("run", "string", docs = "The function that runs the loop, written without parentheses, such as `run = fix_issue`. It takes one argument, the dict of the run's inputs. Only a `struo.star` can declare it.", configurable = False),
        attr("max_retries", "int", default = "3", docs = "For a `steps` loop, how many times `require` steps may send the run back, in total.", configurable = False),
        attr("base_branch", "string", docs = "The branch whose merge base with the run is the run's base. Defaults to the remote's default branch.", configurable = False),
        attr("steps", "list<any>", default = "[]", docs = "The earlier form of a loop, used instead of `run`: the steps in order, built with `edit`, `review`, `ask_agent`, `ask_person`, `build`, `test`, `lint`, `verb`, `require`, and actions.", configurable = False),
        attr("on_failure", "list<any>", default = "[]", docs = "For a `steps` loop, actions that run once when the run fails.", configurable = False),
        attr("protected_paths", "list<string>", default = "[]", docs = "Paths a commit made for an agent may not touch, beyond the loop's own files, the root manifest, and `.struo/`.", configurable = False),
    ],
    deps = [],
    providers = [],
    verbs = [verb("build", ["default"]), verb("run", ["default"])],
    examples = [
        example(
            "loop-fix-issue",
            name = "Fix an issue with an agent, tests, and a review",
            use_when = "Use this when an agent should change code until tests pass and a reviewer agent has no findings, then open and merge a pull request after a person approves it.",
        ),
    ],
    impl = _loop_impl,
)
