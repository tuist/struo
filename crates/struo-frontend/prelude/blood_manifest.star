_BLOOD_WORD_CHARS = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_."

def _blood_manifest_fail(path, problem):
    _diagnostic_fail("blood.manifest", "resolver_inputs", "`" + path + "`: " + problem, ["Run `blood check` to see the compiler's own message, then fix `" + path + "`"])

# Tokens of the literal expressions Blood allows in `package.blood`,
# `workspace.blood` and `package.lock`: strings, words and brackets. Commas
# are optional between lines, so they carry no meaning and are dropped.
def _blood_manifest_tokens(path, source):
    tokens = []
    index = 0
    size = len(source)
    for _ in range(size + 1):
        if index >= size:
            break
        ch = source[index]
        if ch in " \t\r\n,":
            index += 1
        elif ch == "/" and source[index:index + 2] == "//":
            end = source.find("\n", index)
            index = size if end < 0 else end
        elif ch in "{}[]:":
            tokens.append((ch, ch))
            index += 1
        elif ch == "\"":
            end = index + 1
            for _ in range(size):
                if end >= size or source[end] in "\"\n":
                    break
                end += 2 if source[end] == "\\" else 1
            if end >= size or source[end] != "\"":
                _blood_manifest_fail(path, "a string is not closed")
            raw = source[index:end + 1]
            if "$" in raw:
                _blood_manifest_fail(path, "strings in a manifest cannot hold `$`")
            if "\\" in raw:
                decoded = json_decode(raw, capture_errors = True)
                if decoded["error"]:
                    _blood_manifest_fail(path, "Struo cannot read the escape in " + raw)
                tokens.append(("string", decoded["value"]))
            else:
                tokens.append(("string", raw[1:-1]))
            index = end + 1
        elif ch in _BLOOD_WORD_CHARS:
            end = index
            for _ in range(size):
                if end >= size or source[end] not in _BLOOD_WORD_CHARS:
                    break
                end += 1
            tokens.append(("word", source[index:end]))
            index = end
        else:
            _blood_manifest_fail(path, "unexpected `" + ch + "`")
    return tokens

# A constructor such as `Dep { name: "x" }` becomes a dict with its last name
# segment under "_tag"; a bare word such as `.Blood` becomes `{"_tag": "Blood"}`.
def _blood_manifest_parse(path, source, tag):
    tokens = _blood_manifest_tokens(path, source)
    stack = []
    result = []
    pending = None
    for index in range(len(tokens)):
        kind, text = tokens[index]
        following = tokens[index + 1][0] if index + 1 < len(tokens) else ""
        top = stack[-1] if stack else None
        naming = top != None and top["key"] == None and type(top["value"]) == "dict"
        if kind == "word" and naming:
            if following != ":":
                _blood_manifest_fail(path, "expected `:` after `" + text + "`")
            if text in top["value"]:
                _blood_manifest_fail(path, "`" + text + "` is set twice")
            top["key"] = text
            continue
        if kind == ":":
            if index == 0 or tokens[index - 1][0] != "word" or top == None or top["key"] != tokens[index - 1][1]:
                _blood_manifest_fail(path, "unexpected `:`")
            continue
        if kind == "word" and following == "{":
            pending = text.split(".")[-1]
            continue
        if kind == "{":
            if pending == None:
                _blood_manifest_fail(path, "expected a name such as `Dep` before `{`")
            stack.append({"value": {"_tag": pending}, "key": None})
            pending = None
            continue
        if naming and kind != "}":
            _blood_manifest_fail(path, "expected a field name")
        if kind == "[":
            stack.append({"value": [], "key": None})
            continue
        if kind in ["}", "]"]:
            if top == None or top["key"] != None or (kind == "}") != (type(top["value"]) == "dict"):
                _blood_manifest_fail(path, "unexpected `" + kind + "`")
            value = stack.pop()["value"]
        elif kind == "string":
            value = text
        elif text in ["true", "false"]:
            value = text == "true"
        else:
            value = {"_tag": text.split(".")[-1]}
        if not stack:
            result.append(value)
        elif type(stack[-1]["value"]) == "list":
            stack[-1]["value"].append(value)
        else:
            stack[-1]["value"][stack[-1]["key"]] = value
            stack[-1]["key"] = None
    if stack or pending != None or len(result) != 1 or type(result[0]) != "dict" or result[0]["_tag"] != tag:
        _blood_manifest_fail(path, "expected one complete `" + tag + " { ... }`")
    return result[0]

def _blood_strings(path, record, field):
    value = record.get(field, [])
    if type(value) != "list" or any([type(item) != "string" for item in value]):
        _blood_manifest_fail(path, "`" + field + "` must be a list of strings")
    return value

def _blood_dependencies(path, manifest, field):
    dependencies = []
    value = manifest.get(field, [])
    if type(value) != "list":
        _blood_manifest_fail(path, "`" + field + "` must be a list of `Dep`")
    for item in value:
        if type(item) != "dict" or item["_tag"] != "Dep" or type(item.get("name")) != "string":
            _blood_manifest_fail(path, "`" + field + "` must be a list of `Dep { name: ... }`")
        source = item.get("source", {"_tag": "Workspace"})
        kind = source["_tag"] if type(source) == "dict" else ""
        if kind not in ["Workspace", "Path", "Blood", "Git"]:
            _blood_manifest_fail(path, "Struo does not know the source of `" + item["name"] + "`")
        if item["name"] != "std":
            dependencies.append({"name": item["name"], "source": kind, "path": source.get("path", "")})
    return dependencies

_BLOOD_LINK_FIELDS = ["c_sources", "libs", "lib_dirs", "frameworks", "ld_flags"]

# What a package asks of the linker on each system. The compiler hands over the
# C sources with the program's intermediate code, but not these.
def _blood_link_specs(path, manifest):
    ffi = manifest.get("ffi")
    if type(ffi) == "dict" and ffi["_tag"] == "Some":
        ffi = ffi.get("value")
    if type(ffi) != "dict" or ffi["_tag"] != "Ffi":
        return {}
    specs = {}
    for section in ["common", "macos", "linux", "windows"]:
        link = ffi.get(section)
        if type(link) == "dict":
            spec = {field: _blood_strings(path, link, field) for field in _BLOOD_LINK_FIELDS}
            if any(spec.values()):
                specs[section] = spec
    return specs

def _blood_package(path, source):
    manifest = _blood_manifest_parse(path, source, "Package")
    if type(manifest.get("name")) != "string" or not manifest["name"]:
        _blood_manifest_fail(path, "`Package` needs a `name`")
    return {
        "name": manifest["name"],
        "entry": manifest.get("entry", ""),
        "toolchain": manifest.get("toolchain", ""),
        "deps": _blood_dependencies(path, manifest, "deps"),
        "test_deps": _blood_dependencies(path, manifest, "test_deps"),
        "batches": bool(manifest.get("batches")),
        "link": _blood_link_specs(path, manifest),
    }

def _blood_path(base, path):
    parts = [part for part in base.split("/") if part and part != "."]
    for part in path.split("/"):
        if part == "..":
            if not parts:
                return None
            parts.pop()
        elif part and part != ".":
            parts.append(part)
    return "/".join(parts)

def _blood_join(directory, name):
    return directory + "/" + name if directory else name

# The directories a workspace's `members` name, in the compiler's order. `dirs`
# holds every directory with a `package.blood`.
def _blood_members(path, patterns, dirs):
    members = []
    for pattern in patterns:
        deep = pattern == "**" or pattern.endswith("/**")
        shallow = pattern == "*" or pattern.endswith("/*")
        base = _blood_path("", pattern.rstrip("*") if deep or shallow else pattern)
        if base == None:
            _blood_manifest_fail(path, "member `" + pattern + "` is outside the workspace")
        if not deep and not shallow:
            if base not in dirs:
                _blood_manifest_fail(path, "member `" + pattern + "` has no `package.blood`")
            members.append(base)
            continue
        prefix = base + "/" if base else ""
        for directory in dirs:
            rest = directory[len(prefix):] if directory.startswith(prefix) else ""
            if rest and (deep or "/" not in rest) and not any([part.startswith(".") for part in rest.split("/")]):
                members.append(directory)
    return _unique(members)

# A parsed value as manifest text, for the fields Struo passes on to the
# compiler without a meaning of its own, such as `grants`.
def _blood_render(value):
    if type(value) == "bool":
        return "true" if value else "false"
    if type(value) == "list":
        return "[" + ", ".join([_blood_render(item) for item in value]) + "]"
    if type(value) != "dict":
        return json_encode(value)
    fields = [key + ": " + _blood_render(item) for key, item in value.items() if key != "_tag"]
    return value["_tag"] + " { " + ", ".join(fields) + " }" if fields else "." + value["_tag"]
