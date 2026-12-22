# Built-in steps for `loop` targets, available in every struo.star. Inside the
# function `loop(run = ...)` names, a step runs and returns its result. In a
# `steps` list, it returns the plain dict a `loop` target's attributes hold,
# without `None` fields, since manifest values have no null.

def _loop_list(value, what):
    if value == None:
        return []
    if type(value) == "tuple":
        return list(value)
    if type(value) != "list":
        fail(what + " takes a list, got " + type(value))
    return list(value)

def _loop_strings(value, what):
    if type(value) == "string":
        return [value]
    values = _loop_list(value, what)
    for item in values:
        if type(item) != "string":
            fail(what + " takes strings, got " + type(item))
    return values

def _loop_argv(value, what):
    if type(value) == "string":
        fail(what + " takes a list of arguments, such as [\"cargo\", \"update\"], not one string")
    return _loop_strings(value, what)

def _loop_conditions(value, what):
    if value == None:
        return []
    if type(value) == "dict":
        value = [value]
    conditions = _loop_list(value, what)
    for condition in conditions:
        if type(condition) != "dict" or "condition" not in condition:
            fail(what + " takes conditions such as passed(\"test\"), got " + repr(condition))
    return conditions

def _loop_targets(value, what):
    if type(value) in ("string", "dict"):
        value = [value]
    targets = _loop_list(value, what)
    for target in targets:
        if type(target) != "string" and not (type(target) == "dict" and type(target.get("input")) == "string"):
            fail(what + " takes target paths such as \"services/payments\" or input(\"name\"), got " + repr(target))
    return targets

def _loop_compact(fields):
    return {key: value for key, value in fields.items() if value != None}

# Runs `step` inside a loop function, and returns its dict in a `steps` list.
def _loop_step(step, when = None, sees = None, feedback = None, advisory = False):
    step = _loop_compact(step)
    if _struo_loop_running():
        if when != None:
            fail("`when` belongs to a `steps` list; inside a function, call " + step["name"] + " under an `if`")
        return _struo_loop_step(step, sees, feedback, advisory)
    if feedback != None or advisory:
        fail("`feedback` and `advisory` work only inside the function that loop(run = ...) names; in a `steps` list, require(...) sends reasons back")
    step["when"] = _loop_conditions(when, "when")
    if sees != None:
        step["sees"] = _loop_strings(sees, "sees")
    return step

# Fails inside a loop function, where a condition would be a value that is
# always true.
def _loop_steps_only(what, instead):
    if _struo_loop_running():
        fail(what + " belongs to a `steps` list; inside a function, " + instead)

def input(name):
    _loop_steps_only("input(\"" + str(name) + "\")", "read inputs[\"" + str(name) + "\"]")
    return {"input": name}

def edit(name, agent = None, command = None, candidates = 1, when = None, sees = [], feedback = None):
    if _struo_loop_running() and (agent == None) == (command == None):
        fail("edit(\"" + name + "\") needs exactly one of `agent` or `command`")
    return _loop_step({
        "step": "edit",
        "name": name,
        "agent": agent,
        "command": _loop_argv(command, "edit(command = ...)") if command != None else None,
        "candidates": candidates,
    }, when = when, sees = sees, feedback = feedback)

def review(name, agent, target = None, reuse = "run", when = None, sees = [], advisory = False):
    return _loop_step({
        "step": "review",
        "name": name,
        "agent": agent,
        "target": target,
        "reuse": reuse,
    }, when = when, sees = sees, advisory = advisory)

def ask_agent(name, agent, output, reuse = "run", when = None, sees = [], feedback = None):
    return _loop_step({
        "step": "ask_agent",
        "name": name,
        "agent": agent,
        "output": output,
        "reuse": reuse,
    }, when = when, sees = sees, feedback = feedback)

def ask_person(name, question, output = None, when = None, sees = []):
    if output != None:
        _loop_steps_only("ask_person(output = ...)", "a person answers yes or no with a note, which `.ok` and `.note` hold")
    return _loop_step({
        "step": "ask_person",
        "name": name,
        "question": question,
        "output": output,
    }, when = when, sees = sees)

def verb(verb, targets = [], name = None, affected = False, rerun = False, when = None, advisory = False):
    return _loop_step({
        "step": "verb",
        "name": name or verb,
        "verb": verb,
        "targets": _loop_targets(targets, verb + "(targets = ...)"),
        "affected": affected,
        "rerun": rerun,
    }, when = when, advisory = advisory)

def build(targets = [], affected = False, rerun = False, name = "build", when = None, advisory = False):
    return verb("build", targets, name = name, affected = affected, rerun = rerun, when = when, advisory = advisory)

def test(targets = [], affected = False, rerun = False, name = "test", when = None, advisory = False):
    return verb("test", targets, name = name, affected = affected, rerun = rerun, when = when, advisory = advisory)

def lint(targets = [], affected = False, rerun = False, name = "lint", when = None, advisory = False):
    return verb("lint", targets, name = name, affected = affected, rerun = rerun, when = when, advisory = advisory)

# Whether the change since the run's base touches paths matching `globs`.
def changed(*globs):
    return _struo_loop_changed(_loop_strings(list(globs), "changed(...)"))

# Waits until `observe` prints that the state holds or fails, as
# `observed(...)` does in a `steps` list.
def wait_for(name, observe, approval = False):
    return _struo_loop_step({
        "step": "require",
        "name": name,
        "conditions": [{"condition": "observed", "name": name, "observe": observe, "approval": approval}],
    }, None, None, False)

# Waits until a person with the role `by` lets the run use `agents`.
def permission(name, by, agents):
    agents = _loop_list([agents] if type(agents) == "dict" else agents, "permission(agents = ...)")
    if not agents:
        fail("permission(\"" + name + "\") needs the agents it covers, such as agents = [writer]")
    return _struo_loop_permission({
        "step": "require",
        "name": name,
        "conditions": [{"condition": "granted", "name": name, "by": by, "for_run": False}],
    }, agents)

# Without `name`, `loop(...)` names each require `require`, `require_2`, ...
# in order, skipping names another step already uses.
def require(*conditions, else_back_to = None, name = None):
    _loop_steps_only("require(...)", "read a result with `if tests.ok:`, send work back with `continue`, and stop with fail(\"why\")")
    return _loop_compact({
        "step": "require",
        "name": name,
        "conditions": _loop_conditions(list(conditions), "require(...)"),
        "else_back_to": else_back_to,
    })

def action(name, effect, without_approval = False, when = None, sees = []):
    return _loop_step({
        "step": "action",
        "name": name,
        "effect": effect,
        "without_approval": without_approval,
    }, when = when, sees = sees)

def effect(observe, apply, merges = False, push = False, protected_paths = []):
    return {
        "observe": observe,
        "apply": apply,
        "merges": merges,
        "push": push,
        "protected_paths": _loop_strings(protected_paths, "effect(protected_paths = ...)"),
    }

def command(argv, secrets = {}, timeout_seconds = 120, literals = {}):
    fields = {
        "argv": _loop_argv(argv, "command(argv = ...)"),
        "secrets": dict(secrets),
        "timeout_seconds": timeout_seconds,
    }
    if literals:
        fields["literals"] = dict(literals)
    return fields

def passed(step):
    _loop_steps_only("passed(\"" + str(step) + "\")", "keep the step's result and read its `.ok`")
    return {"condition": "passed", "step": step}

def failed(step):
    _loop_steps_only("failed(\"" + str(step) + "\")", "keep the step's result and read `not result.ok`")
    return {"condition": "failed", "step": step}

def clear(step, blocking = ["error", "warning"]):
    _loop_steps_only("clear(\"" + str(step) + "\")", "keep the review's result and read its `.ok`")
    return {"condition": "clear", "step": step, "blocking": _loop_strings(blocking, "clear(blocking = ...)")}

def touches(*globs):
    _loop_steps_only("touches(...)", "use changed(...)")
    return {"condition": "touches", "globs": _loop_strings(list(globs), "touches(...)")}

def answered(step):
    _loop_steps_only("answered(\"" + str(step) + "\")", "read the `.ok` of what ask_person returned")
    return {"condition": "answered", "step": step}

def any_of(*conditions):
    _loop_steps_only("any_of(...)", "use `or`")
    return {"condition": "any_of", "conditions": _loop_conditions(list(conditions), "any_of(...)")}

def observed(name, observe, approval = False):
    _loop_steps_only("observed(\"" + str(name) + "\")", "use wait_for(...) with the same arguments")
    return {"condition": "observed", "name": name, "observe": observe, "approval": approval}

def granted(name, by, for_run = False):
    _loop_steps_only("granted(\"" + str(name) + "\")", "use permission(name, by = ..., agents = [...])")
    if type(name) != "string" or not name:
        fail("granted(name = ...) must be a non-empty string")
    if type(by) != "string" or not by:
        fail("granted(by = ...) must name the role that may grant it, such as \"maintainers\"")
    return {"condition": "granted", "name": name, "by": by, "for_run": for_run == True}

def agent(harness, program, args, prompt, env = {}, model = None, pins_model = True, upstreams = [], allow = [], read_only = [], home_files = [], timeout_seconds = 3600, memory_mb = 2048):
    return _loop_compact({
        "harness": harness,
        "program": program,
        "args": _loop_argv(args, "agent(args = ...)"),
        "env": dict(env),
        "prompt": prompt,
        "model": model,
        "pins_model": pins_model,
        "upstreams": _loop_list(upstreams, "agent(upstreams = ...)"),
        "allow": _loop_strings(allow, "agent(allow = ...)"),
        "read_only": _loop_strings(read_only, "agent(read_only = ...)"),
        "home_files": _loop_strings(home_files, "agent(home_files = ...)"),
        "timeout_seconds": timeout_seconds,
        "memory_mb": memory_mb,
    })

def upstream(name, url, header, value, secret, methods, path_prefixes):
    return {
        "name": name,
        "url": url,
        "header": header,
        "value": value,
        "secret": secret,
        "methods": _loop_strings(methods, "upstream(methods = ...)"),
        "path_prefixes": _loop_strings(path_prefixes, "upstream(path_prefixes = ...)"),
    }

def secret_from_env(name):
    return {"kind": "env", "name": name}

def secret_from_command(argv, timeout_seconds = 30):
    if type(timeout_seconds) != "int" or timeout_seconds <= 0:
        fail("secret_from_command timeout_seconds must be positive")
    return {"kind": "command", "argv": _loop_argv(argv, "secret_from_command(argv = ...)"), "timeout_seconds": timeout_seconds}

def secret_from_file(path, json_path = None):
    return _loop_compact({"kind": "file", "path": path, "json_path": json_path})

def secret_from_user_config():
    return {"kind": "user_config"}

def secret_from_provider(provider, reference):
    return {"kind": "provider", "provider": provider, "reference": reference}

def secret(name, source = None, sources = None):
    if (source == None) == (sources == None):
        fail("secret `" + name + "` takes exactly one of `source` or `sources`")
    sources = [source] if source != None else _loop_list(sources, "secret(sources = ...)")
    if not sources:
        fail("secret `" + name + "` needs at least one source")
    for item in sources:
        if type(item) != "dict" or "kind" not in item:
            fail("expected a secret source such as secret_from_env(\"NAME\"), got " + repr(item))
    return {"name": name, "sources": sources}

def _loop_require_names(steps):
    used = {}
    for step in steps:
        if type(step) == "dict" and step.get("name"):
            used[step["name"]] = True
    candidates = ["require"] + ["require_" + str(index) for index in range(2, len(steps) + len(used) + 2)]
    named = []
    for step in steps:
        if type(step) == "dict" and step.get("step") == "require" and not step.get("name"):
            name = [candidate for candidate in candidates if not used.get(candidate)][0]
            used[name] = True
            step = dict(step)
            step["name"] = name
        named.append(step)
    return named

def loop(**fields):
    fields = dict(fields)
    if fields.get("run") != None:
        for field, instead in {
            "steps": "keep one of them",
            "max_retries": "bound the retries with `for attempt in range(4):`",
            "on_failure": "call the actions in the function before fail(...)",
        }.items():
            if fields.get(field) != None:
                fail("loop(run = ...) does not take `" + field + "`; " + instead)
        fields["run"] = _struo_loop_function(str(fields.get("name")), fields["run"])
        # The steps are unknown until the function runs, so every edit stays
        # off the paths a built-in forge protects.
        fields["protected_paths"] = _loop_strings(fields.get("protected_paths"), "loop(protected_paths = ...)") + _GITHUB_PROTECTED
    if type(fields.get("steps")) == "list":
        fields["steps"] = _loop_require_names(fields["steps"])
    _struo_target("loop", fields)
