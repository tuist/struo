def _python_pin_lines(pins):
    lines = []
    for name, tables in sorted(pins.items()):
        if name == "_project":
            continue
        for version, facts in sorted(tables.items()):
            marker = " ; " + facts["marker"] if facts.get("marker") else ""
            hashes = [" --hash=sha256:" + value for value in facts.get("hashes", [])]
            lines.append(name + "==" + version + marker + "".join(hashes) + "\n")
    return "".join(lines)

def _python_lock_checksum(manifest, lines):
    return content_sha256("struo.pypi.v2\x00" + manifest + "\x00" + lines)

def _pypi_proposal(owner, pins):
    files = struo_lock_files([(name, version, facts) for name, tables in pins.items() for version, facts in sorted(tables.items())])
    return {"targets": [{"name": owner + "_lock", "kind": "lock_proposal", "attrs": {"files": files}}]}

def _pypi_error(message):
    _diagnostic_fail("python.resolution", "requirements", message, "Use compatible numeric PyPI release ranges such as pytest>=8,<9 with published Python 3 wheels.")

def _pypi_version(text):
    parts = text.split(".")
    if not all([part.isdigit() for part in parts]):
        return None
    return [int(part, 10) for part in parts]

def _pypi_constraints(text):
    constraints = []
    for item in text.split(",") if text else []:
        item = item.strip()
        op = item[:2] if item[:2] in ["==", "!=", "<=", ">=", "~="] else item[:1]
        value = item[len(op):].strip()
        # Only final releases are candidates, so >N.devK includes N itself.
        release, dev, suffix = value.partition(".dev")
        if dev and suffix.isdigit() and op in [">=", ">", "<", "<="]:
            value = release
            op = ">=" if op.startswith(">") else "<"
        if op in ["==", "!="] and value.endswith(".*"):
            op += "*"
            value = value[:-2]
        version = _pypi_version(value)
        if op not in ["==", "!=", "==*", "!=*", "<=", ">=", "~=", "<", ">"] or not version or (op == "~=" and len(version) < 2):
            return None
        constraints.append([op, version])
    return constraints

def _pypi_matches(version, constraints):
    for op, bound in constraints:
        size = max(len(version), len(bound))
        a = version + [0] * (size - len(version))
        b = bound + [0] * (size - len(bound))
        if op in ["==*", "!=*"] and (a[:len(bound)] == bound) != (op == "==*"):
            return False
        if op == "~=" and (a < b or a[:len(bound) - 1] != bound[:-1]):
            return False
        if (op == "==" and a != b) or (op == "!=" and a == b):
            return False
        if (op == "<" and a >= b) or (op == ">" and a <= b) or (op == "<=" and a > b) or (op == ">=" and a < b):
            return False
    return True

def _pypi_requirement(text, extra = None, inherited = [], environment = []):
    package, sep, marker = text.partition(";")
    condition = _pypi_marker(marker, extra, environment) if sep else ""
    if condition == None:
        return None
    terms = sorted(_unique(inherited + [condition])) if condition else inherited
    if condition and not _pypi_possible(terms, environment):
        return None
    package = package.strip().lower()
    rest = package.lstrip(_PYPI_NAME_CHARS)
    name = _pypi_name(package[:len(package) - len(rest)])
    rest = rest.strip()
    extras = []
    if rest.startswith("["):
        names, end, rest = rest[1:].partition("]")
        if not end:
            _pypi_error("Unclosed extras in " + text)
        extras = sorted(_unique([_pypi_name(item) for item in names.split(",")]))
        rest = rest.strip()
    if rest.startswith("(") and rest.endswith(")"):
        rest = rest[1:-1].strip()
    constraints = _pypi_constraints(rest)
    if constraints == None:
        _pypi_error("Unsupported PyPI requirement: " + text)
    return [name, constraints, terms, extras]

def _pypi_wheel_tags(filename):
    if not filename.endswith(".whl"):
        return []
    tags = filename[:-4].rsplit("-", 3)
    if len(tags) != 4:
        return []
    ranges = []
    for tag in tags[1].split("."):
        if tag == "py3":
            return [""]
        if tag[:3] in ["cp3", "py3", "pp3"] and tag[3:].isdigit():
            if tag.startswith("py") or (tag.startswith("cp") and "abi3" in tags[2].split(".")):
                ranges.append(">=3." + tag[3:])
            elif int(tag[3:]) >= 11:
                ranges.append("==3." + tag[3:] + ".*")
    return ranges

def _pypi_releases(data):
    releases = {}
    for version, files in data["releases"].items():
        if not _pypi_version(version):
            continue
        wheels = {}
        for file in files:
            tags = _pypi_wheel_tags(file["filename"])
            if file["yanked"] or not tags:
                continue
            digest = file["digests"]["sha256"]
            if len(digest) != 64 or digest.strip("0123456789abcdef"):
                _pypi_error("Invalid wheel hash for " + file["filename"])
            for tag in tags:
                spec = ",".join([part for part in [file.get("requires_python"), tag] if part])
                wheels.setdefault(spec, []).append(digest)
        if wheels:
            releases[version] = wheels
    return releases

def _pypi_start(owner, roots, manifest, pins, request, environment, imported):
    updates = {item.partition("@")[0]: item.partition("@")[2] for item in request["update"]}
    args = {"owner": owner, "roots": roots, "manifest": manifest, "previous": pins, "updates": updates, "refresh": request["refresh"], "releases": {}, "metadata": {}, "choices": [], "round": 0}
    args["python"] = environment
    args["imported"] = imported
    return dict(_pypi_fetch(args, {root[0]: True for root in roots}), roots = ["./" + owner + "_lock"])

def _pypi_fetch(args, pending):
    args["round"] += 1
    if args["round"] > 64:
        _pypi_error("PyPI resolution exceeded 64 metadata rounds")
    prefix = args["owner"] + "_pypi_" + str(args["round"])
    requests = {"./" + prefix + "_" + str(i): path for i, path in enumerate(sorted(pending))}
    targets = []
    for ref, path in requests.items():
        url = args["wheel_metadata"][path] if path.endswith("/metadata") else "https://pypi.org/pypi/" + path + "/json"
        targets.append({"name": ref[2:], "kind": "release_file", "attrs": {"url": url, "refresh": args["refresh"]}})
    return {"targets": targets, "deferred": [defer_graph(
        key = prefix,
        after = requests.keys(),
        read = {ref: ["body"] for ref in requests},
        implementation = "python_registry_metadata",
        promises = {args["owner"] + "_lock": "lock_proposal"},
        args = dict(args, requests = sorted(pending)),
    )]}

def python_registry_metadata(ctx):
    args = ctx["args"]
    for ref in ctx["after"]:
        path = args["requests"][int(ref.rsplit("_", 1)[1])]
        body = ctx["inputs"][ref][0]["files"]["body"]
        if path.endswith("/metadata"):
            key = path.removesuffix("/metadata")
            headers = body.replace("\r\n", "\n").partition("\n\n")[0].replace("\n ", " ").replace("\n\t", " ").split("\n")
            if args["metadata"][key] == None:
                args["metadata"][key] = [line.partition(":")[2].strip() for line in headers if line.lower().startswith("requires-dist:")]
            args.setdefault("extras", {}).setdefault(key, [_pypi_name(line.partition(":")[2]) for line in headers if line.lower().startswith("provides-extra:")])
            continue
        data = json_decode(body)
        name, _, version = path.partition("/")
        if not version:
            args["releases"][name] = _pypi_releases(data)
        info = data["info"]
        if version and version != info["version"]:
            _pypi_error("Unexpected version for " + path)
        key = name + "/" + info["version"]
        args["metadata"][key] = info.get("requires_dist")
        if info.get("provides_extra") != None:
            args.setdefault("extras", {})[key] = [_pypi_name(item) for item in info["provides_extra"]]
        if info.get("requires_dist") == None or info.get("provides_extra") == None:
            for file in data.get("urls", []):
                url = file.get("url", "")
                if not file["yanked"] and url.startswith("https://files.pythonhosted.org/packages/") and url.endswith(".whl") and _pypi_wheel_tags(file["filename"]):
                    args.setdefault("wheel_metadata", {})[key + "/metadata"] = url + ".metadata"
                    break
    return _pypi_environments(args)

def _pypi_floor(environment, implementation = False):
    floor = [0, 0, 0] if implementation else [3, 11, 0]
    keys = ["implementation_version"] if implementation else ["python_version", "python_full_version"]
    ceiling = None
    excluded = []
    for key, op, literal in environment:
        if key not in keys or op not in _PYPI_REVERSE:
            continue
        interval = _pypi_interval(key, op, literal)
        if interval:
            if op == "!=":
                excluded.append(interval)
            else:
                floor = max(floor, interval[0])
                if interval[1] != None and (ceiling == None or interval[1] < ceiling):
                    ceiling = interval[1]
    for start, end in sorted(excluded):
        if start <= floor and floor < end:
            floor = end
    return floor if ceiling == None or floor < ceiling else None

def _pypi_candidates(args, name, constraints, environment, floor):
    wanted = args["updates"].get(name)
    preferred = args["previous"].get(name, args.get("imported", {}).get(name, {})) if wanted == None and "*" not in args["updates"] else {}
    matches = []
    for version, wheels in args["releases"][name].items():
        number = _pypi_version(version)
        if (not wanted or version == wanted) and _pypi_matches(number, constraints):
            for spec in wheels:
                bounds = _pypi_constraints(spec)
                if bounds != None and _pypi_matches(floor, bounds):
                    marker = preferred.get(version, {}).get("marker")
                    keep = version in preferred and (not marker or _pypi_marker(marker, None, environment) != None)
                    matches.append((keep, number, version))
                    break
    return [item[2] for item in sorted(matches, reverse = True)]

# A split replays both sides from the roots with the same registry metadata.
# Save the unfinished branch across deferred fetches, never its decisions in
# the sibling branch. Identical pins on both sides lose the split marker.
def _pypi_environments(args):
    stack = args.setdefault("branches", [])
    for _ in range(256):
        environment = [branch["split"][1 if "first" in branch else 0] for branch in stack]
        result = _pypi_solve(args, environment)
        if "pending" in result:
            return _pypi_fetch(args, result["pending"])
        args["choices"] = []
        if "split" in result:
            stack.append(result)
            continue
        solution = result["solution"]
        for _ in range(len(stack)):
            if "first" not in stack[-1]:
                stack[-1]["first"] = solution
                break
            branch = stack.pop()
            first = branch["first"]
            merged = {}
            for path in _unique(first.keys() + solution.keys()):
                a, b = first.get(path), solution.get(path)
                if a == b:
                    merged[path] = a
                else:
                    yes, no = branch["split"]
                    merged[path] = _pypi_group([[" ".join(yes), a], [" ".join(no), b]])
            solution = merged
        if not stack:
            return _pypi_locked(args, solution)
    _pypi_error("PyPI resolution exceeded 128 environment splits")

# Replay decisions from the roots so backtracking discards every constraint
# and marker contributed by a rejected version, including through cycles.
def _pypi_solve(args, environment):
    choices = args["choices"]
    environment = args.get("python", []) + environment
    floor = _pypi_floor(environment)
    if floor == None:
        return {"solution": {}}
    for attempt in range(512):
        constraints = {}
        parents = {}
        conditions = {}
        visited = {}
        selected = {}
        pending = {}
        edges = [(root, None) for root in args["roots"]]
        conflict = None
        missing_extra = None
        for depth in range(128):
            frontier = []
            for edge, parent in edges:
                name, bounds, terms, extras = edge
                if environment and terms:
                    terms = [_pypi_marker(term, None, environment) for term in terms]
                    if None in terms:
                        continue
                    terms = [term for term in terms if term]
                marker = " and ".join(terms)
                conditions.setdefault(name, {})[marker] = True
                constraints.setdefault(name, []).extend(bounds)
                if parent:
                    parents.setdefault(name, {})[parent] = True
                if name in selected and not _pypi_matches(_pypi_version(selected[name]), bounds):
                    conflict = name
                    break
                for extra in extras or [""]:
                    key = (name, marker, extra)
                    if key not in visited:
                        visited[key] = True
                        frontier.append([name, terms, extra])
                if name not in args["releases"]:
                    pending[name] = True
            if conflict or pending or not frontier:
                break
            edges = []
            for name, terms, extra in frontier:
                if name not in selected:
                    if len(selected) == len(choices):
                        previous = args["previous"].get(name, {})
                        if len(previous) > 1 and name not in args["updates"] and "*" not in args["updates"]:
                            markers = [_pypi_marker(pin["marker"], None, environment) for pin in previous.values() if pin.get("marker")]
                            split = _pypi_split([marker for marker in markers if marker])
                            if split:
                                return {"split": split}
                        # A conditional wheel must cover the first interpreter that actually needs it.
                        candidates = _pypi_candidates(args, name, constraints[name], environment, floor)
                        if "" not in conditions[name] and (not candidates or "" not in args["releases"][name][candidates[0]]):
                            split = _pypi_split(conditions[name].keys(), python_only = True)
                            if split:
                                return {"split": split}
                        if not candidates:
                            conflict = name
                            break
                        choices.append({"name": name, "versions": candidates, "rejected_by": {}})
                    selected[name] = choices[len(selected)]["versions"][0]
                path = name + "/" + selected[name]
                if path not in args["metadata"]:
                    pending[path] = True
                    continue
                available = args.get("extras", {}).get(path)
                if args["metadata"][path] == None or (extra and available == None):
                    if path + "/metadata" not in args.get("wheel_metadata", {}):
                        _pypi_error("Missing wheel metadata for " + path + " to verify dependencies and extras")
                    pending[path + "/metadata"] = True
                    continue
                if extra and extra not in available:
                    conflict = name
                    missing_extra = extra
                    break
                for text in args["metadata"][path]:
                    requirement = _pypi_requirement(text, extra, terms, environment)
                    if requirement:
                        edges.append((requirement, name))
            if conflict or pending:
                break
        if not conflict and pending:
            return {"pending": pending}
        if not conflict and frontier:
            _pypi_error("PyPI dependency graph exceeded 128 levels")
        if not conflict:
            solution = {}
            for name, version in selected.items():
                markers = sorted(conditions[name])
                marker = "" if "" in markers else " or ".join(markers)
                if environment and marker and len(markers) > 1:
                    marker = "(" + marker + ")"
                solution[name + "/" + version] = marker
            return {"solution": solution}
        split = _pypi_split(conditions[conflict])
        if split:
            return {"split": split}
        # Skip decisions that cannot change the conflict. When a package runs
        # out of versions, earlier choices that ruled out any version matter.
        # A later decision can enable an extra on an earlier decision. Find
        # its requester before dropping any seemingly unrelated choices.
        causes = {conflict: True}
        pending_causes = [conflict]
        for _ in range(len(choices) + 1):
            if not pending_causes:
                break
            for parent in parents.get(pending_causes.pop(), {}):
                if parent not in causes:
                    causes[parent] = True
                    pending_causes.append(parent)
        for _ in range(len(choices)):
            choice = choices.pop()
            name = choice["name"]
            if name not in causes:
                continue
            causes.pop(name)
            causes.update(choice["rejected_by"])
            remaining = choice["versions"][1:]
            if name == conflict and not missing_extra and all([parent in selected.keys()[:len(choices)] for parent in parents.get(name, {})]):
                remaining = [v for v in remaining if _pypi_matches(_pypi_version(v), constraints[name])]
            if remaining:
                choices.append({"name": name, "versions": remaining, "rejected_by": causes})
                break
        if not choices:
            if missing_extra:
                repair = "Choose one of: " + ", ".join(sorted(available)) + "." if available else "Remove the extra from the requirement."
                _diagnostic_fail("python.extra", "requirements", conflict + "==" + selected[conflict] + " does not provide the extra '" + missing_extra + "'.", repair)
            where = " and ".join([" ".join(fact) for fact in environment]) or "Python 3.11+"
            _pypi_error("No compatible wheel for " + conflict + " on " + where + " satisfying " + args["manifest"].strip())
    _pypi_error("PyPI resolution exceeded 512 candidate combinations")

def _pypi_locked(args, solution):
    pins = {}
    for path, marker in solution.items():
        name, version = path.split("/")
        hashes = sorted(_unique([digest for group in args["releases"][name][version].values() for digest in group]))
        previous = args["previous"].get(name, {}).get(version)
        if previous and previous.get("hashes") != hashes:
            _pypi_error("Published wheel hashes changed for " + name + "==" + version)
        facts = {"hashes": hashes}
        if marker:
            facts["marker"] = marker
        pins.setdefault(name, {})[version] = facts
    pins["_project"] = {"member": {"sha256": _python_lock_checksum(args["manifest"], _python_pin_lines(pins))}}
    return _pypi_proposal(args["owner"], pins)
