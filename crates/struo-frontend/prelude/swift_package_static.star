def _swiftpm_static_reject():
    fail("unsupported static Package.swift declaration")

def _swiftpm_static_tokens(source):
    if len(source) > 65536 or any([char not in "\n\t" and (char < " " or char > "~") for char in source.elems()]):
        return []
    tokens = []
    index = 0
    for _ in range(len(source)):
        if index >= len(source):
            break
        character = source[index]
        if character in " \t\r\n":
            index += 1
        elif source[index:index + 2] == "//":
            end = source.find("\n", index)
            index = len(source) if end < 0 else end + 1
        elif character == '"':
            end = source.find('"', index + 1)
            if end < 0:
                return []
            value = source[index + 1:end]
            if "\\" in value or any([char < " " or char > "~" for char in value.elems()]):
                return []
            tokens.append(("string", value))
            index = end + 1
        elif character in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_":
            end = index + 1
            for offset in range(index + 1, len(source)):
                if source[offset] not in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_0123456789":
                    break
                end = offset + 1
            tokens.append(("token", source[index:end]))
            index = end
        elif character in "[]():,.=":
            tokens.append(("token", character))
            index += 1
        else:
            return []
        if len(tokens) > 4096:
            return []
    return tokens + [("token", "EOF")]

def _swiftpm_literal_manifest(source):
    tokens = _swiftpm_static_tokens(source)
    prefix = ["import", "PackageDescription", "let", "package", "=", "Package", "("]
    if tokens[:len(prefix)] != [("token", word) for word in prefix] or tokens[-2] != ("token", ")"):
        return False
    # SwiftPM still parses and validates the full declaration on a miss.
    members = [
        "library", "executable", "target", "executableTarget", "testTarget", "systemLibrary", "binaryTarget",
        "package", "product", "byName", "exact", "upToNextMajor", "upToNextMinor", "macOS", "iOS", "tvOS",
        "watchOS", "visionOS", "linux", "windows", "android", "when", "define", "linkedLibrary", "linkedFramework",
        "process", "copy", "enableUpcomingFeature", "enableExperimentalFeature", "swiftLanguageMode", "v5", "v6",
        "static", "dynamic", "debug", "release",
    ]
    for i in range(len(prefix), len(tokens) - 1):
        kind, word = tokens[i]
        if kind == "string" or word in ["[", "]", "(", ")", ":", ",", ".", "true", "false", "nil"]:
            continue
        if tokens[i + 1] == ("token", ":"):
            continue
        if tokens[i - 1] != ("token", ".") or not (word in members or (word.startswith("v") and word[1:].replace("_", "").isdigit())):
            return False
    return True

def _swiftpm_static_take(tokens, cursor, expected):
    if tokens[cursor[0]][1] != expected or tokens[cursor[0]][0] != "token":
        _swiftpm_static_reject()
    cursor[0] += 1

def _swiftpm_static_value(tokens, cursor, depth = 0):
    if depth > 12:
        _swiftpm_static_reject()
    kind, value = tokens[cursor[0]]
    cursor[0] += 1
    if kind == "string":
        return value
    if value == "[":
        items = []
        for _ in range(len(tokens)):
            if tokens[cursor[0]] == ("token", "]"):
                cursor[0] += 1
                return items
            items.append(_swiftpm_static_value(tokens, cursor, depth + 1))
            if tokens[cursor[0]] != ("token", "]"):
                _swiftpm_static_take(tokens, cursor, ",")
        _swiftpm_static_reject()
    if value == ".":
        if tokens[cursor[0]][0] != "token" or tokens[cursor[0]][1] == "Package":
            _swiftpm_static_reject()
        value = tokens[cursor[0]][1]
        cursor[0] += 1
    elif value != "Package":
        _swiftpm_static_reject()
    _swiftpm_static_take(tokens, cursor, "(")
    args = {}
    positional = []
    order = []
    for _ in range(len(tokens)):
        if tokens[cursor[0]] == ("token", ")"):
            cursor[0] += 1
            return {"call": value, "args": args, "positional": positional, "order": order}
        if cursor[0] + 1 < len(tokens) and tokens[cursor[0] + 1] == ("token", ":"):
            key = tokens[cursor[0]][1]
            if tokens[cursor[0]][0] != "token" or key in args:
                _swiftpm_static_reject()
            cursor[0] += 2
            args[key] = _swiftpm_static_value(tokens, cursor, depth + 1)
            order.append(key)
        else:
            positional.append(_swiftpm_static_value(tokens, cursor, depth + 1))
            order.append("")
        if tokens[cursor[0]] != ("token", ")"):
            _swiftpm_static_take(tokens, cursor, ",")
    _swiftpm_static_reject()

def _swiftpm_static_call(value, names, fields):
    if type(value) != "dict" or value["call"] not in names or any([key not in fields for key in value["args"]]):
        _swiftpm_static_reject()
    ranks = [fields.index(key) if key else len(fields) for key in value["order"]]
    if ranks != sorted(ranks):
        _swiftpm_static_reject()
    return value["args"]

def _swiftpm_static_string(value):
    if type(value) != "string" or not value:
        _swiftpm_static_reject()
    return value

def _swiftpm_static_version(value):
    value = _swiftpm_static_string(value)
    parts = value.split(".")
    if len(parts) != 3 or any([not part or len(part) > 9 or any([char not in "0123456789" for char in part.elems()]) or (len(part) > 1 and part.startswith("0")) for part in parts]):
        _swiftpm_static_reject()
    return [int(part) for part in parts]

def _swiftpm_static_manifest(source):
    lines = source.split("\n")
    header = lines[0]
    if not header.startswith("// swift-tools-version:") or len(lines) < 2 or lines[1].strip() != "import PackageDescription":
        _swiftpm_static_reject()
    tools = header[len("// swift-tools-version:"):]
    supported = ["5." + str(minor) for minor in range(11)] + ["6." + str(minor) for minor in range(5)]
    if tools not in supported + [version + ".0" for version in supported]:
        _swiftpm_static_reject()
    modern = [int(part) for part in tools.split(".")[:2]] >= [5, 2]
    tokens = _swiftpm_static_tokens(source)
    if not tokens:
        _swiftpm_static_reject()
    cursor = [0]
    for token in ["import", "PackageDescription", "let", "package", "="]:
        _swiftpm_static_take(tokens, cursor, token)
    package = _swiftpm_static_value(tokens, cursor)
    if cursor[0] != len(tokens) - 1:
        _swiftpm_static_reject()
    attrs = _swiftpm_static_call(package, ["Package"], ["name", "products", "dependencies", "targets"])
    if package["positional"]:
        _swiftpm_static_reject()
    name = _swiftpm_static_string(attrs.get("name"))
    products = []
    targets = []
    for field, constructors, fields in [("products", ["library", "executable"], ["name", "targets"]), ("targets", ["target", "testTarget"], ["name", "dependencies"])]:
        if type(attrs.get(field, [])) != "list":
            _swiftpm_static_reject()
        for value in attrs.get(field, []):
            item = _swiftpm_static_call(value, constructors, fields)
            _swiftpm_static_string(item.get("name"))
            if value["positional"] or (field == "products" and "targets" not in item):
                _swiftpm_static_reject()
            for key in fields[1:]:
                if type(item.get(key, [])) != "list":
                    _swiftpm_static_reject()
                for entry in item.get(key, []):
                    _swiftpm_static_string(entry)
            if field == "products":
                products.append({"name": item["name"], "targets": item["targets"], "type": {"library": ["automatic"]} if value["call"] == "library" else {"executable": None}})
            else:
                targets.append({"name": item["name"], "type": "test" if value["call"] == "testTarget" else "regular", "dependencies": item.get("dependencies", [])})
    if modern:
        names = {target["name"]: True for target in targets}
        if len(names) != len(targets) or len({product["name"]: True for product in products}) != len(products):
            _swiftpm_static_reject()
        reachable = {target: True for product in products for target in product["targets"]}
        if any([target not in names for target in reachable]):
            _swiftpm_static_reject()
        for _ in range(len(targets)):
            previous = len(reachable)
            for target in targets:
                if target["name"] in reachable:
                    reachable.update({dependency: True for dependency in target["dependencies"] if dependency in names})
            if len(reachable) == previous:
                break
        if any([target["type"] != "test" and target["name"] not in reachable for target in targets]):
            _swiftpm_static_reject()
        for target in targets:
            target["dependencies"] = [{"byName": [dependency, None]} for dependency in target["dependencies"]]
    dependencies = []
    if type(attrs.get("dependencies", [])) != "list":
        _swiftpm_static_reject()
    for dependency in attrs.get("dependencies", []):
        entry = _swiftpm_static_call(dependency, ["package"], ["url", "from"])
        location = _swiftpm_static_string(entry.get("url"))
        if not location.startswith("https://") and not location.startswith("file:///"):
            _swiftpm_static_reject()
        if any([char in location for char in "%?#@ \t\r\n".elems()]) or any([part in [".", ".."] for part in location.split("/")]):
            _swiftpm_static_reject()
        components = location[len("file:///") if location.startswith("file:///") else len("https://"):].split("/")
        if len(components) < 2 or any([not part or any([char not in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._-" for char in part.elems()]) for part in components]):
            _swiftpm_static_reject()
        identity = location.rstrip("/").split("/")[-1]
        if identity.endswith(".git"):
            identity = identity[:-4]
        identity = identity.lower()
        requirement = None
        if "from" in entry and not dependency["positional"]:
            version = _swiftpm_static_version(entry["from"])
            requirement = {"range": [{"lowerBound": entry["from"], "upperBound": str(version[0] + 1) + ".0.0"}]}
        elif "from" not in entry and len(dependency["positional"]) == 1:
            constraint = dependency["positional"][0]
            _swiftpm_static_call(constraint, ["exact", "branch", "revision"], [])
            if len(constraint["positional"]) != 1:
                _swiftpm_static_reject()
            value = _swiftpm_static_string(constraint["positional"][0])
            if constraint["call"] == "exact":
                _swiftpm_static_version(value)
            requirement = {constraint["call"]: [value]}
        if requirement == None or not identity or any([existing["sourceControl"][0]["identity"] == identity for existing in dependencies]):
            _swiftpm_static_reject()
        native_location = {"local": [location[len("file://"):]]} if location.startswith("file:///") else {"remote": [{"urlString": location}]}
        dependencies.append({"sourceControl": [{"identity": identity, "location": native_location, "requirement": requirement}]})
    return {"name": name, "dependencies": dependencies, "products": products if modern else [], "targets": targets if modern else [], "toolsVersion": {"_version": tools if len(tools.split(".")) == 3 else tools + ".0"}}
