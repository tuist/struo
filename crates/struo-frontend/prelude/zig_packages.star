def _zig_zon_hex4(value):
    digits = "0123456789abcdef"
    return "".join([digits[(value // scale) % 16] for scale in [4096, 256, 16, 1]])

def _zig_zon_name_key(value):
    parts = []
    for ch in value.elems():
        code = ord(ch)
        if code < 128:
            parts.append("%25" if ch == "%" else ch)
            continue
        if code < 2048:
            octets = [192 + code // 64, 128 + code % 64]
        elif code < 65536:
            octets = [224 + code // 4096, 128 + (code // 64) % 64, 128 + code % 64]
        else:
            octets = [240 + code // 262144, 128 + (code // 4096) % 64, 128 + (code // 64) % 64, 128 + code % 64]
        parts.extend(["%" + _zig_zon_hex4(octet)[2:] for octet in octets])
    return "".join(parts)

def _zig_zon_decode_string(source, encoded = False):
    parts = []
    index = 1
    end = len(source) - 1
    for _ in range(len(source)):
        if index >= end:
            break
        ch = source[index:index + 1]
        index += 1
        if ch != "\\":
            parts.append(_zig_zon_name_key(ch))
            continue
        ch = source[index:index + 1]
        index += 1
        escapes = {"n": "\n", "r": "\r", "t": "\t", "\\": "\\", "\"": "\"", "'": "'"}
        if ch in escapes:
            parts.append(escapes[ch])
        elif ch == "x":
            value = source[index:index + 2]
            if len(value) != 2 or any([c not in "0123456789abcdefABCDEF" for c in value.elems()]):
                fail("invalid hexadecimal escape in build.zig.zon")
            byte = int(value, 16)
            parts.append(_zig_zon_name_key(json_decode("\"\\u" + _zig_zon_hex4(byte) + "\"")) if byte < 128 else "%" + value.lower())
            index += 2
        elif ch == "u" and source[index:index + 1] == "{":
            index += 1
            start = index
            for _ in range(len(source)):
                if index >= end or source[index:index + 1] == "}":
                    break
                index += 1
            value = source[start:index]
            significant = value.lstrip("0") or "0"
            if not value or len(significant) > 6 or any([c not in "0123456789abcdefABCDEF" for c in value.elems()]) or source[index:index + 1] != "}":
                fail("invalid Unicode escape in build.zig.zon")
            code = int(significant, 16)
            if code > 1114111 or (code >= 55296 and code <= 57343):
                fail("invalid Unicode scalar in build.zig.zon")
            if code <= 65535:
                unicode_json = "\\u" + _zig_zon_hex4(code)
            else:
                code -= 65536
                unicode_json = "\\u" + _zig_zon_hex4(55296 + code // 1024) + "\\u" + _zig_zon_hex4(56320 + code % 1024)
            parts.append(_zig_zon_name_key(json_decode("\"" + unicode_json + "\"")))
            index += 1
        else:
            fail("invalid string escape in build.zig.zon")
    value = "".join(parts)
    return value if encoded else percent_decode(value)

def _zig_zon_tokens(source, encoded_strings = False):
    tokens = []
    index = 0
    for _ in range(len(source) + 1):
        if index >= len(source):
            break
        ch = source[index:index + 1]
        if ch in [" ", "\t", "\r", "\n"]:
            index += 1
            continue
        if ch == "/" and index + 1 < len(source) and source[index + 1:index + 2] == "/":
            index += 2
            for _ in range(len(source) + 1):
                if index >= len(source) or source[index:index + 1] == "\n":
                    break
                index += 1
            continue
        if source[index:index + 2] == "\\\\":
            start = index
            for _ in range(len(source) + 1):
                if index >= len(source) or source[index:index + 1] == "\n":
                    break
                index += 1
            tokens.append({"kind": "multiline", "value": source[start:index], "start": start, "end": index})
            continue
        if ch in [".", "{", "}", "=", ",", "@"]:
            tokens.append({"kind": "punct", "value": ch, "start": index, "end": index + 1})
            index += 1
            continue
        if ch in ["\"", "'"]:
            delimiter = ch
            start = index
            index += 1
            escaped = False
            closed = False
            for _ in range(len(source) + 1):
                if index >= len(source):
                    break
                current = source[index:index + 1]
                index += 1
                if escaped:
                    escaped = False
                elif current == "\\":
                    escaped = True
                elif current == delimiter:
                    closed = True
                    break
            if not closed:
                fail("unterminated string in build.zig.zon")
            tokens.append({"kind": "string" if delimiter == "\"" else "char", "value": source[start:index], "encoded": encoded_strings, "start": start, "end": index})
            continue
        start = index
        for _ in range(len(source) + 1):
            if index >= len(source):
                break
            current = source[index:index + 1]
            if current in [" ", "\t", "\r", "\n", ".", "{", "}", "=", ",", "@", "\"", "'"]:
                break
            if current == "/" and index + 1 < len(source) and source[index + 1:index + 2] == "/":
                break
            index += 1
        if start == index:
            fail("unsupported token `" + ch + "` in build.zig.zon")
        tokens.append({"kind": "atom", "value": source[start:index], "start": start, "end": index})
    return tokens

def _zig_zon_token_value(token):
    if token["kind"] == "string":
        return _zig_zon_decode_string(token["value"], encoded = token.get("encoded", False))
    return token["value"]

def _zig_zon_field_at(tokens, index, encoded_name = False):
    if index >= len(tokens) or tokens[index]["kind"] != "punct" or tokens[index]["value"] != ".":
        return None
    index += 1
    if index < len(tokens) and tokens[index]["value"] == "@":
        index += 1
    if index >= len(tokens) or tokens[index]["kind"] not in ["atom", "string"]:
        return None
    if encoded_name:
        name = _zig_zon_decode_string(tokens[index]["value"], encoded = True) if tokens[index]["kind"] == "string" else _zig_zon_name_key(tokens[index]["value"])
    else:
        name = _zig_zon_token_value(tokens[index])
    return (name, index + 1)

def _zig_zon_struct_end(tokens, open_index):
    depth = 0
    for index in range(open_index, len(tokens)):
        value = tokens[index]["value"] if tokens[index]["kind"] == "punct" else ""
        if value == "{":
            depth += 1
        elif value == "}":
            depth -= 1
            if depth == 0:
                return index
    fail("unterminated struct in build.zig.zon")

def _zig_zon_scalar(tokens, index, end):
    if index >= end:
        return None
    token = tokens[index]
    if token["kind"] in ["string", "atom"]:
        if token["kind"] == "atom" and token["value"] == "true":
            return True
        if token["kind"] == "atom" and token["value"] == "false":
            return False
        return _zig_zon_token_value(token)
    if token["value"] == "." and index + 1 < end and tokens[index + 1]["kind"] in ["string", "atom"]:
        return _zig_zon_token_value(tokens[index + 1])
    return None

def _zig_zon_fields(tokens, start, end):
    fields = {}
    index = start
    for _ in range(len(tokens) + 1):
        if index >= end:
            break
        field = _zig_zon_field_at(tokens, index, encoded_name = True)
        if field == None:
            index += 1
            continue
        name, value_index = field
        if value_index >= end or tokens[value_index]["value"] != "=":
            index += 1
            continue
        value_index += 1
        value = _zig_zon_scalar(tokens, value_index, end) if name in ["name", "version", "fingerprint", "url", "hash", "path", "lazy"] else None
        if value != None:
            fields[name] = value
        if value_index + 1 < end and tokens[value_index]["value"] == "." and tokens[value_index + 1]["value"] == "{":
            index = _zig_zon_struct_end(tokens, value_index + 1) + 1
        else:
            index = value_index + 1
    return fields

def _zig_zon_members(tokens, open_index):
    end = _zig_zon_struct_end(tokens, open_index)
    members = {}
    index = open_index + 1
    for _ in range(len(tokens)):
        if index >= end:
            break
        start = index
        field = _zig_zon_field_at(tokens, index, encoded_name = True)
        if field == None or tokens[field[1]]["value"] != "=":
            fail("expected field assignment in build.zig.zon")
        name, equals = field
        if name in members:
            fail("duplicate field `" + name + "` in build.zig.zon")
        value_start = equals + 1
        index = value_start
        depth = 0
        for _ in range(len(tokens)):
            if index >= end:
                break
            token = tokens[index]
            value = token["value"] if token["kind"] == "punct" else ""
            if depth == 0 and value == ",":
                break
            if value == "{":
                depth += 1
            elif value == "}":
                depth -= 1
            index += 1
        if index == value_start:
            fail("missing value in build.zig.zon")
        comma = index if index < end else None
        members[name] = {"start": start, "value_start": value_start, "value_end": index, "comma": comma}
        index += 1
    return members

def _zig_zon_member_struct(tokens, member):
    start = member["value_start"]
    if tokens[start]["value"] != "." or tokens[start + 1]["value"] != "{" or _zig_zon_struct_end(tokens, start + 1) != member["value_end"] - 1:
        fail("expected dependency struct in build.zig.zon")
    return start + 1

def _zig_zon_named_struct(tokens, wanted):
    if len(tokens) < 3 or tokens[0]["value"] != "." or tokens[1]["value"] != "{":
        fail("build.zig.zon must contain a root struct")
    member = _zig_zon_members(tokens, 1).get(wanted)
    if member == None:
        return None
    open_index = _zig_zon_member_struct(tokens, member)
    return (open_index + 1, _zig_zon_struct_end(tokens, open_index))

def _zig_zon_dependencies(source):
    tokens = _zig_zon_tokens(source)
    bounds = _zig_zon_named_struct(tokens, "dependencies")
    if bounds == None:
        return {}
    dependencies = {}
    index = bounds[0]
    for _ in range(len(tokens) + 1):
        if index >= bounds[1]:
            break
        field = _zig_zon_field_at(tokens, index)
        if field == None:
            index += 1
            continue
        name, value_index = field
        if value_index + 2 >= bounds[1] or tokens[value_index]["value"] != "=" or tokens[value_index + 1]["value"] != "." or tokens[value_index + 2]["value"] != "{":
            index += 1
            continue
        open_index = value_index + 2
        close_index = _zig_zon_struct_end(tokens, open_index)
        dependencies[name] = _zig_zon_fields(tokens, open_index + 1, close_index)
        index = close_index + 1
    return dependencies

def _zig_zon_package_fields(source):
    tokens = _zig_zon_tokens(source)
    return _zig_zon_fields(tokens, 1, len(tokens) - 1)

def _zig_source_tokens(source):
    tokens = []
    index = 0
    length = len(source)
    for _ in range(length + 1):
        if index >= length:
            break
        ch = source[index]
        if ch in [" ", "\t", "\r", "\n"]:
            index += 1
            continue
        two = source[index:index + 2]
        if two == "//" or two == "\\\\":
            end = source.find("\n", index)
            index = length if end < 0 else end
            continue
        if ch == "\"" or ch == "'":
            index += 1
            value = []
            for _ in range(length + 1):
                if index >= length or source[index] == "\n":
                    break
                current = source[index]
                index += 1
                if current == "\\":
                    if index < length:
                        value.append(source[index])
                        index += 1
                elif current == ch:
                    break
                else:
                    value.append(current)
            tokens.append({"kind": "string" if ch == "\"" else "char", "value": "".join(value)})
            continue
        if ch in ["(", ")", "{", "}", "[", "]", ",", ".", "=", ";"]:
            tokens.append({"kind": "punct", "value": ch})
            index += 1
            continue
        start = index
        for _ in range(length + 1):
            if index >= length:
                break
            current = source[index]
            if current in [" ", "\t", "\r", "\n", "\"", "'", "(", ")", "{", "}", "[", "]", ",", ".", "=", ";"] or source[index:index + 2] == "//":
                break
            index += 1
        if start == index:
            index += 1
            continue
        tokens.append({"kind": "atom", "value": source[start:index]})
    return tokens

def _zig_token_is(tokens, index, value):
    return index < len(tokens) and tokens[index]["kind"] != "string" and tokens[index]["value"] == value

def _zig_build_module_root(tokens, start, end, receiver):
    # Returns the literal path of `.root_source_file = <receiver>.path("...")`,
    # "" when the module has no root source file, or None when the root is
    # not a literal path in this package.
    if not (_zig_token_is(tokens, start, ",") and _zig_token_is(tokens, start + 1, ".") and _zig_token_is(tokens, start + 2, "{")):
        return None
    depth = 0
    for index in range(start, end):
        value = tokens[index]["value"] if tokens[index]["kind"] == "punct" else ""
        if value in ["(", "{", "["]:
            depth += 1
        elif value in [")", "}", "]"]:
            depth -= 1
        if depth != 1 or not _zig_token_is(tokens, index, ".") or not _zig_token_is(tokens, index + 1, "root_source_file") or not _zig_token_is(tokens, index + 2, "="):
            continue
        value_end = index + 3
        nested = 0
        for cursor in range(index + 3, end):
            current = tokens[cursor]["value"] if tokens[cursor]["kind"] == "punct" else ""
            if current in ["(", "{", "["]:
                nested += 1
            elif current in [")", "}", "]"]:
                if nested == 0:
                    break
                nested -= 1
            elif current == "," and nested == 0:
                break
            value_end = cursor + 1
        expression = tokens[index + 3:value_end]
        if len(expression) == 1 and expression[0]["value"] == "null":
            return ""
        if len(expression) == 6 and _zig_token_is(expression, 0, receiver) and _zig_token_is(expression, 1, ".") and _zig_token_is(expression, 2, "path") and _zig_token_is(expression, 3, "(") and expression[4]["kind"] == "string" and _zig_token_is(expression, 5, ")"):
            return expression[4]["value"]
        return None
    return ""

def _zig_build_exported_modules(source):
    tokens = _zig_source_tokens(source)
    modules = []
    for index in range(1, len(tokens)):
        if not _zig_token_is(tokens, index, "addModule") or not _zig_token_is(tokens, index - 1, ".") or not _zig_token_is(tokens, index + 1, "("):
            continue
        if index + 2 >= len(tokens) or tokens[index + 2]["kind"] != "string":
            continue
        depth = 0
        end = len(tokens)
        for cursor in range(index + 1, len(tokens)):
            value = tokens[cursor]["value"] if tokens[cursor]["kind"] == "punct" else ""
            if value == "(":
                depth += 1
            elif value == ")":
                depth -= 1
                if depth == 0:
                    end = cursor
                    break
        modules.append({"name": tokens[index + 2]["value"], "root": _zig_build_module_root(tokens, index + 3, end, tokens[index - 2]["value"] if index >= 2 else "")})
    return modules

def _zig_package_module_root(ctx, record, package_name, files):
    default = record["source_root"] + "/src/root.zig"
    build_file = record["source_root"] + "/build.zig"
    source = files.get(build_file)
    if source == None:
        return default
    modules = [module for module in _zig_build_exported_modules(source) if module["root"] != ""]
    if len(modules) == 0:
        return default
    selected = None
    for wanted in [record["alias"], package_name]:
        matches = [module for module in modules if module["name"] == wanted]
        if len(matches) > 0:
            selected = matches[0]
            break
    repair = "set module_paths[\"" + record["alias"] + "\"] on `" + ctx["label"]["id"] + "` to the root source file of the module this project imports"
    if selected == None:
        if len(modules) > 1:
            fail(ctx["label"]["id"] + ": Zig package `" + record["alias"] + "` (" + build_file + ") exports several modules (" + ", ".join([module["name"] for module in modules]) + "); " + repair)
        selected = modules[0]
    if selected["root"] == None:
        fail(ctx["label"]["id"] + ": Zig package `" + record["alias"] + "` module `" + selected["name"] + "` in " + build_file + " has a computed root source file; " + repair)
    return _zig_normalize_package_path(record["source_root"] + "/" + selected["root"])

def _zig_normalize_package_path(path):
    normalized = []
    for part in path.replace("\\", "/").split("/"):
        if not part or part == ".":
            continue
        if part == "..":
            if len(normalized) == 0:
                fail("Zig package path `" + path + "` escapes the workspace")
            normalized.pop()
        else:
            normalized.append(part)
    return "/".join(normalized)

def _zig_package_source_root(manifest, alias, dependency, vendor_dir, package_paths, files):
    identity = dependency.get("hash") or dependency.get("path") or alias
    configured = package_paths.get(identity) or package_paths.get(alias)
    if configured:
        return _zig_normalize_package_path(configured)
    package_path = dependency.get("path")
    if package_path:
        return _zig_normalize_package_path(_parent_dir(manifest) + "/" + package_path)
    content_hash = dependency.get("hash") or ""
    by_hash = vendor_dir + "/" + content_hash
    by_alias = vendor_dir + "/" + alias
    if content_hash and by_hash + "/build.zig.zon" in files:
        return by_hash
    if content_hash and by_alias + "/build.zig.zon" not in files:
        return by_hash
    return by_alias

def _zig_package_identity(alias, dependency, source_root):
    return dependency.get("hash") or source_root or alias

def _zig_trim_trailing_slash(value):
    if _ends_with(value, "/"):
        return value[:len(value) - 1]
    return value

def _zig_package_target_name(alias, identity):
    return "zig-package-" + _zig_safe_name(alias + "-" + identity)

def _zig_package_is_source_only(dependency, manifest, files):
    # Zig names a package without build.zig.zon `N-V-<digest>`; such a
    # package carries files, such as C sources, but exports no Zig module.
    return (dependency.get("hash") or "").startswith("N-V-") and manifest not in files

def _zig_package_record(alias, dependency, manifest, vendor_dir, package_paths, files):
    source_root = _zig_package_source_root(manifest, alias, dependency, vendor_dir, package_paths, files)
    identity = _zig_package_identity(alias, dependency, source_root)
    return {
        "source_only": _zig_package_is_source_only(dependency, source_root + "/build.zig.zon", files),
        "alias": alias,
        "dependency": dependency,
        "identity": identity,
        "key": alias + "\x00" + identity,
        "manifest": source_root + "/build.zig.zon",
        "declared_in": _parent_dir(manifest),
        "source_root": source_root,
        "target_name": _zig_package_target_name(alias, identity),
    }

def _zig_package_dir(ctx, path):
    if path.startswith(".struo/"):
        return workspace_root() + "/" + path
    package = ctx["label"]["package"]
    return workspace_root() + "/" + "/".join([part for part in [package, path] if part])

def _zig_uri_scheme(url):
    colon = url.find(":")
    scheme = url[:colon].lower() if colon > 0 else ""
    letters = "abcdefghijklmnopqrstuvwxyz"
    return scheme if scheme and scheme[0] in letters and all([char in letters + "0123456789+-." for char in scheme.elems()]) else ""

def _zig_file_uri_path(url):
    path = url[url.find(":") + 1:].split("?")[0].split("#")[0]
    if path.startswith("//"):
        authority_end = path.find("/", 2)
        path = path[authority_end:] if authority_end >= 0 else ""
    if not path:
        _diagnostic_fail("zig_file_uri_path_required", "url", "A Zig file URI requires a nonempty path", "Use `file:relative/archive.tar.gz` or `file:///absolute/archive.tar.gz`")
    return percent_decode(path)

def _zig_fetch_location(ctx, record):
    url = record["dependency"]["url"]
    if _zig_uri_scheme(url) != "file":
        return url
    path = _zig_file_uri_path(url)
    if path.startswith("/") or (len(path) > 1 and path[1] == ":"):
        return path
    package = "" if record["declared_in"].startswith(".struo/") else ctx["label"]["package"]
    path = _zig_normalize_package_path("/".join([package, record["declared_in"], path]))
    return "./" + path

def _zig_materialized_record(ctx, record, files):
    dependency = record["dependency"]
    url = dependency.get("url") or ""
    pinned = dependency.get("hash") or ""
    if url and not pinned:
        _diagnostic_fail("zig_dependency_pin_required", "manifest", "Zig dependency `" + record["alias"] + "` in " + (record["declared_in"] + "/" if record["declared_in"] else "") + "build.zig.zon has a url but no hash", "Build a `zig_dependency_update` target, or run `zig fetch " + url + "` from its declaring package and add the printed value as its `.hash` field")
    if record["manifest"] in files:
        return record
    if dependency.get("path"):
        return _zig_read_package_files(ctx, record, files)
    if not url or not pinned:
        return record
    if host_path_exists(_zig_package_dir(ctx, record["source_root"])):
        return _zig_read_package_files(ctx, record, files)
    if dependency.get("lazy"):
        return None
    return record

def _zig_read_package_files(ctx, record, files):
    for name in ["build.zig.zon", "build.zig"]:
        path = record["source_root"] + "/" + name
        absolute = _zig_package_dir(ctx, path)
        if path not in files and host_file_exists(absolute):
            files[path] = host_file_read(absolute)
    record = dict(record)
    record["source_only"] = _zig_package_is_source_only(record["dependency"], record["manifest"], files)
    return record

def _zig_materialize_packages(ctx, manifest, direct, vendor_dir, package_paths, files):
    queue = []
    seen = {}
    for alias, dependency in direct.items():
        record = _zig_materialized_record(ctx, _zig_package_record(alias, dependency, manifest, vendor_dir, package_paths, files), files)
        if record != None and record["source_root"] not in seen:
            seen[record["source_root"]] = True
            queue.append(record)
    cursor = 0
    for _ in range(10000):
        if cursor >= len(queue):
            break
        record = queue[cursor]
        cursor += 1
        source = files.get(record["manifest"])
        if source == None:
            continue
        for child_alias, child_dependency in _zig_zon_dependencies(source).items():
            child = _zig_materialized_record(ctx, _zig_package_record(child_alias, child_dependency, record["manifest"], vendor_dir, package_paths, files), files)
            if child != None and child["source_root"] not in seen:
                seen[child["source_root"]] = True
                queue.append(child)
                if len(queue) > 10000:
                    fail(ctx["label"]["id"] + ": Zig dependency graph exceeds the package limit of 10000")
    if cursor < len(queue):
        fail(ctx["label"]["id"] + ": Zig dependency graph exceeds the package limit of 10000")

def _zig_dependency_inventory(ctx, record, fields):
    root = record["source_root"]
    if not root.startswith(".struo/"):
        root = "/".join([part for part in [ctx["label"]["package"], root] if part])
    source = record.get("verified_identity") or ("path:" + root)
    return _dependency_inventory_record(ctx, "zig.v1", "zig", fields.get("name") or record["alias"],
        fields.get("version") or "", source = source)

def _zig_dependency_resolver_impl(ctx):
    attrs = ctx["attr"]
    files = dict(ctx["files"])
    manifest = attrs.get("manifest") or "build.zig.zon"
    source = files.get(manifest)
    if source == None:
        fail(ctx["label"]["id"] + ": Zig dependency manifest `" + manifest + "` is not declared in resolver_inputs, or srcs when resolver_inputs is omitted")
    direct = _zig_zon_dependencies(source)
    selected = attrs.get("packages") or []
    for alias in selected:
        if alias not in direct:
            fail(ctx["label"]["id"] + ": unknown Zig dependency `" + alias + "`; packages must name one of " + ", ".join(sorted(direct)))
    if selected:
        direct = {alias: dependency for alias, dependency in direct.items() if alias in selected}
    vendor_dir = _zig_trim_trailing_slash(attrs.get("vendor_dir") or "zig-pkg")
    if vendor_dir == "zig-pkg":
        return _zig_graph_dependencies(ctx, manifest, files, direct)
    package_paths = attrs.get("package_paths") or {}
    module_paths = attrs.get("module_paths") or {}
    package_deps = attrs.get("package_deps") or {}
    used_package_deps = {}
    source_only = {}
    # Discover eager packages first so a lazy edge promoted elsewhere is
    # present even when that edge precedes its eager occurrence.
    _zig_materialize_packages(ctx, manifest, direct, vendor_dir, package_paths, files)
    queue = []
    queued = {}
    root_names = []
    root_inventories = []
    for alias, dependency in direct.items():
        record = _zig_materialized_record(ctx, _zig_package_record(alias, dependency, manifest, vendor_dir, package_paths, files), files)
        if record == None:
            continue
        record["target_name"] += "-" + content_digest(ctx["label"]["id"], "sha256")[:16]
        if record["source_only"]:
            source_only[alias] = True
            source_only[record["identity"]] = True
            root_inventories.append(_zig_dependency_inventory(ctx, record, {}))
        if record["key"] in queued or record["source_only"]:
            continue
        queued[record["key"]] = True
        queue.append(record)
        root_names.append(record["target_name"])

    targets = []
    cursor = 0
    package_limit = 10000
    for _ in range(package_limit):
        if cursor >= len(queue):
            break
        record = queue[cursor]
        cursor += 1
        child_source = files.get(record["manifest"])
        if child_source == None:
            fail(ctx["label"]["id"] + ": materialized Zig package `" + record["alias"] + "` must declare `" + record["manifest"] + "` in resolver_inputs, or srcs when resolver_inputs is omitted")
        child_dependencies = _zig_zon_dependencies(child_source)
        child_fields = _zig_zon_package_fields(child_source)
        deps = []
        inventories = []
        import_names = {}
        for child_alias, child_dependency in child_dependencies.items():
            child = _zig_materialized_record(ctx, _zig_package_record(child_alias, child_dependency, record["manifest"], vendor_dir, package_paths, files), files)
            if child == None:
                continue
            child["target_name"] += "-" + content_digest(ctx["label"]["id"], "sha256")[:16]
            if child["source_only"]:
                source_only[child_alias] = True
                source_only[child["identity"]] = True
                inventories.append(_zig_dependency_inventory(ctx, child, {}))
                continue
            deps.append("./" + child["target_name"])
            import_names[child["target_name"]] = child_alias
            if child["key"] not in queued:
                if len(queue) >= package_limit:
                    fail(ctx["label"]["id"] + ": Zig dependency graph exceeds the package limit of " + str(package_limit) + " while expanding `" + child["alias"] + "`")
                queued[child["key"]] = True
                queue.append(child)
        dependency = record["dependency"]
        for key in _unique([record["identity"], record["alias"]]):
            if key in package_deps:
                used_package_deps[key] = True
                for label in package_deps[key]:
                    deps.append(label if "/" in label else "./" + label)
        deps = _unique(deps)
        main = module_paths.get(record["identity"]) or module_paths.get(record["alias"]) or _zig_package_module_root(ctx, record, child_fields.get("name") or record["alias"], files)
        source_globs = [
            record["source_root"] + "/**/*",
        ]
        target_attrs = {
            "main": main,
            "_dependency_inventory": _zig_dependency_inventory(ctx, record, child_fields),
            "_dependency_inventories": inventories,
            "import_name": record["alias"],
            "import_names": import_names,
            "package_name": child_fields.get("name") or record["alias"],
            "package_version": child_fields.get("version") or "",
            "package_fingerprint": str(child_fields.get("fingerprint") or ""),
            "source_root": record["source_root"],
            "source_url": dependency.get("url") or "",
            "source_hash": dependency.get("hash") or "",
            "source_path": dependency.get("path") or "",
            "lazy": dependency.get("lazy") or False,
        }
        targets.append({
            "name": record["target_name"],
            "kind": "zig_package",
            "deps": deps,
            "srcs": source_globs,
            "attrs": target_attrs,
        })
    for key in package_deps.keys():
        if key not in used_package_deps and key in source_only:
            fail(ctx["label"]["id"] + ": package_deps key `" + key + "` names a Zig package without build.zig.zon, which has no Zig module; declare a c_library over its files instead")
        if key not in used_package_deps:
            fail(ctx["label"]["id"] + ": package_deps key `" + key + "` does not match the alias or content hash of any resolved Zig package")
    if cursor < len(queue):
        fail(ctx["label"]["id"] + ": Zig dependency graph expansion stopped before package `" + queue[cursor]["alias"] + "`; the graph exceeds the package limit of " + str(package_limit))
    return {
        "targets": targets,
        "roots": root_names,
        "attrs": {"_root_packages": root_names, "_dependency_inventory": _dependency_inventory_record(ctx, "zig.v1"), "_dependency_inventories": root_inventories},
    }

def _zig_package_impl(ctx):
    sources = _zig_attr(ctx, "_source_files", [])
    if ctx["capability"] == "metadata":
        return {"affected_inputs": _unique(sources + _zig_source_inputs(ctx, _zig_main(ctx, "")))}
    provider = _zig_library_impl(ctx)
    context = provider["module_context"]
    mappings = {mapping["import_name"]: mapping for mapping in context["deps"]}
    context["deps"] = [mappings[name] for name in sorted(mappings)]
    source_root = _package_relative(ctx, _zig_attr(ctx, "source_root", ""))
    identity = _zig_attr(ctx, "source_hash", "") or source_root
    verified_identity = _zig_attr(ctx, "_verified_identity", "") or source_root
    main = context["main"][len(source_root) + 1:] if context["main"].startswith(source_root + "/") else context["main"]
    canonical = "struo_package_" + content_digest(_json_encode({"package": verified_identity, "main": main, "deps": context["deps"], "zigopts": context["zigopts"]}), "sha256")
    context["canonical_name"] = canonical
    provider["canonical_name"] = canonical
    provider["transitive_sources"] = _unique(provider["transitive_sources"] + sources)
    provider["affected_inputs"] = _unique(provider["affected_inputs"] + sources)
    provider["package_name"] = _zig_attr(ctx, "package_name", "")
    provider["package_version"] = _zig_attr(ctx, "package_version", "")
    provider["package_fingerprint"] = _zig_attr(ctx, "package_fingerprint", "")
    provider["source_url"] = _zig_attr(ctx, "source_url", "")
    provider["source_hash"] = _zig_attr(ctx, "source_hash", "")
    provider["source_path"] = _zig_attr(ctx, "source_path", "")
    module_names = _zig_attr(ctx, "_module_names", [])
    module_name = provider["import_name"] if provider["import_name"] in module_names else provider["package_name"] if provider["package_name"] in module_names else module_names[0] if len(module_names) == 1 else ""
    own = {"identity": identity, "label_id": provider["label_id"], "context": context, "module_names": module_names, "module_name": module_name, "package_name": provider["package_name"]}
    contexts = {_json_encode([identity, canonical, context["import_name"]]): own}
    for dependency in ctx["deps"]:
        for entry in dependency.get("package_contexts") or []:
            key = _json_encode([entry["identity"], entry["context"]["canonical_name"], entry["context"]["import_name"]])
            contexts[key] = entry
        if len(contexts) > 10000:
            fail(ctx["label"]["id"] + ": Zig dependency graph exceeds the package context limit of 10000")
    provider["package_contexts"] = contexts.values()
    return provider

def _zig_graph_options(ctx):
    return {
        "zig": ctx["attr"].get("zig") or "",
        "module_paths": ctx["attr"].get("module_paths") or {},
        "package_paths": ctx["attr"].get("package_paths") or {},
        "package_deps": ctx["attr"].get("package_deps") or {},
    }

def _zig_graph_record(ctx, alias, dependency, manifest, options, files):
    record = _zig_package_record(alias, dependency, manifest, "zig-pkg", options["package_paths"], files)
    if dependency.get("url"):
        location = _zig_fetch_location(ctx, record)
        record["key"] += "\x00" + location
        record["target_name"] += "-" + content_digest(location, "sha256")[:16]
    record["target_name"] += "-" + content_digest(ctx["label"]["id"], "sha256")[:16]
    return record

def _zig_graph_dependencies(ctx, manifest, files, dependencies):
    options = _zig_graph_options(ctx)
    selected = ctx["attr"].get("packages") or []
    records = []
    for alias, dependency in dependencies.items():
        if not selected and dependency.get("lazy"):
            continue
        records.append(_zig_graph_record(ctx, alias, dependency, manifest, options, files))
    result = _zig_graph_packages(ctx, records, files, options)
    roots = [record["target_name"] for record in records if not record["source_only"]]
    result["roots"] = roots + [_zig_graph_source(ctx, record, options)["name"] for record in records if record["source_only"]]
    result["attrs"] = {"_root_packages": roots, "_dependency_inventory": _dependency_inventory_record(ctx, "zig.v1"), "_lazy_packages": {alias: dependency["hash"] for alias, dependency in dependencies.items() if not selected and dependency.get("lazy") and dependency.get("hash")}}
    return result

def _zig_graph_source(ctx, record, options):
    location = _zig_fetch_location(ctx, record)
    pin = record["dependency"].get("hash") or ""
    inputs = []
    local = _zig_package_dir(ctx, record["source_root"])
    if not record.get("producer_root") and host_path_exists(local):
        location = "file:" + record["source_root"]
        inputs = [record["source_root"] + "/**/*"]
    attrs = {"url": location, "hash": pin, "zig": options["zig"]}
    if record["source_only"]:
        attrs["_dependency_inventory"] = _zig_dependency_inventory(ctx, dict(record, verified_identity = pin), {})
    if not pin:
        attrs.update({"_dependency_alias": record["alias"], "_declaring_manifest": record["declared_in"] + "/build.zig.zon" if record["declared_in"] else "build.zig.zon"})
    return {
        "name": "zig-source-" + _zig_safe_name(pin or "unpinned-" + record["alias"]) + "-" + content_digest(location + "\x00" + ctx["label"]["id"], "sha256")[:16],
        "kind": "zig_package_source",
        "srcs": inputs,
        "dependencies": {"sources": record.get("archive_producers", [])},
        "attrs": attrs,
    }

def _zig_graph_packages_round(ctx, records, files, options, ready, lazy_ready):
    queue = list(records)
    queued = {record["key"]: True for record in records}
    seen = {}
    pending = {}
    targets = []
    unsettled = {}
    cursor = 0
    for _ in range(10000):
        if cursor >= len(queue):
            break
        record = queue[cursor]
        cursor += 1
        if record["key"] in seen:
            continue
        dependency = record["dependency"]
        if dependency.get("url") and not record.get("producer_root"):
            acquisition = _zig_graph_source(ctx, record, options)
            name = acquisition["name"]
            materialized = ready.get(name)
            if materialized == None:
                pending[name] = acquisition
                continue
            record = dict(record)
            record.update(materialized)
        seen[record["key"]] = record
        if record["source_only"]:
            continue
        if not record.get("producer_root"):
            record = _zig_read_package_files(ctx, record, files)
            seen[record["key"]] = record
        source = files.get(record["manifest"])
        if source == None:
            fail(ctx["label"]["id"] + ": missing Zig package manifest `" + record["manifest"] + "`")
        fields = _zig_zon_package_fields(source)
        deps = []
        producers = list(record.get("producers", []))
        names = {}
        for alias, child_dependency in _zig_zon_dependencies(source).items():
            if child_dependency.get("lazy"):
                unsettled[record["target_name"]] = True
                identity = child_dependency.get("hash") or _zig_package_source_root(record["manifest"], alias, child_dependency, "zig-pkg", options["package_paths"], files)
                available = lazy_ready.get(identity)
                if available == None:
                    continue
                child = _zig_package_record(alias, child_dependency, record["manifest"], "zig-pkg", options["package_paths"], files)
                child["key"] += "\x00lazy\x00" + available["key"]
                child["target_name"] += "-" + content_digest(ctx["label"]["id"] + "\x00" + child["key"], "sha256")[:16]
                for field in ["source_root", "manifest", "producer_root", "producer_identity", "verified_identity", "producers", "source_files", "acquisition_name"]:
                    if field in available:
                        child[field] = available[field]
            else:
                child = _zig_graph_record(ctx, alias, child_dependency, record["manifest"], options, files)
            if not child_dependency.get("lazy") and child_dependency.get("url") and record.get("producer_root"):
                location = _zig_fetch_location(ctx, child)
                if location.startswith("./"):
                    if not location[2:].startswith(record["producer_root"] + "/"):
                        fail(ctx["label"]["id"] + ": Zig file dependency `" + alias + "` escapes its verified package source tree")
                    child["archive_producers"] = record.get("producers", [])
            if not child_dependency.get("lazy") and child_dependency.get("path") and record.get("producer_root"):
                producer_root = record["producer_root"]
                if child["source_root"] != producer_root and not child["source_root"].startswith(producer_root + "/"):
                    fail(ctx["label"]["id"] + ": Zig path dependency `" + alias + "` escapes its verified package source tree")
                child["producer_root"] = producer_root
                child["producer_identity"] = record["producer_identity"]
                child["verified_identity"] = record["producer_identity"] + "/" + child["source_root"][len(producer_root) + 1:]
                child["producers"] = record.get("producers", [])
                child["source_files"] = record.get("source_files", [])
            if child["source_only"]:
                producers.append("./" + (child.get("acquisition_name") or _zig_graph_source(ctx, child, options)["name"]))
            else:
                deps.append("./" + child["target_name"])
                names[child["target_name"]] = alias
            if child["key"] not in queued:
                queued[child["key"]] = True
                queue.append(child)
        for key in _unique([record["identity"], record["alias"]]):
            deps.extend([label if "/" in label else "./" + label for label in options["package_deps"].get(key) or []])
        main = options["module_paths"].get(record["identity"]) or options["module_paths"].get(record["alias"]) or _zig_package_module_root(ctx, record, fields.get("name") or record["alias"], files)
        if record.get("producer_root") and not main.startswith(record["producer_root"] + "/") and not (options["module_paths"].get(record["identity"]) or options["module_paths"].get(record["alias"])):
            fail(ctx["label"]["id"] + ": Zig module root for `" + record["alias"] + "` escapes its verified package source tree")
        source_files = [path for path in record.get("source_files", []) if path.startswith(record["source_root"] + "/")]
        owner_prefix = "../" * len(ctx["label"]["package"].split("/")) if ctx["label"]["package"] else ""
        target = {
            "name": record["target_name"],
            "kind": "zig_package",
            "deps": _unique(deps),
            "dependencies": {"sources": _unique(producers)},
            "srcs": [] if record.get("producer_root") else [record["source_root"] + "/**/*"],
            "attrs": {
                "main": main,
                "_dependency_inventory": _zig_dependency_inventory(ctx, record, fields),
                "_source_files": source_files,
                "_module_names": [module["name"] for module in _zig_build_exported_modules(files.get(record["source_root"] + "/build.zig") or "") if module["root"] != ""],
                "import_name": record["alias"],
                "import_names": names,
                "package_name": fields.get("name") or record["alias"],
                "package_version": fields.get("version") or "",
                "package_fingerprint": str(fields.get("fingerprint") or ""),
                "source_root": record["source_root"],
                "_verified_identity": record.get("verified_identity", ""),
                "source_url": dependency.get("url") or "",
                "source_hash": dependency.get("hash") or "",
                "source_path": dependency.get("path") or "",
                "lazy": dependency.get("lazy") or False,
            },
        }
        if record.get("producer_root"):
            target["attrs"]["_affected_srcs"] = [owner_prefix + path for path in source_files]
        targets.append(target)
    if cursor < len(queue):
        fail(ctx["label"]["id"] + ": Zig dependency graph exceeds the package limit of 10000")
    return {"targets": targets, "pending": pending, "unsettled": unsettled, "known": {record["identity"]: record for record in seen.values()}}

def _zig_graph_stable_packages(result):
    targets = {target["name"]: target for target in result["targets"]}
    unsettled = dict(result["unsettled"])
    parents = {}
    for name, target in targets.items():
        for dependency in target["deps"]:
            child = dependency[2:] if dependency.startswith("./") else dependency
            if child in targets:
                parents.setdefault(child, []).append(name)
            elif child.startswith("zig-package-"):
                unsettled[name] = True
        for producer in target["dependencies"]["sources"]:
            if producer.removeprefix("./") in result["pending"]:
                unsettled[name] = True
    queue = list(unsettled)
    for index in range(len(targets)):
        if index >= len(queue):
            break
        for parent in parents.get(queue[index], []):
            if parent not in unsettled:
                unsettled[parent] = True
                queue.append(parent)
    return [target for target in result["targets"] if target["name"] not in unsettled]

def _zig_graph_packages(ctx, records, files, options, ready = None, round = 0, published = None):
    ready = ready or {}
    published = dict(published or {})
    result = _zig_graph_packages_round(ctx, records, files, options, ready, {})
    if not result["pending"]:
        result = _zig_graph_packages_round(ctx, records, files, options, ready, result["known"])
        if result["pending"]:
            fail("settled Zig lazy aliases requested new acquisition")
        return {"targets": [target for target in result["targets"] if target["name"] not in published]}
    pending = result["pending"]
    stable = [target for target in _zig_graph_stable_packages(result) if target["name"] not in published]
    for target in stable:
        published[target["name"]] = True
    promises = {record["target_name"]: "zig_package" for record in records if not record["source_only"] and record["target_name"] not in published}
    if not promises:
        return {"targets": stable + pending.values()}
    after = ["./" + name for name in sorted(pending)]
    return {
        "targets": stable + pending.values(),
        "deferred": [defer_graph(
            key = "zig-closure-" + ctx["label"]["name"] + "-" + str(round),
            after = after,
            after_any = True,
            implementation = "zig_expand_package",
            promises = promises,
            args = {"records": records, "files": files, "options": options, "ready": ready, "round": round + 1, "published": published, "pending": {name: target["attrs"]["hash"] for name, target in pending.items()}},
            read = {producer: ["build.zig.zon", "build.zig", "**/build.zig.zon", "**/build.zig"] for producer in after},
        )],
    }

def zig_expand_package(ctx):
    args = ctx["args"]
    files = dict(args["files"])
    ready = dict(args["ready"])
    for name, pin in args["pending"].items():
        producer = "/".join([part for part in [ctx["label"]["package"], name] if part])
        if producer not in ctx["inputs"]:
            continue
        for tree in ctx["inputs"][producer]:
            root = tree["output"]
            if not _ends_with(root, "/zig-pkg/" + pin):
                continue
            for path, contents in tree["files"].items():
                files[root + "/" + path] = contents
            ready[name] = {
                "source_root": root,
                "manifest": root + "/build.zig.zon",
                "producer_root": root,
                "producer_identity": pin,
                "verified_identity": pin,
                "producers": [producer],
                "source_files": [root + "/" + path for path in tree["entries"]],
                "acquisition_name": name,
            }
        if name not in ready:
            fail("verified Zig package output is missing for " + pin)
    return _zig_graph_packages(ctx, args["records"], files, args["options"], ready, args["round"], args.get("published"))

def _zig_package_source_impl(ctx):
    pin = ctx["attr"]["hash"]
    if not pin:
        fail(ctx["label"]["id"] + ": Zig dependency `" + ctx["attr"]["_dependency_alias"] + "` in " + ctx["attr"]["_declaring_manifest"] + " has a url but no hash; build a `zig_dependency_update` target to propose native pins, or run `zig fetch " + ctx["attr"]["url"] + "` and add the printed value as its `.hash` field")
    if not pin or "/" in pin or "\\" in pin or pin in [".", ".."]:
        fail(ctx["label"]["id"] + ": invalid Zig package hash")
    return _zig_package_fetch(ctx, pin)

def _zig_package_fetch(ctx, pin, save = False):
    configured = _zig_attr(ctx, "zig", "")
    zig = configured if configured else host_which("zig")
    identity = "struo.zig.fetch.v1\x00" + zig + "\x00" + host_file_sha256(zig)
    project = ctx["build_dir"] + "/fetch"
    build = project + "/build.zig"
    output = declare_output("fetch/build.zig.zon") if save else declare_output("fetch/zig-pkg/" + pin)
    location = _zig_fetch_location(ctx, {"dependency": {"url": ctx["attr"]["url"]}, "declared_in": ""})
    inputs = [build] + _zig_globs(ctx["srcs"])
    absolute = workspace_root() + "/" + location[2:] if location.startswith("./") else location
    if save and absolute.startswith(workspace_root() + "/") and host_file_exists(absolute):
        snapshot = declare_output("source/archive-" + location.split("/")[-1])
        copy_path(_zig_normalize_package_path(absolute[len(workspace_root()) + 1:]), snapshot)
        inputs = [build, snapshot]
        location = "./" + snapshot
    if location.startswith("./"):
        inputs.append(location[2:])
        location = "../" * len(project.split("/")) + location[2:]
    write_path(build, "pub fn build(_: *@import(\"std\").Build) void {}\n")
    run_action(
        argv = [zig, "fetch", "--global-cache-dir", ".cache"] + (["--save=source"] if save else []) + [location],
        cwd = project,
        inputs = inputs,
        outputs = [output],
        clean_paths = [project + "/zig-pkg", project + "/.cache"] + ([project + "/build.zig.zon"] if save else []),
        create_dirs = [project],
        sandbox = "copied-inputs",
        cacheable = bool(pin),
        toolchain_identity = identity + "\x00fetch\x00" + pin,
        identifier = "zig-fetch:" + pin,
        display_name = "Fetch Zig package · " + pin,
    )
    return {"label_id": ctx["label"]["id"], "artifact_root": output}

def _zig_dependencies_impl(ctx):
    roots = _zig_attr(ctx, "_root_packages", [])
    modules = []
    known = {}
    for dep in ctx["deps"]:
        for entry in dep.get("package_contexts") or []:
            known[entry["identity"]] = True
            known[entry["context"]["import_name"]] = True
        label = dep.get("label_id") or ""
        short = label.split("/")[len(label.split("/")) - 1] if label else ""
        if short in roots:
            modules.append(dep)
    for key in _zig_attr(ctx, "package_deps", {}).keys():
        if key not in known:
            fail(ctx["label"]["id"] + ": package_deps key `" + key + "` does not match the alias or content hash of any resolved Zig module; source-only packages have no Zig module")
    for alias, identity in _zig_attr(ctx, "_lazy_packages", {}).items():
        for module in list(modules):
            matches = []
            for entry in module.get("package_contexts") or []:
                if entry["identity"] != identity:
                    continue
                configured = _zig_attr(ctx, "module_paths", {}).get(identity) or _zig_attr(ctx, "module_paths", {}).get(alias)
                if configured:
                    if _package_relative(ctx, configured) == entry["context"]["main"]:
                        matches.append(entry)
                    continue
                names = entry["module_names"]
                wanted = alias if alias in names else entry["package_name"] if entry["package_name"] in names else names[0] if len(names) == 1 else ""
                if not names or wanted == entry["module_name"]:
                    matches.append(entry)
            if matches:
                promoted = dict(module)
                promoted["import_name"] = alias
                promoted["label_id"] = matches[0]["label_id"]
                promoted["module_context"] = dict(matches[0]["context"])
                promoted["module_context"]["import_name"] = alias
                promoted["canonical_name"] = matches[0]["context"]["canonical_name"]
                promoted["main"] = matches[0]["context"]["main"]
                modules.append(promoted)
                break
    return {
        "label_id": ctx["label"]["id"],
        "zig_dependency_set": True,
        "zig_modules": modules,
        "transitive_sources": _zig_collect_dep_sources(modules),
        "transitive_data": _zig_collect_dep_data(modules),
    }
zig_dependencies = target_kind(
    docs = "Locked Zig package dependency set imported from build.zig.zon. Zig remains authoritative for package identity and content hashes; Struo lowers complete materialized package source trees into ordinary Zig module targets.",
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("manifest", "string", default = "build.zig.zon", docs = "Package-relative Zig package manifest used as the locked root graph.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Package-relative text globs supplied to the resolver. Defaults to srcs when empty or omitted; normally include every materialized build.zig.zon file.", configurable = False),
        attr("vendor_dir", "string", default = "zig-pkg", docs = "Package-relative native source directory. Missing pinned packages become graph acquisition actions with immutable outputs. Set another directory to use a manually maintained vendor tree instead.", configurable = False),
        attr("zig", "string", docs = "Path to the Zig compiler used to fetch missing packages. Defaults to resolving `zig` on PATH.", configurable = False),
        attr("packages", "list<string>", default = "[]", docs = "Direct dependency aliases required by this dependency set, including explicitly requested lazy packages. Empty selects every eager direct dependency.", configurable = False),
        attr("package_paths", "map<string, string>", default = "{}", docs = "Overrides from dependency alias or content hash to a materialized package source directory.", configurable = False),
        attr("module_paths", "map<string, string>", default = "{}", docs = "Overrides from dependency alias or content hash to its root Zig module. Defaults to the module the package's build.zig exports under the dependency alias or package name, then src/root.zig inside the package.", configurable = False),
        attr("package_deps", "map<string, list<string>>", default = "{}", docs = "Extra Zig module targets, such as zig_options, imported by a package, keyed by dependency alias or content hash. Use this for modules a package's build.zig attaches with addOptions or addImport.", configurable = False),
        attr("_root_packages", "list<string>", default = "[]", docs = "Resolver-owned names of packages directly exposed by the root manifest.", configurable = False),
        attr("_lazy_packages", "map<string, string>", default = "{}", docs = "Resolver-owned lazy aliases exposed when the same module is required by an eager package.", configurable = False),
    ],
    deps = [
        dep("deps", ["zig_module", "artifact"], "Resolved Zig modules and source-only package artifacts emitted from the locked package graph."),
    ],
    providers = ["zig_dependency_set"],
    capabilities = [capability("build", [])],
    examples = [
        example(
            "zig-binary-with-package",
            name = "Zig binary with a locked package",
            use_when = "Use this when Zig code imports packages pinned by build.zig.zon.",
        ),
    ],
    source_references = [
        source_reference(
            "Zig",
            "build.zig.zon package manifest",
            "https://ziglang.org/download/0.16.0/release-notes.html",
            "Use this to preserve Zig package fingerprints, content multihashes, local overrides, and package source semantics.",
        ),
    ],
    resolver = _zig_dependency_resolver_impl,
    impl = _zig_dependencies_impl,
)

zig_package_source = target_kind(
    docs = "Acquires one specified Zig package as a cacheable graph action, verified by its native tree hash before exposing its source directory.",
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("url", "string", required = True, docs = "Immutable package source URL or absolute local archive path.", configurable = False),
        attr("hash", "string", required = True, docs = "Expected native Zig package tree hash.", configurable = False),
        attr("zig", "string", docs = "Zig compiler used for source acquisition and verification.", configurable = False),
        attr("_dependency_alias", "string", default = "", docs = "Resolver-owned alias for a missing-pin repair diagnostic.", configurable = False),
        attr("_declaring_manifest", "string", default = "build.zig.zon", docs = "Resolver-owned manifest for a missing-pin repair diagnostic.", configurable = False),
    ],
    deps = [dep("sources", ["artifact"], "Verified producer trees containing a local package archive.")],
    providers = ["artifact"],
    capabilities = [capability("build", [])],
    examples = [example("zig-package-source-minimal", name = "Pinned Zig package source", use_when = "Acquire a specified native Zig package without fetching its children.")],
    impl = _zig_package_source_impl,
)

zig_package = target_kind(
    docs = "One content-identified Zig package lowered from build.zig.zon into a Zig module provider.",
    attrs = _ZIG_MODULE_ATTRS + _DEPENDENCY_INVENTORY_ATTRS + [
        attr("package_name", "string", required = True, docs = "Package name declared by the dependency package or its root alias.", configurable = False),
        attr("package_version", "string", docs = "Semantic version declared by the dependency package when present.", configurable = False),
        attr("package_fingerprint", "string", docs = "Stable package fingerprint declared by modern Zig package manifests.", configurable = False),
        attr("source_root", "string", required = True, docs = "Materialized package source directory.", configurable = False),
        attr("_verified_identity", "string", docs = "Resolver-owned verified native hash, with a normalized contained path for local children. Unverified trees keep physical module identity.", configurable = False),
        attr("_source_files", "list<string>", default = "[]", docs = "Resolver-owned workspace-relative files enumerated from verified package outputs, including imported helpers and embedded data.", configurable = False),
        attr("_affected_srcs", "list<string>", docs = "Resolver-owned package-relative verified sources for affected-test ownership without reading generated outputs during graph replay.", configurable = False),
        attr("_module_names", "list<string>", default = "[]", docs = "Resolver-owned public module names used to preserve module selection when promoting lazy aliases.", configurable = False),
        attr("source_url", "string", docs = "Source location recorded by the root package manifest.", configurable = False),
        attr("source_hash", "string", docs = "Zig content multihash recorded by the declaring manifest. Source verification remains the responsibility of Zig's fetch workflow.", configurable = False),
        attr("source_path", "string", docs = "Package-relative local source path when the dependency is not content-addressed.", configurable = False),
        attr("lazy", "bool", default = "false", docs = "Whether build.zig.zon marks this package as lazily fetched.", configurable = False),
    ],
    deps = [
        dep("deps", ["zig_module"], "Locked Zig package dependencies imported with their edge-local names."),
        dep("sources", ["artifact"], "Verified package sources required before exposing the module."),
    ],
    providers = ["zig_module"],
    capabilities = [capability("build", []), capability("metadata", [])],
    examples = [
        example(
            "zig-binary-with-package",
            name = "Resolved Zig package module",
            use_when = "Use this when inspecting the synthetic target generated for a build.zig.zon dependency.",
        ),
    ],
    source_references = [
        source_reference(
            "Zig",
            "module dependency graph",
            "https://ziglang.org/documentation/0.16.0/",
            "Use this to preserve Zig module names and directed dependency edges when lowering a package.",
        ),
    ],
    impl = _zig_package_impl,
)
