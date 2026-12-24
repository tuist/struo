# Turns a repository's GitHub Actions workflows into a Struo graph.
#
# The resolver reads `.github/workflows` and one event, keeps the workflows
# the event starts, and promises one target per job. A job is a session: one
# isolated machine whose steps are targets that run in order. After each step
# a deferred callback reads what it reported, evaluates the next step's
# condition and inputs, and declares it. Nothing here runs a command.

_WORK = "/home/runner/work"
_STEP_MEMORY = 3 * 1024 * 1024 * 1024
_SERVER = "http://struo.ghe.com:7788"

# Stands in for the job token. The hub that jobs talk to is read-only and
# ignores this value, so it opens nothing.
_TOKEN = "struo-no-credential"

# Events

def _filter_matches(pattern, text):
    # GitHub's filter patterns: `*` stays inside a path segment, `**` does
    # not, and `?` and `+` repeat the character before them.
    atoms = []
    skip = 0
    for index in range(len(pattern)):
        if index < skip:
            continue
        char = pattern[index]
        if char == "*":
            if pattern[index:index + 3] == "**/":
                atoms.append(["dirs", "", "1"])
                skip = index + 3
            elif pattern[index:index + 2] == "**":
                atoms.append(["any", "", "*"])
                skip = index + 2
            else:
                atoms.append(["segment", "", "*"])
        elif char in "?+" and atoms:
            atoms[-1][2] = char
        elif char == "[" and pattern.find("]", index) > 0:
            end = pattern.find("]", index)
            members = ""
            body = pattern[index + 1:end]
            for position in range(len(body)):
                if body[position] == "-" and position > 0 and position + 1 < len(body):
                    first, last = ord(body[position - 1]), ord(body[position + 1])
                    members += "".join([chr(code) for code in range(first, last + 1)])
                else:
                    members += body[position]
            atoms.append(["set", members, "1"])
            skip = end + 1
        elif char == "\\" and index + 1 < len(pattern):
            atoms.append(["set", pattern[index + 1], "1"])
            skip = index + 2
        else:
            atoms.append(["set", char, "1"])
    reachable = {0: True}
    for kind, members, count in atoms:
        following = {}
        for start in reachable:
            if kind == "dirs":
                following[start] = True
                for index in range(start, len(text)):
                    if text[index] == "/":
                        following[index + 1] = True
                continue
            if count in ["*", "?"]:
                following[start] = True
            for index in range(start, len(text)):
                if kind == "segment" and text[index] == "/" or kind == "set" and text[index] not in members:
                    break
                following[index + 1] = True
                if count in ["1", "?"]:
                    break
        reachable = following
    return len(text) in reachable

def _selected(patterns, text):
    chosen = False
    for pattern in patterns:
        if pattern.startswith("!"):
            if _filter_matches(pattern[1:], text):
                chosen = False
        elif _filter_matches(pattern, text):
            chosen = True
    return chosen

def _as_list(value):
    return [] if value == None else value if type(value) == "list" else [value]

# The forge's own event, built from the neutral one a service passes in.
def _github_event(event):
    repository = event["repository"]
    full_name = repository["owner"] + "/" + repository["name"]
    change = event.get("change") or {}
    payload = {"repository": {
        "name": repository["name"],
        "full_name": full_name,
        "owner": {"login": repository["owner"]},
        "default_branch": repository["default_branch"],
        "html_url": "https://github.com/" + full_name,
        "clone_url": "https://github.com/" + full_name + ".git",
        "fork": False,
        "private": False,
    }, "sender": {"login": "struo"}}
    name = {"vcs.ref_changed": "push", "vcs.change_proposed": "pull_request", "schedule": "schedule", "manual": "workflow_dispatch"}[event["event"]]
    ref = event["ref"]
    if name == "push":
        payload.update({"ref": ref, "after": event["revision"], "before": event.get("base") or "0" * 40, "head_commit": {"id": event["revision"], "message": event.get("message", "")}, "commits": [], "deleted": False, "forced": False})
    elif name == "pull_request":
        base_ref = ref.removeprefix("refs/heads/")
        payload.update({"action": change.get("action", "synchronize"), "number": change["number"], "pull_request": {
            "number": change["number"],
            "title": change.get("title", ""),
            "body": "",
            "draft": False,
            "merged": False,
            "labels": [],
            "user": {"login": "struo"},
            "base": {"ref": base_ref, "sha": event.get("base"), "repo": payload["repository"]},
            "head": {"ref": change["head_ref"], "sha": event["revision"], "repo": payload["repository"]},
        }})
        ref = "refs/pull/" + str(change["number"]) + "/merge"
    elif name == "workflow_dispatch":
        payload.update({"inputs": event.get("inputs") or {}, "ref": ref})
    short = ref.removeprefix("refs/heads/").removeprefix("refs/tags/").removeprefix("refs/pull/")
    return {
        "event_name": name,
        "event": payload,
        "ref": ref,
        "ref_name": short,
        "ref_type": "tag" if ref.startswith("refs/tags/") else "branch",
        "ref_protected": False,
        "base_ref": payload["pull_request"]["base"]["ref"] if name == "pull_request" else "",
        "head_ref": payload["pull_request"]["head"]["ref"] if name == "pull_request" else "",
        "sha": event["revision"],
        "repository": full_name,
        "repository_owner": repository["owner"],
        "actor": "struo",
        "triggering_actor": "struo",
        "run_id": event["run_id"],
        "run_number": "1",
        "run_attempt": "1",
        "server_url": _SERVER,
        "api_url": _SERVER + "/api/v3",
        "graphql_url": _SERVER + "/api/graphql",
        "token": _TOKEN,
        "workspace": _WORK + "/" + repository["name"] + "/" + repository["name"],
    }

# Why the workflow does not run for this event, or None when it does.
def _not_started(workflow, github, changed_paths):
    on = workflow.get("on")
    on = {name: None for name in _as_list(on)} if type(on) != "dict" else on
    name = github["event_name"]
    if name not in on:
        return "not started by " + name
    rules = on[name] or {}
    if name == "pull_request":
        types = _as_list(rules.get("types")) or ["opened", "synchronize", "reopened"]
        if github["event"]["action"] not in types:
            return "pull request action not listed"
    if name in ["push", "pull_request"]:
        tag = github["ref_type"] == "tag"
        subject = github["base_ref"] if name == "pull_request" else github["ref_name"]
        family = "tags" if tag else "branches"
        other = "branches" if tag else "tags"
        listed = rules.get(family)
        ignored = rules.get(family + "-ignore")
        if listed == None and ignored == None and (rules.get(other) != None or rules.get(other + "-ignore") != None):
            return "only " + other + " start it"
        if listed != None and not _selected(_as_list(listed), subject):
            return family + " filter"
        if ignored != None and _selected(_as_list(ignored), subject):
            return family + "-ignore filter"
        # Without the list of changed paths, run more rather than less.
        if changed_paths != None and not tag:
            if rules.get("paths") != None and not any([_selected(_as_list(rules["paths"]), path) for path in changed_paths]):
                return "paths filter"
            if rules.get("paths-ignore") != None and changed_paths and all([_selected(_as_list(rules["paths-ignore"]), path) for path in changed_paths]):
                return "paths-ignore filter"
    return None

# Loading

def _slug(text):
    return "".join([char if char.isalnum() or char in "_-" else "-" for char in text.elems()])

def _unsupported(job):
    if "uses" in job:
        return "calls a reusable workflow (" + job["uses"] + ")"
    if "environment" in job:
        return "deploys to an environment"
    return None

def _workflows_resolver(ctx):
    event = json_decode(ctx["files"][ctx["attr"]["event"]])
    github = _github_event(event)
    only = event.get("only") or []
    targets = []
    deferred = []
    roots = []
    report = []
    for path in sorted(ctx["files"]):
        if not path.startswith(".github/workflows/"):
            continue
        decoded = yaml_decode(ctx["files"][path], capture_errors = True)
        if decoded["error"] or type(decoded["value"]) != "dict":
            report.append({"workflow": path, "error": str(decoded["error"])})
            continue
        workflow = decoded["value"]
        reason = _not_started(workflow, github, event.get("changed_paths"))
        if not reason and only and path.split("/")[-1] not in only:
            reason = "not requested"
        if reason:
            report.append({"workflow": path, "skipped": reason})
            continue
        stem = _slug(path.split("/")[-1].rsplit(".", 1)[0])
        name = workflow.get("name") or path
        shared = {
            "github": github | {"workflow": name, "workflow_ref": github["repository"] + "/" + path + "@" + github["ref"], "workflow_sha": github["sha"]},
            "env": workflow.get("env") or {},
            "defaults": (workflow.get("defaults") or {}).get("run") or {},
            "prefix": stem,
            "partial": bool(event.get("partial")),
            "machines": event.get("machines") or [],
        }
        jobs = workflow["jobs"]
        for job_id, job in jobs.items():
            target = stem + "." + job_id
            needs = _as_list(job.get("needs"))
            deferred.append(defer_graph(
                key = target + ".start",
                after = ["./" + stem + "." + need for need in needs],
                implementation = "start_job",
                promises = {target: "pipeline_job"},
                args = shared | {"job_id": job_id, "job": job, "target": target, "needs": needs},
                read = {"./" + stem + "." + need: ["result.json"] for need in needs},
            ))
        targets.append({"name": stem, "kind": "pipeline_workflow", "deps": ["./" + stem + "." + job_id for job_id in jobs]})
        roots.append(stem)
        report.append({
            "workflow": path,
            "target": stem,
            "concurrency": workflow.get("concurrency"),
            "permissions": workflow.get("permissions"),
            "jobs": {job_id: {"needs": _as_list(job.get("needs")), "unsupported": _unsupported(job)} for job_id, job in jobs.items()},
        })
    targets.append({"name": "plan", "kind": "pipeline_plan", "attrs": {"report": json_encode(report)}})
    return {"targets": targets, "roots": roots + ["plan"], "deferred": deferred}

# Jobs

def _result_of(ctx, reference):
    return json_decode(ctx["inputs"][reference][0]["files"]["result.json"])

def _finished(target, result):
    return {"targets": [{"name": target, "kind": "pipeline_job", "attrs": {"result": json_encode(result)}}], "deferred": []}

def _matrix(strategy, env):
    matrix = interpolate_tree((strategy or {}).get("matrix"), env)
    if not matrix:
        return [{}]
    include = _as_list(matrix.get("include"))
    exclude = _as_list(matrix.get("exclude"))
    rows = [{}]
    axes = [axis for axis in matrix if axis not in ["include", "exclude"]]
    for axis in axes:
        rows = [row | {axis: value} for row in rows for value in _as_list(matrix[axis])]
    if not axes:
        rows = []
    rows = [row for row in rows if not any([all([key in row and row[key] == value for key, value in rule.items()]) for rule in exclude])]
    original = [dict(row) for row in rows]
    for extra in include:
        joined = False
        for index in range(len(original)):
            if all([key not in original[index] or original[index][key] == value for key, value in extra.items()]):
                rows[index].update(extra)
                joined = True
        if not joined or not original:
            rows.append(dict(extra))
    return rows

def start_job(ctx):
    args = ctx["args"]
    job = args["job"]
    needs = {}
    for reference in ctx["after"]:
        result = _result_of(ctx, reference)
        # Asked to, a job continues with the matrix rows that could run. The
        # workflow still ends as unsupported.
        if args["partial"] and result["result"] == "unsupported" and "success" in result.get("instances", []):
            result = result | {"result": "success"}
        needs[reference.split("/")[-1].removeprefix(args["prefix"] + ".")] = {"result": result["result"], "outputs": result["outputs"]}
    results = [need["result"] for need in needs.values()]
    status = "failure" if "failure" in results else "success" if all([result == "success" for result in results]) else "skipped"
    env = {"contexts": {"github": args["github"], "needs": needs, "vars": {}, "inputs": args["github"]["event"].get("inputs") or {}}, "status": status, "hashes": {}, "pending": []}
    if "unsupported" in results:
        return _finished(args["target"], {"result": "unsupported", "outputs": {}, "reason": "needs a job that this prototype cannot run"})
    if not condition(job.get("if"), env):
        return _finished(args["target"], {"result": "skipped", "outputs": {}, "reason": "condition"})
    if _unsupported(job):
        return _finished(args["target"], {"result": "unsupported", "outputs": {}, "reason": _unsupported(job)})
    rows = _matrix(job.get("strategy"), env)
    if len(rows) == 1:
        return _start_instance(args, needs, rows[0], args["target"], 0, 1)
    names = [args["target"] + "." + str(index) for index in range(len(rows))]
    expansion = {"targets": [], "deferred": [defer_graph(
        key = args["target"] + ".matrix",
        after = ["./" + name for name in names],
        implementation = "finish_matrix",
        promises = {args["target"]: "pipeline_job"},
        args = {"target": args["target"]},
        read = {"./" + name: ["result.json"] for name in names},
    )]}
    for index, row in enumerate(rows):
        started = _start_instance(args, needs, row, names[index], index, len(rows))
        expansion["targets"].extend(started["targets"])
        expansion["deferred"].extend(started["deferred"])
    return expansion

def finish_matrix(ctx):
    results = [_result_of(ctx, reference) for reference in ctx["after"]]
    outputs = {}
    for result in results:
        outputs.update({name: value for name, value in result["outputs"].items() if value})
    kinds = [result["result"] for result in results]
    overall = [kind for kind in ["failure", "unsupported", "success", "skipped"] if kind in kinds][0]
    return _finished(ctx["args"]["target"], {"result": overall, "outputs": outputs, "instances": kinds})

def _start_instance(args, needs, row, target, index, total):
    job = args["job"]
    state = {
        "github": args["github"] | {"job": args["job_id"]},
        "job": {key: job.get(key) for key in ["outputs", "container", "services"]},
        "defaults": args["defaults"] | ((job.get("defaults") or {}).get("run") or {}),
        "needs": needs,
        "matrix": row,
        "strategy": {"job-index": index, "job-total": total, "fail-fast": True, "max-parallel": total},
        "target": target,
        "session": _slug(args["github"]["run_id"] + "-" + target),
        "identity": type(job.get("permissions")) == "dict" and job["permissions"].get("id-token") == "write",
        "env": {},
        "path": [],
        "tools": "/opt/hostedtoolcache",
        "count": 0,
        "hashes": {},
        "actions": {},
        "scopes": {"job": {"steps": {}, "status": "success", "inputs": args["github"]["event"].get("inputs") or {}, "env": {}, "parent": None}},
        "queue": [{"kind": "step", "step": step, "scope": "job"} for step in job.get("steps") or []],
        "posts": [],
        "log": [],
        "waiting": None,
    }
    env = _context(state, "job", {})
    labels = _as_list(interpolate_tree(job.get("runs-on"), env))
    if not labels or type(labels[0]) != "string" or not any(["ubuntu" in label or label in args["machines"] for label in labels]):
        return _finished(target, {"result": "unsupported", "outputs": {}, "matrix": row, "reason": "needs the machine " + json_encode(labels)})
    # GitHub's machines and self-hosted ones keep installed tools apart, and
    # prebuilt tools find their own libraries only in the first location.
    state["tools"] = "/opt/hostedtoolcache" if any(["ubuntu" in label for label in labels]) else _WORK + "/_tool"
    state["release"] = "26.04" if "ubuntu-26.04" in labels else "24.04"
    state["env"] = {name: to_text(value) for name, value in interpolate_tree(args["env"], env).items()}
    env = _context(state, "job", {})
    state["env"].update({name: to_text(value) for name, value in interpolate_tree(job.get("env") or {}, env).items()})
    container = interpolate_tree(job.get("container"), env)
    services = interpolate_tree(job.get("services") or {}, env)
    container = {"image": container} if type(container) == "string" else container
    if container and not container.get("image"):
        container = None
    return _run(state, {"op": "start", "container": container, "services": {name: service for name, service in services.items() if service.get("image")}, "name": "Set up machine"}, {"kind": "started"})

def _context(state, scope_id, step_env, action = None):
    scope = state["scopes"][scope_id]
    env = state["env"] | scope["env"] | step_env
    github = state["github"] | {"action_path": scope.get("path") or "", "action_repository": scope.get("repository") or "", "action_ref": scope.get("ref") or "", "event_path": _WORK + "/_temp/_github_workflow/event.json"}
    return {
        "contexts": {
            "github": github,
            "env": env,
            "vars": {},
            "secrets": {"GITHUB_TOKEN": _TOKEN},
            "job": {"status": state["scopes"]["job"]["status"], "services": state.get("services") or {}, "container": {}},
            "runner": {"os": "Linux", "arch": "X64", "name": "struo", "temp": _WORK + "/_temp", "tool_cache": state["tools"], "environment": "self-hosted", "debug": ""},
            "matrix": state["matrix"],
            "strategy": state["strategy"],
            "needs": state["needs"],
            "inputs": scope["inputs"],
            "steps": scope["steps"],
        },
        "status": scope["status"],
        "hashes": state["hashes"],
        "pending": [],
    }

# Declares one step in the job's session and the callback that follows it.
def _run(state, operation, waiting):
    state["count"] += 1
    state["waiting"] = waiting
    step = state["target"] + ".s" + str(state["count"])
    spec = operation | {"session": state["session"], "run_id": state["github"]["run_id"], "workspace": state["github"]["workspace"], "tools": state["tools"], "release": state["release"], "identity": state["identity"]}
    if operation["op"] == "start":
        spec["event"] = state["github"]["event"]
    return {
        "targets": [{"name": step, "kind": "pipeline_step", "attrs": {"spec": json_encode(spec), "title": operation["name"]}}],
        "deferred": [defer_graph(
            key = step + ".then",
            after = ["./" + step],
            implementation = "continue_job",
            promises = {state["target"]: "pipeline_job"},
            args = {"state": json_encode(state)},
            read = {"./" + step: ["result.json"]},
        )],
    }

# NAME=value lines and NAME<<DELIMITER blocks.
def _assignments(text):
    values = {}
    name = None
    delimiter = None
    lines = []
    for line in text.replace("\r\n", "\n").split("\n"):
        if delimiter != None:
            if line == delimiter:
                values[name] = "\n".join(lines)
                delimiter = None
            else:
                lines.append(line)
            continue
        equals = line.find("=")
        heredoc = line.find("<<")
        if heredoc > 0 and (equals < 0 or heredoc < equals):
            name, delimiter = line[:heredoc], line[heredoc + 2:]
            lines = []
        elif equals > 0:
            values[line[:equals]] = line[equals + 1:]
    return values

def _record(state, item, outcome, outputs):
    scope = state["scopes"][item["scope"]]
    step = item.get("step") or {}
    tolerated = False
    if outcome == "failure" and step.get("continue-on-error"):
        tolerated = truthy(interpolate(step["continue-on-error"], _context(state, item["scope"], {})))
    conclusion = "success" if tolerated else outcome
    if step.get("id"):
        scope["steps"][step["id"]] = {"outcome": outcome, "conclusion": conclusion, "outputs": outputs}
    if conclusion == "failure":
        scope["status"] = "failure"
    state["log"].append({"step": _title(step, item), "outcome": outcome, "tolerated": tolerated})

def _title(step, item):
    if item.get("title"):
        return item["title"]
    return to_text(step.get("name") or step.get("uses") or to_text(step.get("run")).strip().split("\n")[0])[:120]

def continue_job(ctx):
    state = json_decode(ctx["args"]["state"])
    result = _result_of(ctx, ctx["after"][0])
    waiting = state["waiting"]
    kind = waiting["kind"]
    if kind == "ended":
        return _finished(state["target"], waiting["result"])
    if kind == "hashes":
        state["hashes"].update(result["hashes"])
    elif kind == "actions":
        state["actions"].update(result["actions"])
    elif kind == "started":
        state["services"] = result.get("services") or {}
        if result["exit"] != 0:
            state["scopes"]["job"]["status"] = "failure"
            state["log"].append({"step": "Set up machine", "outcome": "failure"})
    elif kind == "step":
        item = waiting["item"]
        files = result["files"]
        state["env"].update(_assignments(files["env"]))
        state["path"] = [entry for entry in reversed(files["path"].split("\n")) if entry.strip()] + state["path"]
        if waiting.get("post"):
            state["posts"][waiting["post"] - 1]["state"].update(_assignments(files["state"]))
        state["hashes"] = {}
        _record(state, item, "success" if result["exit"] == 0 else "failure", _assignments(files["output"]))
    return _advance(state)

def _advance(state):
    for _ in range(10000):
        if not state["queue"]:
            if state["posts"]:
                post = state["posts"].pop()
                state["queue"].append({"kind": "post", "post": post, "scope": "job", "title": "Post " + post["title"]})
                continue
            return _end(state)
        item = state["queue"][0]
        outcome = _begin(state, item)
        if outcome != None:
            return outcome
    fail(state["target"] + ": the job has too many steps")

def _end(state):
    env = _context(state, "job", {})
    outputs = {name: to_text(value) for name, value in interpolate_tree(state["job"].get("outputs") or {}, env).items()}
    result = {"result": state["scopes"]["job"]["status"], "outputs": outputs, "matrix": state["matrix"], "steps": state["log"]}
    return _run(state, {"op": "end", "name": "Release machine"}, {"kind": "ended", "result": result})

# Starts the item at the head of the queue. Returns an expansion when the
# session has work to do, or None when the item finished without any.
def _begin(state, item):
    if item["kind"] == "leave":
        state["queue"].pop(0)
        scope = state["scopes"][item["inner"]]
        env = _context(state, item["inner"], {})
        outputs = {name: to_text(interpolate(output.get("value"), env)) for name, output in (item["outputs"] or {}).items()}
        _record(state, item, scope["status"], outputs)
        return None
    if item["kind"] == "post":
        post = item["post"]
        env = _context(state, "job", {})
        if not condition(post["condition"], env):
            state["queue"].pop(0)
            return None
        return _hashes_or(state, env, lambda: _script(state, item, post["action"], post["script"], post["env"] | {"STATE_" + name: value for name, value in post["state"].items()}, None))
    step = item["step"]
    env = _context(state, item["scope"], {})
    step_env = {name: to_text(value) for name, value in interpolate_tree(step.get("env") or {}, env).items()}
    env = _context(state, item["scope"], step_env)
    if not condition(step.get("if"), env):
        if env["pending"]:
            return _hashes_or(state, env, None)
        state["queue"].pop(0)
        if step.get("id"):
            state["scopes"][item["scope"]]["steps"][step["id"]] = {"outcome": "skipped", "conclusion": "skipped", "outputs": {}}
        state["log"].append({"step": _title(step, item), "outcome": "skipped"})
        return None
    if "run" in step:
        script = to_text(interpolate(step["run"], env))
        shell = interpolate(step.get("shell") or state["defaults"].get("shell"), env)
        directory = interpolate(step.get("working-directory") or state["defaults"].get("working-directory"), env)
        timeout = interpolate(step.get("timeout-minutes"), env)
        return _hashes_or(state, env, lambda: _launch(state, item, {"op": "run", "script": script, "shell": shell, "directory": directory, "timeout": timeout}, step_env, None))
    return _uses(state, item, step, env, step_env)

def _hashes_or(state, env, start):
    if env["pending"]:
        return _run(state, {"op": "hash", "patterns": env["pending"], "name": "Hash files"}, {"kind": "hashes"})
    return start()

def _launch(state, item, operation, env, post):
    state["queue"].pop(0)
    scope = state["scopes"][item["scope"]]
    github = _context(state, item["scope"], {})["contexts"]["github"]
    variables = {"CI": "true", "GITHUB_ACTIONS": "true"}
    for name in ["workflow", "workflow_ref", "workflow_sha", "run_id", "run_number", "run_attempt", "actor", "triggering_actor", "repository", "repository_owner", "event_name", "event_path", "sha", "ref", "ref_name", "ref_type", "ref_protected", "base_ref", "head_ref", "server_url", "api_url", "graphql_url", "job", "workspace", "action_path", "action_repository", "action_ref"]:
        variables["GITHUB_" + name.upper()] = to_text(github[name])
    variables["GITHUB_ACTION"] = "__" + str(state["count"])
    merged = variables | state["env"] | scope["env"] | env
    return _run(state, operation | {"env": merged, "path": state["path"], "name": _title(item.get("step") or {}, item)}, {"kind": "step", "item": item, "post": post})

def _script(state, item, action, script, env, post):
    return _launch(state, item, {"op": "node", "script": action["path"] + "/" + script}, env, post)

# `$/` and `./` name files of this repository. GitHub reads the first from the
# workflow's commit and the second from the workspace; both are read from the
# checked-out commit here.
def _local_action(state, uses):
    directory = uses.split("/", 1)[1].rstrip("/")
    for name in ["action.yml", "action.yaml"]:
        path = workspace_root() + "/" + directory + "/" + name
        if host_file_exists(path):
            return {"path": state["github"]["workspace"] + "/" + directory, "metadata": host_file_read(path), "repository": state["github"]["repository"], "ref": state["github"]["ref"], "local": True}
    fail("the action `" + uses + "` does not exist in this repository")

def _uses(state, item, step, env, step_env):
    uses = step["uses"]
    given = {name.lower(): to_text(value) for name, value in interpolate_tree(step.get("with") or {}, env).items()}
    if uses.startswith("docker://"):
        return _hashes_or(state, env, lambda: _launch(state, item, {"op": "docker", "image": uses.removeprefix("docker://"), "args": given.get("args"), "entrypoint": given.get("entrypoint")}, step_env | _inputs_env(given), None))
    if uses.startswith("./") or uses.startswith("$/"):
        action = _local_action(state, uses)
    elif uses in state["actions"]:
        action = state["actions"][uses]
    else:
        # Fetch everything the job names at once, as a runner does.
        wanted = [uses]
        for queued in state["queue"]:
            other = (queued.get("step") or {}).get("uses") or ""
            if other and "@" in other and not other.startswith("docker://") and other not in wanted and other not in state["actions"]:
                wanted.append(other)
        return _run(state, {"op": "actions", "references": wanted, "name": "Get actions"}, {"kind": "actions"})
    if action.get("error"):
        state["queue"].pop(0)
        _record(state, item | {"title": _title(step, item) + ": " + action["error"]}, "failure", {})
        return None
    metadata = yaml_decode(action["metadata"])
    runs = metadata["runs"]
    inputs = {}
    for name, declared in (metadata.get("inputs") or {}).items():
        default = (declared or {}).get("default")
        inputs[name.lower()] = given[name.lower()] if name.lower() in given else to_text(interpolate(default, env))
    inputs = inputs | given
    using = to_text(runs["using"]).lower()
    if env["pending"]:
        return _hashes_or(state, env, None)
    if using == "composite":
        state["queue"].pop(0)
        inner = "c" + str(state["count"]) + "-" + str(len(state["scopes"]))
        state["scopes"][inner] = {"steps": {}, "status": "success", "inputs": inputs, "env": state["scopes"][item["scope"]]["env"] | step_env, "path": action["path"], "repository": action["repository"], "ref": action["ref"], "parent": item["scope"]}
        state["queue"] = [{"kind": "step", "step": nested, "scope": inner} for nested in runs["steps"]] + [{"kind": "leave", "inner": inner, "scope": item["scope"], "step": step, "outputs": metadata.get("outputs")}] + state["queue"]
        return None
    variables = step_env | _inputs_env(inputs) | {"GITHUB_ACTION_REPOSITORY": action["repository"], "GITHUB_ACTION_REF": action["ref"]}
    if using.startswith("node"):
        post = None
        if runs.get("post"):
            state["posts"].append({"action": {"path": action["path"]}, "script": runs["post"], "condition": runs.get("post-if") or "always()", "env": variables, "state": {}, "title": _title(step, item)})
            post = len(state["posts"])
        return _script(state, item, action, runs["main"], variables, post)
    if using == "docker":
        inner = _context(state, item["scope"], step_env)
        inner["contexts"]["inputs"] = inputs
        arguments = [to_text(argument) for argument in interpolate_tree(runs.get("args") or [], inner)]
        variables.update({name: to_text(value) for name, value in interpolate_tree(runs.get("env") or {}, inner).items()})
        image = runs["image"]
        operation = {"op": "docker", "arguments": arguments, "entrypoint": runs.get("entrypoint")}
        operation.update({"image": image.removeprefix("docker://")} if image.startswith("docker://") else {"build": action["path"], "dockerfile": image})
        return _launch(state, item, operation, variables, None)
    fail("the action `" + uses + "` runs with `" + using + "`, which is not supported")

def _inputs_env(inputs):
    return {"INPUT_" + name.replace(" ", "_").upper(): value for name, value in inputs.items()}

# Target kinds

def _step_impl(ctx):
    spec = declare_output("spec.json")
    result = declare_output("result.json")
    write_path(spec, ctx["attr"]["spec"])
    run_action(
        argv = [host_which("node"), workspace_root() + "/.struo-pipelines/runner.mjs", spec, result],
        inputs = [spec],
        outputs = [result],
        identifier = ctx["label"]["name"],
        display_name = ctx["attr"]["title"],
        env = {"PATH": "/usr/local/bin:/usr/bin:/bin"},
        cacheable = False,
        # Waiting for a machine must not hold what running jobs need.
        resources = {"cpu_slots": 1, "memory_bytes": 16 * 1024 * 1024} if ".s1" == ctx["label"]["name"][-3:] else {"cpu_slots": 1, "memory_bytes": _STEP_MEMORY},
    )
    return {"label_id": ctx["label"]["id"], "result": result}

def _job_impl(ctx):
    result = declare_output("result.json")
    write_path(result, ctx["attr"]["result"])
    return {"label_id": ctx["label"]["id"], "result": result}

def _workflow_impl(ctx):
    results = [dep["result"] for dep in ctx["deps"]]
    summary = declare_output("summary.json")
    run_action(
        argv = [host_which("node"), workspace_root() + "/.struo-pipelines/runner.mjs", "--conclude", summary] + results,
        inputs = results,
        outputs = [summary],
        identifier = ctx["label"]["name"],
        display_name = "Conclude " + ctx["label"]["name"],
        env = {"PATH": "/usr/local/bin:/usr/bin:/bin"},
        cacheable = False,
    )
    return {"label_id": ctx["label"]["id"], "summary": summary}

def _plan_impl(ctx):
    out = declare_output("plan.json")
    write_path(out, ctx["attr"]["report"])
    return {"label_id": ctx["label"]["id"], "plan": out}

github_workflows = target_kind(
    docs = "The workflows of this repository that one event starts.",
    attrs = [attr("event", "string", required = True, configurable = False), attr("resolver_inputs", "list<string>", configurable = False)],
    deps = [dep("deps", [])],
    verbs = [verb("build", ["default"])],
    resolver = _workflows_resolver,
    impl = lambda ctx: {"label_id": ctx["label"]["id"]},
)

pipeline_plan = target_kind(
    docs = "Which workflows an event starts, and why the others do not.",
    attrs = [attr("report", "string", required = True, configurable = False)],
    providers = ["plan"],
    verbs = [verb("build", ["default"])],
    impl = _plan_impl,
)

pipeline_step = target_kind(
    docs = "One command in a job's session. Never cached: it changes the session.",
    attrs = [attr("spec", "string", required = True, configurable = False), attr("title", "string", configurable = False)],
    providers = ["result"],
    verbs = [verb("build", ["default"])],
    impl = _step_impl,
)

pipeline_job = target_kind(
    docs = "The result of a job: its conclusion and outputs.",
    attrs = [attr("result", "string", required = True, configurable = False)],
    providers = ["result"],
    verbs = [verb("build", ["default"])],
    impl = _job_impl,
)

pipeline_workflow = target_kind(
    docs = "Fails when one of the workflow's jobs failed.",
    deps = [dep("deps", ["result"])],
    providers = ["summary"],
    verbs = [verb("build", ["default"])],
    impl = _workflow_impl,
)
