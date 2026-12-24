# Which GitHub event Struo's own event document stands for, and whether it
# starts a workflow.

_GITHUB_EVENTS = {
    "vcs.ref_changed": "push",
    "vcs.change_proposed": "pull_request",
    "schedule": "schedule",
    "manual": "workflow_dispatch",
}

# What GitHub assumes when `types` is missing. A proposed change was opened or
# updated, so listing any of these starts the workflow.
_GITHUB_CHANGE_TYPES = ["opened", "synchronize", "reopened"]

def _github_values(value):
    return [] if value == None else value if type(value) == "list" else [value]

# GitHub's filter patterns: `*` stays inside a path segment, `**` does not, and
# `?` and `+` repeat the character before them. Tracks every position of `text`
# the pattern so far can reach.
def _github_pattern_matches(pattern, text):
    atoms = []
    skip = 0
    for index in range(len(pattern)):
        if index < skip:
            continue
        char = pattern[index]
        if char == "*":
            if pattern[index:index + 3] == "**/":
                atoms.append(["directories", "", "1"])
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
            body = pattern[index + 1:end]
            members = ""
            for position in range(len(body)):
                if body[position] == "-" and position > 0 and position + 1 < len(body):
                    members += "".join([chr(code) for code in range(ord(body[position - 1]), ord(body[position + 1]) + 1)])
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
            if kind == "directories":
                following[start] = True
                for index in range(start, len(text)):
                    if text[index] == "/":
                        following[index + 1] = True
                continue
            if count in ["*", "?"]:
                following[start] = True
            for index in range(start, len(text)):
                if (kind == "segment" and text[index] == "/") or (kind == "set" and text[index] not in members):
                    break
                following[index + 1] = True
                if count in ["1", "?"]:
                    break
        reachable = following
    return len(text) in reachable

# The last pattern that matches decides, and `!` excludes.
def _github_selected(patterns, text):
    selected = False
    for pattern in patterns:
        if pattern.startswith("!"):
            if _github_pattern_matches(pattern[1:], text):
                selected = False
        elif _github_pattern_matches(pattern, text):
            selected = True
    return selected

def _github_filter_reason(name, rules, event):
    if name == "pull_request":
        types = _github_values(rules.get("types"))
        if types and not any([kind in _GITHUB_CHANGE_TYPES for kind in types]):
            return "{} starts only on: {}".format(name, ", ".join(types))
    elif name != "push":
        return None
    ref = event["ref"]
    tag = ref.startswith("refs/tags/")
    short = ref.removeprefix("refs/tags/").removeprefix("refs/heads/")
    family, other = ("tags", "branches") if tag else ("branches", "tags")
    listed, ignored = rules.get(family), rules.get(family + "-ignore")
    if listed == None and ignored == None and (rules.get(other) != None or rules.get(other + "-ignore") != None):
        return "{} starts only for {}".format(name, other)
    if listed != None and not _github_selected(_github_values(listed), short):
        return "{} matches none of: {}".format(ref, ", ".join(_github_values(listed)))
    if ignored != None and _github_selected(_github_values(ignored), short):
        return "{} is ignored by {}-ignore".format(ref, family)
    # A missing list of changed files starts more, never less.
    changed = event.get("changed_paths")
    if changed == None or tag:
        return None
    if rules.get("paths") != None and not any([_github_selected(_github_values(rules["paths"]), path) for path in changed]):
        return "no changed file matches paths"
    if rules.get("paths-ignore") != None and changed and all([_github_selected(_github_values(rules["paths-ignore"]), path) for path in changed]):
        return "paths-ignore covers every changed file"
    return None

# Why `event` does not start the workflow, or None when it does.
def _github_not_started(workflow, event):
    on = workflow["on"]
    if type(on) != "dict":
        on = {name: None for name in _github_values(on)}
    name = _GITHUB_EVENTS[event["event"]]
    if name not in on:
        return "it starts on " + ", ".join([str(other) for other in on]) + ", not on " + name
    return _github_filter_reason(name, on[name] if type(on[name]) == "dict" else {}, event)

# What is missing from an event document before a job can run for it.
def _github_event_problem(event):
    if type(event) != "dict":
        return "the event must be a JSON object"
    if event.get("event") not in _GITHUB_EVENTS:
        return "`event` must be one of " + ", ".join(_GITHUB_EVENTS)
    if not str(event.get("ref") or "").startswith("refs/"):
        return "`ref` must be a full ref, such as `refs/heads/main`"
    revision = event.get("revision")
    if type(revision) != "string" or len(revision) != 40:
        return "`revision` must be a full commit ID"
    repository = event.get("repository")
    if type(repository) != "dict" or not all([repository.get(field) for field in ["owner", "name"]]):
        return "`repository` must hold the `owner` and `name` on GitHub"
    return None

# The `github` context: GitHub's event, built from the neutral one.
def _github_event_context(event):
    repository = event["repository"]
    full_name = repository["owner"] + "/" + repository["name"]
    change = event.get("change") or {}
    default_branch = repository.get("default_branch") or "main"
    payload = {
        "repository": {
            "name": repository["name"],
            "full_name": full_name,
            "owner": {"login": repository["owner"]},
            "default_branch": default_branch,
            "html_url": "https://github.com/" + full_name,
            "clone_url": "https://github.com/" + full_name + ".git",
            "fork": False,
            "private": False,
        },
        "sender": {"login": "struo"},
    }
    name = _GITHUB_EVENTS[event["event"]]
    ref = event["ref"]
    sha = event["revision"]
    base_ref, head_ref = "", ""
    if name == "push":
        payload.update({
            "ref": ref,
            "after": sha,
            "before": event.get("base") or "0" * 40,
            "head_commit": {"id": sha, "message": event.get("message") or ""},
            "commits": [],
            "deleted": False,
            "forced": False,
        })
    elif name == "pull_request":
        number = change.get("number") or 1
        base_ref = ref.removeprefix("refs/heads/")
        head_ref = change.get("head_ref") or "change"
        payload.update({"action": change.get("action") or "synchronize", "number": number, "pull_request": {
            "number": number,
            "title": change.get("title") or "",
            "body": "",
            "draft": False,
            "merged": False,
            "labels": [],
            "user": {"login": "struo"},
            "base": {"ref": base_ref, "sha": event.get("base") or "", "repo": payload["repository"]},
            "head": {"ref": head_ref, "sha": sha, "repo": payload["repository"]},
        }})
        ref = "refs/pull/" + str(number) + "/merge"
    elif name == "workflow_dispatch":
        payload.update({"inputs": event.get("inputs") or {}, "ref": ref})
    ref_name = ref
    for prefix in ["refs/heads/", "refs/tags/", "refs/pull/"]:
        ref_name = ref_name.removeprefix(prefix)
    return {
        "event_name": name,
        "event": payload,
        "ref": ref,
        "ref_name": ref_name,
        "ref_type": "tag" if ref.startswith("refs/tags/") else "branch",
        "ref_protected": False,
        "base_ref": base_ref,
        "head_ref": head_ref,
        "sha": sha,
        "repository": full_name,
        "repository_owner": repository["owner"],
        "actor": "struo",
        "triggering_actor": "struo",
        "run_id": str(event.get("run_id") or int(content_sha256(json_encode(event))[:12], 16)),
        "run_number": "1",
        "run_attempt": "1",
        "retention_days": "1",
        "server_url": _GITHUB_SERVER,
        "api_url": _GITHUB_SERVER + "/api/v3",
        "graphql_url": _GITHUB_SERVER + "/api/graphql",
        "token": _GITHUB_TOKEN,
        "workspace": _GITHUB_WORK + "/" + repository["name"] + "/" + repository["name"],
    }
