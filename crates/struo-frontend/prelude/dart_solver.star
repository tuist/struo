def _pub_error(message):
    _diagnostic_fail("pub.resolution", "lock", message, "Check dependency and SDK constraints in pubspec.yaml and pubspec_overrides.yaml.")

def _pub_identifiers(text):
    return [(0, int(p)) if p.isdigit() else (1, p) for p in text.split(".")] if text else []

# Pub orders build suffixes too, so 1.0.0+10 follows 1.0.0+2.
def _pub_version(text):
    core, plus, build = text.partition("+")
    core, dash, pre = core.partition("-")
    numbers = core.split(".")
    if len(numbers) != 3 or not all([p.isdigit() for p in numbers]) or (plus and not build) or (dash and not pre):
        return None
    for suffix in [pre, build]:
        if suffix and ("" in suffix.split(".") or not all([c.isalnum() or c in "-." for c in suffix.elems()])):
            return None
    return ([int(p) for p in numbers], not pre, _pub_identifiers(pre), _pub_identifiers(build))

def _pub_range(text, sdk = False):
    if text == None or text == "any":
        return [] if not sdk else None
    if type(text) != "string" or not text.strip():
        return None
    bounds = []
    lower = None
    rest = text.strip()
    for _ in range(32):
        if not rest:
            break
        op = rest[:2] if rest[:2] in [">=", "<="] else (rest[0] if rest[0] in "<>^" else "")
        rest = rest[len(op):].lstrip()
        end = len(rest)
        for i, c in enumerate(rest.elems()):
            if c in "<> \t\n":
                end = i
                break
        value = _pub_version(rest[:end])
        rest = rest[end:].lstrip()
        if not value or (op == "^" and (bounds or rest)):
            return None
        if op in [">", ">=", "^", ""]:
            lower = value
        if op == "^":
            major, minor, _ = value[0]
            bounds.append((">=", value))
            value = ([major + 1, 0, 0] if major else [0, minor + 1, 0], True, [], [])
            op = "<"
        bounds.append((op, value))
    if rest or (sdk and (not lower or lower[0] < [2, 12, 0])):
        return None
    result = []
    for op, value in bounds:
        if sdk and op == "<" and value == ([3, 0, 0], False, [(0, 0)], []):
            value = ([3, 0, 0], True, [], [])
        if op == "<" and value[1] and not value[3] and not (lower and not lower[1] and lower[0] == value[0]):
            # Dart 3 accepts null-safe packages written before Dart 3 shipped.
            numbers = [4, 0, 0] if sdk and value[0] == [3, 0, 0] else value[0]
            value = (numbers, False, [], [])
        result.append((op, value))
    return result

def _pub_matches(version, bounds):
    if bounds == None or not version:
        return False
    for op, limit in bounds:
        if op == "" and version != limit:
            return False
        if op in ["<", "<="] and (version > limit or (op == "<" and version == limit)):
            return False
        if op in [">", ">="] and (version < limit or (op == ">" and version == limit)):
            return False
    return True

def _pub_constraint(spec):
    return spec.get("version") if type(spec) == "dict" else spec

def _pub_releases(args, name, data):
    if data.get("name") != name:
        _pub_error("Unexpected pub.dev response for " + name)
    sdk = _pub_version(args["sdk"])
    pins = args["pins"].get(name, {})
    update = args["update"]
    pin = pins.keys()[0] if len(pins) == 1 and name not in update and "*" not in update else None
    releases = {}
    order = []
    for release in data["versions"]:
        version = release["version"]
        if update.get(name) and version != update[name]:
            continue
        retained = version == pin
        if release.get("retracted") and not retained:
            continue
        manifest = release["pubspec"]
        env = manifest.get("environment") or {}
        if name not in args["overrides"] and ("flutter" in env or not _pub_matches(sdk, _pub_range(env.get("sdk"), sdk = True))):
            continue
        key = _pub_version(version)
        if not key or manifest.get("name") != name:
            continue
        deps = manifest.get("dependencies") or {}
        if any([n in args["paths"] or (type(s) == "dict" and ("path" in s or not _pub_public_source(n, s))) for n, s in deps.items() if n not in args["overrides"]]):
            continue
        releases[version] = [release["archive_sha256"], {n: _pub_constraint(s) for n, s in deps.items() if n not in args["overrides"]}]
        order.append((retained, key[1], key, version))
    return {"versions": [v for _, _, _, v in sorted(order)], "releases": releases, "pin": pin}

def _pub_solve(args, registry):
    frames = []
    selected = {}
    versions = {}
    ranges = {}
    work = 0
    roots = [(name, text, None) for name, specs in args["roots"].items() for text in specs]
    for retries in range(512):
        # Replay only surviving decisions. Each frame remembers which earlier
        # choices narrowed its domain, so exhausting it can retry those parents.
        pending = list(roots)
        for name, v in selected.items():
            pending.extend([(child, spec, name) for child, spec in registry[name]["releases"][v][1].items()])
        parents = {}
        domains = {}
        missing = {}
        causes = None
        for _ in range(len(registry) + 1):
            for name, text, parent in pending:
                work += 1
                if work > 2000000:
                    _pub_error("Dart resolution exceeded its work limit.")
                if text not in ranges:
                    ranges[text] = _pub_range(text)
                bounds = ranges[text]
                if bounds == None:
                    _pub_error("Invalid constraint for " + name + ": " + str(text))
                if name not in args["local"] and name not in registry:
                    missing[name] = True
                    continue
                fixed = args["local"].get(name) or selected.get(name)
                if fixed:
                    if not _pub_matches(_pub_version(fixed), bounds):
                        causes = {name: True, parent: True}
                        break
                    continue
                before = domains.get(name, registry[name]["versions"])
                work += len(before)
                choices = []
                for v in before:
                    if v not in versions:
                        versions[v] = _pub_version(v)
                    if _pub_matches(versions[v], bounds):
                        choices.append(v)
                if name not in domains or len(choices) < len(before):
                    parents.setdefault(name, {})[parent] = True
                if not choices:
                    causes = parents[name]
                    break
                domains[name] = choices
            if causes != None:
                break
            if not domains:
                return selected, sorted(missing), retries
            # Preserve compatible pins first. For new choices, let direct
            # dependencies constrain shared packages before choosing those.
            _, _, _, name = min([(options[-1] != registry[n]["pin"], n not in args["roots"], len(options), n) for n, options in domains.items()])
            choices = domains.pop(name)
            # Discard versions that contradict a decision already made, without
            # replaying the whole graph for each release of the same package.
            for _ in range(len(choices)):
                version = choices[-1]
                deps = registry[name]["releases"][version][1]
                rejected = False
                for child, spec in deps.items():
                    fixed = selected.get(child) or args["local"].get(child)
                    if not fixed and child not in domains:
                        continue
                    if spec not in ranges:
                        ranges[spec] = _pub_range(spec)
                    candidates = [fixed] if fixed else domains[child]
                    work += len(candidates)
                    if not any([_pub_matches(versions.get(v) or _pub_version(v), ranges[spec]) for v in candidates]):
                        if fixed:
                            parents[name][child] = True
                        else:
                            parents[name].update(parents[child])
                        rejected = True
                        break
                if not rejected:
                    break
                choices.pop()
            if not choices:
                causes = parents[name]
                name, text, parent = child, spec, name
                break
            selected[name] = choices.pop()
            frames.append({"key": name, "remaining": choices, "causes": parents.pop(name), "unexplained": False})
            pending = [(child, spec, name) for child, spec in deps.items()]
        if not _solver_backjump(frames, selected, causes):
            _pub_error("No compatible version of " + name + " for Dart " + args["sdk"] + " satisfying " + str(text) + " from " + (parent or "the workspace"))
    _diagnostic_fail("pub.retry_limit", "lock", "Dart resolution reached 512 retries while resolving " + name + " for " + (parent or "the workspace") + ".", "Narrow the version ranges in pubspec.yaml or restore known compatible struo.lock/pub pins and rerun `struo lock`.")
