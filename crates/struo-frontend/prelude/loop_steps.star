# Built-in constructors for `loop` targets, available in every struo.star.
# Each returns the plain dict a `loop` target's attributes hold, without
# `None` fields, since manifest values have no null.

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

def input(name):
    return {"input": name}

def edit(name, agent = None, command = None, candidates = 1, when = None, sees = []):
    return _loop_compact({
        "step": "edit",
        "name": name,
        "agent": agent,
        "command": _loop_argv(command, "edit(command = ...)") if command != None else None,
        "candidates": candidates,
        "when": _loop_conditions(when, "when"),
        "sees": _loop_strings(sees, "sees"),
    })

def review(name, agent, target = None, reuse = "run", when = None, sees = []):
    return _loop_compact({
        "step": "review",
        "name": name,
        "agent": agent,
        "target": target,
        "reuse": reuse,
        "when": _loop_conditions(when, "when"),
        "sees": _loop_strings(sees, "sees"),
    })

def ask_agent(name, agent, output, reuse = "run", when = None, sees = []):
    return {
        "step": "ask_agent",
        "name": name,
        "agent": agent,
        "output": output,
        "reuse": reuse,
        "when": _loop_conditions(when, "when"),
        "sees": _loop_strings(sees, "sees"),
    }

def ask_person(name, question, output = None, when = None, sees = []):
    return _loop_compact({
        "step": "ask_person",
        "name": name,
        "question": question,
        "output": output,
        "when": _loop_conditions(when, "when"),
        "sees": _loop_strings(sees, "sees"),
    })

def verb(verb, targets = [], name = None, affected = False, rerun = False, when = None):
    return {
        "step": "verb",
        "name": name or verb,
        "verb": verb,
        "targets": _loop_targets(targets, verb + "(targets = ...)"),
        "affected": affected,
        "rerun": rerun,
        "when": _loop_conditions(when, "when"),
    }

def build(targets = [], affected = False, rerun = False, name = "build", when = None):
    return verb("build", targets, name = name, affected = affected, rerun = rerun, when = when)

def test(targets = [], affected = False, rerun = False, name = "test", when = None):
    return verb("test", targets, name = name, affected = affected, rerun = rerun, when = when)

def lint(targets = [], affected = False, rerun = False, name = "lint", when = None):
    return verb("lint", targets, name = name, affected = affected, rerun = rerun, when = when)

# Without `name`, `loop(...)` names each require `require`, `require_2`, ...
# in order, skipping names another step already uses.
def require(*conditions, else_back_to = None, name = None):
    return _loop_compact({
        "step": "require",
        "name": name,
        "conditions": _loop_conditions(list(conditions), "require(...)"),
        "else_back_to": else_back_to,
    })

def action(name, effect, without_approval = False, when = None, sees = []):
    return {
        "step": "action",
        "name": name,
        "effect": effect,
        "without_approval": without_approval,
        "when": _loop_conditions(when, "when"),
        "sees": _loop_strings(sees, "sees"),
    }

def effect(observe, apply, merges = False, push = False, protected_paths = []):
    return {
        "observe": observe,
        "apply": apply,
        "merges": merges,
        "push": push,
        "protected_paths": _loop_strings(protected_paths, "effect(protected_paths = ...)"),
    }

def command(argv, secrets = {}, timeout_seconds = 120):
    return {
        "argv": _loop_argv(argv, "command(argv = ...)"),
        "secrets": dict(secrets),
        "timeout_seconds": timeout_seconds,
    }

def passed(step):
    return {"condition": "passed", "step": step}

def failed(step):
    return {"condition": "failed", "step": step}

def clear(step, blocking = ["error", "warning"]):
    return {"condition": "clear", "step": step, "blocking": _loop_strings(blocking, "clear(blocking = ...)")}

def touches(*globs):
    return {"condition": "touches", "globs": _loop_strings(list(globs), "touches(...)")}

def answered(step):
    return {"condition": "answered", "step": step}

def any_of(*conditions):
    return {"condition": "any_of", "conditions": _loop_conditions(list(conditions), "any_of(...)")}

def observed(name, observe, approval = False):
    return {"condition": "observed", "name": name, "observe": observe, "approval": approval}

def granted(name, by, for_run = False):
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
    if type(fields.get("steps")) == "list":
        fields["steps"] = _loop_require_names(fields["steps"])
    _struo_target("loop", fields)
