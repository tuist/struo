# Runs the jobs of a workflow. A job is one machine whose steps are targets
# that run in order. After each step a deferred callback reads what it
# reported, evaluates the next step's condition and inputs, and declares it.

_GITHUB_IMAGES = {
    "20.04": "catthehacker/ubuntu:act-20.04",
    "22.04": "catthehacker/ubuntu:act-22.04",
    "24.04": "catthehacker/ubuntu:act-24.04",
    "26.04": "catthehacker/ubuntu:act-26.04",
}
_GITHUB_LATEST = "24.04"

# The size of GitHub's own Linux machines. A smaller computer gives less.
_GITHUB_MACHINE = {"cpu_slots": 4, "memory_bytes": 16 * 1024 * 1024 * 1024}
_GITHUB_DISK_MIB = 40 * 1024

_GITHUB_NODE = "24.24.0"
_GITHUB_NODE_SHA256 = {
    "arm64": "b6f6681e3560e4d61ffbcd6686e25640624276f4b6b28015647bbeee0fb9a5a8",
    "x64": "dde10a3a9dc4b3a942ecd0aef322dd9ed3ad869eebe7988cfba8101efd6ea937",
}

_GITHUB_ENVIRONMENT = ["workflow", "workflow_ref", "workflow_sha", "run_id", "run_number", "run_attempt", "retention_days", "actor", "triggering_actor", "repository", "repository_owner", "event_name", "event_path", "sha", "ref", "ref_name", "ref_type", "ref_protected", "base_ref", "head_ref", "server_url", "api_url", "graphql_url", "job", "workspace", "action_path", "action_repository", "action_ref"]

# Operations that are not steps of the workflow. The job ends if one fails.
_GITHUB_PREPARATIONS = {"started": "Set up machine", "services": "Start services", "unpacked": "Get actions"}

# What a job asks for that Struo cannot do yet, or None.
def _github_unsupported(job):
    if "uses" in job:
        return "it calls the reusable workflow `" + str(job["uses"]) + "`"
    if job.get("environment"):
        return "it deploys to an environment"
    if job.get("services") and job.get("container"):
        return "it runs in a container and starts service containers"
    if not job.get("steps"):
        return "it has no steps"
    return None

def _github_job_start(name, target, workflow_name, path, workflow, github, images):
    job = workflow["jobs"][name]
    needs = _unique(_github_values(job.get("needs")))
    prefix = "./" + workflow_name + "."
    return defer_graph(
        key = target + ".start",
        after = [prefix + need for need in needs],
        implementation = "github_job_started",
        promises = {target: "github_job"},
        args = {
            "github": github | {
                "workflow": _github_text(workflow.get("name")) or path,
                "workflow_ref": github["repository"] + "/" + path + "@" + github["ref"],
                "workflow_sha": github["sha"],
            },
            "env": workflow.get("env") or {},
            "defaults": (workflow.get("defaults") or {}).get("run") or {},
            "path": path,
            "job_id": name,
            "job": job,
            "target": target,
            "needs": needs,
            "images": images,
        },
        read = {prefix + need: ["result.json"] for need in needs},
    )

def _github_read(ctx, reference, name):
    for output in ctx["inputs"][reference]:
        if name in output["files"]:
            return output["files"][name]
    fail(reference + " did not write " + name)

def _github_result(ctx, reference):
    return json_decode(_github_read(ctx, reference, "result.json"))

# The job's own target. Its dependencies carry the artifacts that jobs after
# this one may download.
def _github_finished(args, result, deps):
    return {
        "targets": [{
            "name": args["target"],
            "kind": "github_job",
            "deps": deps,
            "srcs": [args["path"]],
            "attrs": {
                "title": _github_text(args["job"].get("name")),
                "runs_on": _github_runner_labels(args["job"]),
                "uses": _github_text(args["job"].get("uses")),
                "result": json_encode(result),
            },
        }],
        "deferred": [],
    }

def _github_matrix(strategy, env):
    matrix = _github_interpolate_tree((strategy or {}).get("matrix"), env)
    if not matrix:
        return [{}]
    include = _github_values(matrix.get("include"))
    exclude = _github_values(matrix.get("exclude"))
    axes = [axis for axis in matrix if axis not in ["include", "exclude"]]
    rows = [{}] if axes else []
    for axis in axes:
        rows = [row | {axis: value} for row in rows for value in _github_values(matrix[axis])]
    rows = [row for row in rows if not any([all([key in row and row[key] == value for key, value in rule.items()]) for rule in exclude])]
    # An entry of `include` extends the rows it does not contradict, and is a
    # row of its own when there is none.
    original = [dict(row) for row in rows]
    for extra in include:
        joined = False
        for index in range(len(original)):
            if all([key not in original[index] or original[index][key] == value for key, value in extra.items()]):
                rows[index].update(extra)
                joined = True
        if not joined:
            rows.append(dict(extra))
    return rows

def github_job_started(ctx):
    args = ctx["args"]
    job = args["job"]
    needs = {}
    failed = []
    for reference in ctx["after"]:
        result = _github_result(ctx, reference)
        needs[result["job"]] = {"result": result["result"], "outputs": result["outputs"]}
        if result["result"] == "failure":
            failed.append({"job": result["job"], "steps": result.get("steps") or []})
        elif result["result"] == "skipped":
            failed.extend([job for job in result["failed"] if job not in failed])
    results = [need["result"] for need in needs.values()]
    base = {"job": args["job_id"], "outputs": {}}
    after = ctx["after"]
    blocked = [name for name, need in needs.items() if need["result"] == "unsupported"]
    if blocked:
        return _github_finished(args, base | {"result": "unsupported", "reason": "it needs `" + blocked[0] + "`, which cannot run"}, after)
    status = "failure" if failed else "success" if all([result == "success" for result in results]) else "skipped"
    env = {
        "contexts": {"github": args["github"], "needs": needs, "vars": {}, "inputs": args["github"]["event"].get("inputs") or {}},
        "status": status,
        "hashes": {},
        "pending": [],
    }
    # Nothing below may read as a pass when an earlier job's failure caused it.
    skipped = base | {"result": "skipped", "failed": failed}
    if not _github_condition(job.get("if"), env):
        return _github_finished(args, skipped, after)
    reason = _github_unsupported(job)
    if reason:
        return _github_finished(args, base | {"result": "unsupported", "reason": reason}, after)
    rows = _github_matrix(job.get("strategy"), env)
    if not rows:
        return _github_finished(args, skipped, after)
    names = [args["target"] + "." + str(index + 1) for index in range(len(rows))]
    expansion = {"targets": [], "deferred": [defer_graph(
        key = args["target"] + ".finish",
        after = ["./" + name for name in names],
        implementation = "github_job_finished",
        promises = {args["target"]: "github_job"},
        args = {key: args[key] for key in ["target", "path", "job", "job_id"]},
        read = {"./" + name: ["result.json"] for name in names},
    )]}
    for index, row in enumerate(rows):
        started = _github_instance(args, needs, after, row, names[index], index, len(rows))
        expansion["targets"].extend(started["targets"])
        expansion["deferred"].extend(started["deferred"])
    return expansion

# Joins the rows of a job's matrix. Most jobs have one.
def github_job_finished(ctx):
    results = [_github_result(ctx, reference) for reference in ctx["after"]]
    outputs = {}
    for result in results:
        outputs.update({name: value for name, value in result["outputs"].items() if value or name not in outputs})
    kinds = [result["result"] for result in results]
    overall = [kind for kind in ["failure", "unsupported", "success"] if kind in kinds][0]
    joined = {"job": ctx["args"]["job_id"], "result": overall, "outputs": outputs, "steps": [step for result in results for step in result.get("steps") or []]}
    reasons = [result["reason"] for result in results if result.get("reason")]
    if reasons:
        joined["reason"] = reasons[0]
    return _github_finished(ctx["args"], joined, ctx["after"])

def _github_instance_done(state, result, deps):
    return {"targets": [{
        "name": state["target"],
        "kind": "github_job_instance",
        "deps": deps,
        "attrs": {"title": state["title"], "result": json_encode(result)},
    }], "deferred": []}

def _github_instance(args, needs, after, row, target, index, total):
    job = args["job"]
    title = _github_text(job.get("name")) if "${{" not in _github_text(job.get("name")) else ""
    state = {
        "github": args["github"] | {"job": args["job_id"]},
        "job": {"outputs": job.get("outputs"), },
        "defaults": args["defaults"] | ((job.get("defaults") or {}).get("run") or {}),
        "needs": needs,
        "after": after,
        "matrix": row,
        "strategy": {"job-index": index, "job-total": total, "fail-fast": True, "max-parallel": total},
        "target": target,
        "title": (title or args["job_id"]) + (" (" + ", ".join([_github_to_text(value) for value in row.values() if type(value) not in ["dict", "list"]]) + ")" if row else ""),
        "user": "runner",
        "env": {},
        "path": [],
        "count": 0,
        "hashes": {},
        "actions": {},
        "services": {},
        "scopes": {"job": {"steps": {}, "status": "success", "inputs": args["github"]["event"].get("inputs") or {}, "env": {}}},
        "queue": [{"kind": "step", "step": step, "scope": "job"} for step in job["steps"]],
        "posts": [],
        "log": [],
        "waiting": None,
    }
    env = _github_step_context(state, "job", {})
    labels = _github_runner_labels({"runs-on": _github_interpolate_tree(job.get("runs-on"), env)})
    given = [args["images"][label] for label in labels if label in args["images"]]
    if not given and not _github_runs_here(labels):
        return _github_instance_done(state, {"result": "unsupported", "outputs": {}, "reason": "it needs the machine `" + ", ".join(labels) + "`"}, after)
    state["env"] = {name: _github_to_text(value) for name, value in _github_interpolate_tree(args["env"], env).items()}
    env = _github_step_context(state, "job", {})
    state["env"].update({name: _github_to_text(value) for name, value in _github_interpolate_tree(job.get("env") or {}, env).items()})
    release = ([version for version in _GITHUB_IMAGES if any([version in label for label in labels])] or [_GITHUB_LATEST])[0]
    state["env"]["ImageOS"] = "ubuntu" + release.split(".")[0]
    image = given[0] if given else _GITHUB_IMAGES[release]
    container = _github_interpolate_tree(job.get("container"), env)
    container = {"image": container} if type(container) == "string" else container or {}
    if container.get("image"):
        # The machine starts from the container's image, so the job runs in it
        # directly, as root like on GitHub.
        image = container["image"].removeprefix("docker://")
        state["user"] = "root"
        state["env"].pop("ImageOS")
        state["env"].update({name: _github_to_text(value) for name, value in (container.get("env") or {}).items()})
    services = _github_services(_github_interpolate_tree(job.get("services"), env) or {})
    if services:
        state["queue"].insert(0, {"kind": "services", "services": services})
    return _github_operation(state, {"op": "start", "event": state["github"]["event"], "user": state["user"], "timeout": _github_interpolate(job.get("timeout-minutes"), env)}, _GITHUB_PREPARATIONS["started"], {"kind": "started"}, image = image, user = "root", deps = after)

# Whether this computer can start the Linux machine that a job's labels ask
# for. Runners that are not GitHub's own usually say `linux` in theirs.
def _github_runs_here(labels):
    words = [word for label in labels for word in label.lower().replace("_", "-").split("-")]
    arm = any([word in ["arm", "arm64", "aarch64"] for word in words])
    linux = any([system in word for system in ["ubuntu", "linux"] for word in words])
    return linux and arm == (_github_architecture() == "arm64")

def _github_services(services):
    return {
        name: {
            "image": service["image"].removeprefix("docker://"),
            "env": {key: _github_to_text(value) for key, value in (service.get("env") or {}).items()},
            "ports": [_github_to_text(port) for port in _github_values(service.get("ports"))],
            "volumes": _github_values(service.get("volumes")),
            "options": service.get("options") or "",
        }
        for name, service in services.items()
        # An expression can turn a service off by giving it no image.
        if service and service.get("image")
    }

def _github_step_context(state, scope_id, step_env):
    scope = state["scopes"][scope_id]
    return {
        "contexts": {
            "github": state["github"] | {
                "action_path": scope.get("path") or "",
                "action_repository": scope.get("repository") or "",
                "action_ref": scope.get("ref") or "",
                "event_path": _GITHUB_WORK + "/_temp/_github_workflow/event.json",
            },
            "env": state["env"] | scope["env"] | step_env,
            "vars": {},
            "secrets": {"GITHUB_TOKEN": _GITHUB_TOKEN},
            "job": {"status": state["scopes"]["job"]["status"], "services": state["services"], "container": {}},
            "runner": {"os": "Linux", "arch": _github_architecture().upper(), "name": "struo", "temp": _GITHUB_WORK + "/_temp", "tool_cache": "/opt/hostedtoolcache", "environment": "self-hosted", "debug": ""},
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

def _github_architecture():
    return "arm64" if host_arch() in ["aarch64", "arm64"] else "x64"

# Declares one operation on the job's machine and the callback that follows it.
def _github_operation(state, operation, title, waiting, image = None, user = None, stop = False, deps = []):
    previous = state["target"] + ".step-" + str(state["count"])
    state["count"] += 1
    state["waiting"] = waiting
    name = state["target"] + ".step-" + str(state["count"])
    spec = operation | {
        "id": str(state["count"]),
        "work": _GITHUB_WORK,
        "workspace": state["github"]["workspace"],
        "tools": "/opt/hostedtoolcache",
        "server": _GITHUB_SERVER,
    }
    attrs = {"title": title, "spec": json_encode(spec), "machine": state["target"], "user": user or state["user"]}
    if image:
        attrs["image"] = image
    if stop:
        attrs["stop"] = True
    return {
        "targets": [{
            "name": name,
            "kind": "github_step",
            "deps": deps + ([] if image else ["./" + previous]),
            "attrs": attrs,
        }],
        "deferred": [defer_graph(
            key = name + ".then",
            after = ["./" + name],
            implementation = "github_step_finished",
            promises = {state["target"]: "github_job_instance"},
            args = {"state": state},
            read = {"./" + name: ["result.json"]},
        )],
    }

# NAME=value lines and NAME<<DELIMITER blocks.
def _github_assignments(text):
    values = {}
    name, delimiter, lines = None, None, []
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
            name, delimiter, lines = line[:heredoc], line[heredoc + 2:], []
        elif equals > 0:
            values[line[:equals]] = line[equals + 1:]
    return values

def _github_step_title(item):
    step = item.get("step") or {}
    if item.get("title"):
        return item["title"]
    return _github_to_text(step.get("name") or step.get("uses") or _github_to_text(step.get("run")).strip().split("\n")[0])[:120]

def _github_record(state, item, outcome, outputs, tail = ""):
    scope = state["scopes"][item["scope"]]
    step = item.get("step") or {}
    tolerated = False
    if outcome == "failure" and step.get("continue-on-error"):
        tolerated = _github_truthy(_github_interpolate(step["continue-on-error"], _github_step_context(state, item["scope"], {})))
    conclusion = "success" if tolerated else outcome
    if step.get("id"):
        scope["steps"][step["id"]] = {"outcome": outcome, "conclusion": conclusion, "outputs": outputs}
    if conclusion == "failure":
        scope["status"] = "failure"
    # A composite action failed because one of its steps did, which is listed.
    if outcome == "failure" and item["kind"] != "leave":
        state["log"].append({"step": state["title"] + " / " + _github_step_title(item), "tolerated": tolerated, "tail": tail})

def github_step_finished(ctx):
    state = ctx["args"]["state"]
    result = _github_result(ctx, ctx["after"][0])
    waiting = state["waiting"]
    kind = waiting["kind"]
    if kind == "ended":
        return _github_instance_done(state, waiting["result"], ctx["after"])
    if kind == "hashes":
        state["hashes"].update(result["hashes"])
    elif kind in _GITHUB_PREPARATIONS:
        state["services"].update(result.get("services") or {})
        if result["exit"] != 0:
            _github_record(state, {"kind": kind, "scope": "job", "title": _GITHUB_PREPARATIONS[kind]}, "failure", {}, result.get("tail") or "")
            state["queue"] = []
    else:
        files = result["files"]
        state["env"].update(_github_assignments(files["env"]))
        state["path"] = [entry for entry in reversed(files["path"].split("\n")) if entry.strip()] + state["path"]
        if waiting["post"] != None:
            state["posts"][waiting["post"]]["state"].update(_github_assignments(files["state"]))
        state["hashes"] = {}
        _github_record(state, waiting["item"], "success" if result["exit"] == 0 else "failure", _github_assignments(files["output"]), result.get("tail") or "")
    return _github_advance(state)

def _github_advance(state):
    # Steps that need no machine, such as skipped ones, finish right here.
    for _ in range(10000):
        if not state["queue"]:
            if not state["posts"]:
                return _github_end(state)
            post = state["posts"].pop()
            state["queue"].append({"kind": "post", "post": post, "scope": "job", "title": "Post " + post["title"]})
        expansion = _github_begin(state, state["queue"][0])
        if expansion != None:
            return expansion
    fail(state["target"] + " has too many steps")

def _github_end(state):
    env = _github_step_context(state, "job", {})
    outputs = {name: _github_to_text(value) for name, value in _github_interpolate_tree(state["job"]["outputs"] or {}, env).items()}
    result = {"result": state["scopes"]["job"]["status"], "outputs": outputs, "steps": state["log"]}
    return _github_operation(state, {"op": "end"}, "Release machine", {"kind": "ended", "result": result}, user = "root", stop = True)

# Starts the item at the head of the queue. Returns None when it finished
# without the machine.
def _github_begin(state, item):
    if item["kind"] == "leave":
        state["queue"].pop(0)
        env = _github_step_context(state, item["inner"], {})
        outputs = {name: _github_to_text(_github_interpolate(output.get("value"), env)) for name, output in (item["outputs"] or {}).items()}
        _github_record(state, item, state["scopes"][item["inner"]]["status"], outputs)
        return None
    if item["kind"] == "services":
        state["queue"].pop(0)
        return _github_operation(state, {"op": "services", "services": item["services"]}, _GITHUB_PREPARATIONS["services"], {"kind": "services"}, user = "root")
    if item["kind"] == "post":
        post = item["post"]
        if not post["operation"]:
            state["queue"].pop(0)
            return None
        env = _github_step_context(state, "job", {})
        wanted = _github_condition(post["condition"], env)
        if env["pending"]:
            return _github_hash(state, env)
        if not wanted:
            state["queue"].pop(0)
            return None
        return _github_launch(state, item, post["operation"], post["env"] | _github_saved_state(post))
    step = item["step"]
    env = _github_step_context(state, item["scope"], {})
    step_env = {name: _github_to_text(value) for name, value in _github_interpolate_tree(step.get("env") or {}, env).items()}
    pending = env["pending"]
    env = _github_step_context(state, item["scope"], step_env) | {"pending": pending}
    wanted = _github_condition(step.get("if"), env)
    if env["pending"]:
        return _github_hash(state, env)
    if not wanted:
        state["queue"].pop(0)
        if step.get("id"):
            state["scopes"][item["scope"]]["steps"][step["id"]] = {"outcome": "skipped", "conclusion": "skipped", "outputs": {}}
        return None
    if "run" not in step:
        return _github_uses(state, item, env, step_env)
    operation = {
        "op": "run",
        "script": _github_to_text(_github_interpolate(step["run"], env)),
        "shell": _github_interpolate(step.get("shell") or state["defaults"].get("shell"), env),
        "directory": _github_interpolate(step.get("working-directory") or state["defaults"].get("working-directory"), env),
        "timeout": _github_interpolate(step.get("timeout-minutes"), env),
    }
    if env["pending"]:
        return _github_hash(state, env)
    return _github_launch(state, item, operation, step_env)

def _github_hash(state, env):
    return _github_operation(state, {"op": "hash", "patterns": env["pending"]}, "Hash files", {"kind": "hashes"})

def _github_launch(state, item, operation, env, post = None):
    state["queue"].pop(0)
    github = _github_step_context(state, item["scope"], {})["contexts"]["github"]
    variables = {"CI": "true", "GITHUB_ACTIONS": "true", "GITHUB_ACTION": "__" + str(state["count"])}
    variables.update({"GITHUB_" + name.upper(): _github_to_text(github[name]) for name in _GITHUB_ENVIRONMENT})
    merged = variables | state["env"] | state["scopes"][item["scope"]]["env"] | env
    return _github_operation(state, operation | {"env": merged, "path": state["path"]}, _github_step_title(item), {"kind": "step", "item": item, "post": post})

# Actions

def _github_remote_action(uses):
    return bool(uses) and "@" in uses and not uses.startswith("docker://") and not uses.startswith("./")

def _github_action_parts(uses):
    name, ref = uses.rsplit("@", 1)
    parts = name.split("/")
    return "/".join(parts[:2]), "/".join(parts[2:]), ref

# An action that this repository holds, read from the checked-out commit. The
# machine reads its files from its own checkout.
def _github_local_action(state, uses):
    directory = uses.removeprefix("./").rstrip("/")
    for name in ["action.yml", "action.yaml"]:
        path = workspace_root() + "/" + directory + "/" + name
        if host_file_exists(path):
            return {"path": state["github"]["workspace"] + "/" + directory, "metadata": host_file_read(path), "repository": state["github"]["repository"], "ref": state["github"]["ref"]}
    return {"error": "this repository has no `" + directory + "/action.yml`"}

# Fetches every action the job names so far at once, as GitHub's runner does.
# Tags and branches move, so each run resolves them; a commit's files do not.
def _github_fetch(state, uses):
    wanted = [uses]
    for queued in state["queue"]:
        other = _github_text((queued.get("step") or {}).get("uses"))
        if _github_remote_action(other) and other not in wanted and other not in state["actions"]:
            wanted.append(other)
    prefix = state["target"] + ".actions-" + str(state["count"])
    fetches = []
    targets = []
    for index, reference in enumerate(wanted):
        repository, directory, ref = _github_action_parts(reference)
        fetch = {"uses": reference, "repository": repository, "directory": directory, "ref": ref, "name": prefix + "-" + str(index + 1)}
        if len(ref) == 40 and all([char in "0123456789abcdef" for char in ref.elems()]):
            fetch["commit"] = ref
        else:
            targets.append({
                "name": fetch["name"] + "-revision",
                "kind": "github_action_revision",
                "attrs": {"repository": repository, "ref": ref, "run_id": state["github"]["run_id"]},
            })
        fetches.append(fetch)
    revisions = ["./" + target["name"] for target in targets]
    return {"targets": targets, "deferred": [defer_graph(
        key = prefix + ".resolve",
        after = revisions,
        implementation = "github_actions_resolved",
        promises = {state["target"]: "github_job_instance"},
        args = {"state": state, "fetches": fetches},
        read = {revision: ["body"] for revision in revisions},
    )]}

def github_actions_resolved(ctx):
    state = ctx["args"]["state"]
    revisions = {reference.split("/")[-1]: reference for reference in ctx["after"]}
    fetches = ctx["args"]["fetches"]
    targets = []
    read = {}
    for fetch in fetches:
        if "commit" not in fetch:
            fetch["commit"] = _github_read(ctx, revisions[fetch["name"] + "-revision"], "body").strip()
        targets.append({"name": fetch["name"], "kind": "github_action", "attrs": {"repository": fetch["repository"], "commit": fetch["commit"]}})
        inside = fetch["directory"] + "/" if fetch["directory"] else ""
        read["./" + fetch["name"]] = [inside + name for name in ["action.yml", "action.yaml"]]
    sources = ["./" + fetch["name"] for fetch in fetches]
    unpack = _github_operation(
        state,
        {"op": "actions", "directories": [_github_action_directory(fetch) for fetch in fetches]},
        _GITHUB_PREPARATIONS["unpacked"],
        {"kind": "unpacked"},
        deps = sources,
    )
    # The callback that follows also needs what the actions say about themselves.
    step = "./" + unpack["targets"][0]["name"]
    return {"targets": targets + unpack["targets"], "deferred": [defer_graph(
        key = unpack["targets"][0]["name"] + ".then",
        after = [step] + sources,
        implementation = "github_actions_unpacked",
        promises = {state["target"]: "github_job_instance"},
        args = {"state": state, "fetches": fetches},
        read = read | {step: ["result.json"]},
    )]}

def _github_action_directory(fetch):
    return _GITHUB_WORK + "/_actions/" + fetch["repository"] + "/" + fetch["ref"].replace("/", "-")

def github_actions_unpacked(ctx):
    state = ctx["args"]["state"]
    by_name = {reference.split("/")[-1]: reference for reference in ctx["after"]}
    for fetch in ctx["args"]["fetches"]:
        action = {"error": "`" + fetch["repository"] + "` has no `action.yml` there"}
        for output in ctx["inputs"][by_name[fetch["name"]]]:
            for metadata in output["files"].values():
                action = {
                    "path": _github_action_directory(fetch) + ("/" + fetch["directory"] if fetch["directory"] else ""),
                    "metadata": metadata,
                    "repository": fetch["repository"],
                    "ref": fetch["ref"],
                }
        state["actions"][fetch["uses"]] = action
    step = by_name[state["target"] + ".step-" + str(state["count"])]
    return github_step_finished({"args": {"state": state}, "after": [step], "inputs": ctx["inputs"]})

def _github_step_failed(state, item, message):
    state["queue"].pop(0)
    _github_record(state, item, "failure", {}, message)
    return None

def _github_uses(state, item, env, step_env):
    step = item["step"]
    uses = step["uses"]
    if _github_remote_action(uses):
        if uses not in state["actions"]:
            return _github_fetch(state, uses)
        action = state["actions"][uses]
    elif uses.startswith("./"):
        action = _github_local_action(state, uses)
    else:
        # An image is an action that takes its command from the step.
        action = {"path": "", "metadata": json_encode({"runs": {"using": "docker", "image": uses}}), "repository": "", "ref": ""}
    if action.get("error"):
        return _github_step_failed(state, item, action["error"])
    metadata = yaml_decode(action["metadata"])
    runs = metadata["runs"]
    using = _github_to_text(runs["using"]).lower()
    if using not in ["composite", "docker"] and not using.startswith("node"):
        return _github_step_failed(state, item, "the action runs with `" + using + "`, which Struo does not know")
    given = {name.lower(): _github_to_text(value) for name, value in _github_interpolate_tree(step.get("with") or {}, env).items()}
    inputs = {}
    for name, declared in (metadata.get("inputs") or {}).items():
        if name.lower() not in given:
            inputs[name.lower()] = _github_to_text(_github_interpolate((declared or {}).get("default"), env))
    inputs.update(given)
    if env["pending"]:
        return _github_hash(state, env)
    if using == "composite":
        state["queue"].pop(0)
        inner = "c" + str(len(state["scopes"]))
        state["scopes"][inner] = {
            "steps": {},
            "status": "success",
            "inputs": inputs,
            "env": state["scopes"][item["scope"]]["env"] | step_env,
            "path": action["path"],
            "repository": action["repository"],
            "ref": action["ref"],
        }
        leave = {"kind": "leave", "inner": inner, "scope": item["scope"], "step": step, "outputs": metadata.get("outputs")}
        state["queue"] = [{"kind": "step", "step": nested, "scope": inner} for nested in runs["steps"]] + [leave] + state["queue"]
        return None
    variables = step_env | {"INPUT_" + name.replace(" ", "_").upper(): value for name, value in inputs.items()} | {
        "GITHUB_ACTION_REPOSITORY": action["repository"],
        "GITHUB_ACTION_REF": action["ref"],
        "GITHUB_ACTION_PATH": action["path"],
    }
    phases = _github_container_phases(action, runs, inputs, given, env) if using == "docker" else {
        name: {"op": "node", "script": action["path"] + "/" + runs[name]}
        for name in ["pre", "main", "post"]
        if runs.get(name)
    }
    if env["pending"]:
        return _github_hash(state, env)
    variables.update(phases.pop("env", {}))
    title = _github_step_title(item)
    if item.get("post") == None and ("pre" in phases or "post" in phases):
        item["post"] = len(state["posts"])
        state["posts"].append({"operation": phases.get("post"), "condition": runs.get("post-if") or "always()", "env": variables, "state": {}, "title": title})
        # GitHub runs these before the job's first step. Here they run right
        # before their own, because which actions a job uses is found on the way.
        if "pre" in phases and _github_condition(runs.get("pre-if") or "always()", env):
            before = {"kind": "pre", "scope": item["scope"], "title": "Pre " + title}
            state["queue"].insert(0, before)
            return _github_launch(state, before, phases["pre"], variables, item["post"])
    post = item.get("post")
    timeout = _github_interpolate(step.get("timeout-minutes"), env)
    return _github_launch(state, item, phases["main"] | {"timeout": timeout}, variables | (_github_saved_state(state["posts"][post]) if post != None else {}), post)

def _github_saved_state(post):
    return {"STATE_" + name: value for name, value in post["state"].items()}

# What a container action runs before, as and after its step.
def _github_container_phases(action, runs, inputs, given, env):
    # Its metadata sees the inputs of the action, not those of the caller.
    inside = env | {"contexts": env["contexts"] | {"inputs": inputs}}
    arguments = given.get("args")
    if arguments == None:
        arguments = [_github_to_text(value) for value in _github_interpolate_tree(runs.get("args") or [], inside)]
    image = runs["image"]
    base = {"op": "container", "args": arguments}
    if image.startswith("docker://"):
        base["image"] = image.removeprefix("docker://")
    else:
        base["build"] = action["path"] + "/" + image.removeprefix("./")
    entrypoint = given.get("entrypoint") or runs.get("entrypoint") or ""
    phases = {"main": base | {"entrypoint": entrypoint}, "env": {name: _github_to_text(value) for name, value in _github_interpolate_tree(runs.get("env") or {}, inside).items()}}
    for name in ["pre", "post"]:
        if runs.get(name + "-entrypoint"):
            phases[name] = base | {"entrypoint": runs[name + "-entrypoint"]}
    return phases

# Target kinds

def _github_step_impl(ctx):
    attrs = ctx["attr"]
    spec = declare_output("spec.json")
    result = declare_output("result.json")
    write_path(spec, attrs["spec"])
    machine = {"name": attrs["machine"], "user": attrs["user"]}
    inputs = [spec]
    outputs = [result]
    arguments = [spec, result]
    options = {}
    provider = {"label_id": ctx["label"]["id"], "result": result}
    operation = json_decode(attrs["spec"])["op"]
    command = [_GITHUB_TOOLS + "/node/bin/node", _GITHUB_TOOLS + "/runner.mjs"]
    if operation == "start":
        architecture = _github_architecture()
        node = declare_output("node.tar.gz")
        download(
            urls = ["https://nodejs.org/dist/v{0}/node-v{0}-linux-{1}.tar.gz".format(_GITHUB_NODE, architecture)],
            destination = node,
            integrity = {"sha256": _GITHUB_NODE_SHA256[architecture]},
        )
        runner = declare_output("runner.mjs")
        service = declare_output("service.mjs")
        write_path(runner, _GITHUB_RUNNER)
        write_path(service, _GITHUB_SERVICE)
        inputs.extend([node, runner, service])
        # The guest's own shell unpacks the runner; nothing else is there yet.
        command = ["sh", "-c", 'mkdir -p "$0/node" && tar -xzf "$1" -C "$0/node" --strip-components=1 --no-same-owner && cp "$2" "$0/runner.mjs" && cp "$3" "$0/service.mjs" && shift 3 && exec "$0/node/bin/node" "$0/runner.mjs" "$@"', _GITHUB_TOOLS, node, runner, service]
        artifacts = _unique([path for dep in ctx["deps"] for path in dep["artifacts"]])
        inputs.extend(artifacts)
        arguments.extend(artifacts)
        machine.update({"image": attrs["image"], "disk_mib": _GITHUB_DISK_MIB})
        options["resources"] = _GITHUB_MACHINE
    elif operation == "actions":
        archives = [dep["archive"] for dep in ctx["deps"] if "archive" in dep]
        inputs.extend(archives)
        arguments.extend(archives)
    elif operation == "end":
        artifacts = declare_output("artifacts")
        outputs.append(artifacts)
        arguments.append(artifacts)
        machine["stop"] = True
        provider["artifacts"] = [artifacts]
    run_action(
        argv = command + arguments,
        inputs = inputs,
        outputs = outputs,
        machine = machine,
        identifier = ctx["label"]["name"],
        display_name = attrs["title"],
        cacheable = False,
        **options
    )
    return provider

github_step = target_kind(
    docs = "One operation on the machine of a GitHub Actions job, such as a step. Struo adds these while a job runs. They are never cached, because each one changes the machine.",
    attrs = [
        attr("title", "string", required = True, docs = "What the operation is called in the log.", configurable = False),
        attr("spec", "string", required = True, docs = "The operation, as JSON for the program inside the machine.", configurable = False),
        attr("machine", "string", required = True, docs = "Names the job's machine.", configurable = False),
        attr("user", "string", required = True, docs = "The user that runs the operation.", configurable = False),
        attr("image", "string", docs = "Start the machine from this image. Only the first operation of a job sets it.", configurable = False),
        attr("stop", "bool", docs = "Whether this is the job's last operation.", configurable = False),
    ],
    deps = [dep("deps", [], "The operation before this one, and what this one copies into the machine.")],
    providers = ["result"],
    verbs = [verb("build", ["default"])],
    impl = _github_step_impl,
    examples = [example(
        "github-step",
        name = "The steps of a job",
        use_when = "Use this to see the operations Struo adds while `struo run ci.yml --event event.json` runs. You never declare one.",
        path = "examples/github-actions-workflows",
        entrypoint = "github_workflows",
    )],
)

def _github_action_revision_impl(ctx):
    response = declare_output("response")
    fetch_response(
        url = "git+https://github.com/" + ctx["attr"]["repository"],
        destination = response,
        trust_identity = "github-actions.v1",
        refresh_identity = ctx["attr"]["run_id"],
        max_bytes = 1024,
        git_revision = ctx["attr"]["ref"],
    )
    return {"label_id": ctx["label"]["id"], "response": response}

github_action_revision = target_kind(
    docs = "The commit that a tag or branch of an action's repository names during one run.",
    attrs = [
        attr("repository", "string", required = True, docs = "Owner and name of the repository on GitHub.", configurable = False),
        attr("ref", "string", required = True, docs = "The tag or branch, as written after `@`.", configurable = False),
        attr("run_id", "string", required = True, docs = "The run that asks. Another run looks again.", configurable = False),
    ],
    providers = ["response"],
    verbs = [verb("build", ["default"])],
    impl = _github_action_revision_impl,
    examples = [example(
        "github-action-revision",
        name = "A moving action version",
        use_when = "Use this to see how Struo finds the commit behind a reference such as `actions/checkout@v6`. You never declare one.",
        path = "examples/github-actions-workflows",
        entrypoint = "github_workflows",
    )],
)

def _github_action_impl(ctx):
    source = declare_output("source")
    archive = declare_output("source.tar")
    git_acquire(
        url = "https://github.com/" + ctx["attr"]["repository"],
        revision = ctx["attr"]["commit"],
        destination = source,
        submodules = "omit",
        omit_absolute_links = True,
    )
    write_archive([{"kind": "tree", "source": source, "path": "."}], archive)
    return {"label_id": ctx["label"]["id"], "source": source, "archive": archive}

github_action = target_kind(
    docs = "The files of an action at one commit. Struo fetches a commit once and reuses it in every job and run.",
    attrs = [
        attr("repository", "string", required = True, docs = "Owner and name of the repository on GitHub.", configurable = False),
        attr("commit", "string", required = True, docs = "The full commit ID.", configurable = False),
    ],
    providers = ["source", "archive"],
    verbs = [verb("build", ["default"])],
    impl = _github_action_impl,
    examples = [example(
        "github-action",
        name = "The files of an action",
        use_when = "Use this to see which commit of an action a job used. You never declare one.",
        path = "examples/github-actions-workflows",
        entrypoint = "github_workflows",
    )],
)

def _github_artifacts(ctx):
    return _unique([path for dep in ctx["deps"] for path in dep.get("artifacts") or []])

def _github_job_instance_impl(ctx):
    result = declare_output("result.json")
    write_path(result, ctx["attr"]["result"])
    return {"label_id": ctx["label"]["id"], "result": result, "artifacts": _github_artifacts(ctx)}

github_job_instance = target_kind(
    docs = "How one row of a job's matrix ended. A job without a matrix has one.",
    attrs = [
        attr("title", "string", required = True, docs = "The job's name and the values of its row.", configurable = False),
        attr("result", "string", required = True, docs = "The result, outputs and failed steps, as JSON.", configurable = False),
    ],
    deps = [dep("deps", [], "The last operation of the job, or the jobs it waited for when it did not run.")],
    providers = ["result", "artifacts"],
    verbs = [verb("build", ["default"])],
    impl = _github_job_instance_impl,
    examples = [example(
        "github-job-instance",
        name = "One row of a matrix",
        use_when = "Use this to see how each row of a job's matrix ended. You never declare one.",
        path = "examples/github-actions-workflows",
        entrypoint = "github_workflows",
    )],
)
