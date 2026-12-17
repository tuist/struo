# Bazel's Starlark build API, evaluated by `evaluate_starlark` as the shared
# `api` module. BUILD and .bzl files see its public names as globals, so
# providers, rules and builtins keep one identity across files. The engine
# context arrives as the `_struo_engine` binding.

_BAZEL_ENGINE_API_CORE = r'''
_ENGINE = _struo_engine
_PHASE = _ENGINE["phase"]
_REPOS = _ENGINE["repos"]
_MAJOR = _ENGINE.get("bazel_major", 9)
_HOST_CONSTRAINTS = _ENGINE.get("config", {}).get("constraints", [])

def _fail(message):
    fail(message)

# --- labels -----------------------------------------------------------------

_REPO_CHARS = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._+~"

def _split_canonical(text):
    # "@@repo//pkg:name" -> (repo, pkg, name)
    rest = text[2:]
    index = rest.find("//")
    repo = rest[:index]
    rest = rest[index + 2:]
    colon = rest.find(":")
    return (repo, rest[:colon], rest[colon + 1:])

def _canonical(repo, package, name):
    return "@@" + repo + "//" + package + ":" + name

def _module_context(module):
    # Module IDs are canonical labels of their files.
    if not module.startswith("@@"):
        return None
    repo, package, name = _split_canonical(module)
    return {"repo": repo, "package": package, "file": name}

def _caller_context():
    stack = evaluation_stack()
    for frame in reversed(stack["frames"]):
        context = _module_context(frame)
        if context != None:
            return context
    return _module_context(stack["module"])

def _package_context():
    context = _module_context(evaluation_stack()["module"])
    if context == None or not (context["file"] == "BUILD" or context["file"] == "BUILD.bazel"):
        _fail("This function can only be called while a BUILD file is evaluated")
    return context

def _validate_name(name, text):
    if not name or name.startswith("/") or name.endswith("/") or "//" in name:
        _fail("invalid label '" + text + "': invalid target name '" + name + "'")
    for part in name.split("/"):
        if part == "." or part == "..":
            _fail("invalid label '" + text + "': target names may not contain '" + part + "' path segments")

def _validate_package(package, text):
    if package.startswith("/") or package.endswith("/") or "//" in package or ":" in package:
        _fail("invalid label '" + text + "': invalid package name '" + package + "'")
    for part in package.split("/"):
        if part == "." or part == "..":
            _fail("invalid label '" + text + "': package names may not contain '" + part + "'")

def _repo_mapping(repo):
    record = _REPOS.get(repo)
    if record == None:
        _fail("Unknown Bazel repository @@" + repo)
    return record["mapping"]

def _resolve_repo(apparent, context_repo, text):
    if apparent == "":
        return ""
    record = _REPOS.get(context_repo)
    if record == None:
        _fail("Unknown Bazel repository @@" + context_repo)
    canonical = record["mapping"].get(apparent)
    if canonical == None and record.get("fallback") != None:
        fb = _REPOS.get(record["fallback"])
        if fb != None:
            canonical = fb["mapping"].get(apparent)
    if canonical == None:
        return "[unknown repo '" + apparent + "' requested from " + ("@@" if context_repo == "" else "@@" + context_repo) + "]"
    return canonical

def _resolve_label(text, repo, package):
    if type(text) != "string":
        data = api_data(text)
        if type(data) == "dict" and data.get("kind") == "Label":
            return data["canonical"]
        _fail("expected a label string, got " + type(text))
    original = text
    if text.startswith("@@"):
        index = text.find("//")
        if index < 0:
            target_repo = text[2:]
            return _canonical(target_repo, "", target_repo)
        target_repo = text[2:index]
        text = text[index:]
    elif text.startswith("@"):
        index = text.find("//")
        if index < 0:
            apparent = text[1:]
            target_repo = _resolve_repo(apparent, repo, original)
            return _canonical(target_repo, "", apparent)
        target_repo = _resolve_repo(text[1:index], repo, original)
        text = text[index:]
    else:
        target_repo = repo
    if text.startswith("//"):
        rest = text[2:]
        colon = rest.find(":")
        if colon < 0:
            target_package = rest
            name = rest.split("/")[-1] if rest else ""
            if not name:
                _fail("invalid label '" + original + "': empty target name")
        else:
            target_package = rest[:colon]
            name = rest[colon + 1:]
        _validate_package(target_package, original)
    else:
        if target_repo != repo:
            _fail("invalid label '" + original + "'")
        target_package = package
        name = text[1:] if text.startswith(":") else text
    _validate_name(name, original)
    return _canonical(target_repo, target_package, name)

def _label_text(canonical):
    return canonical

def _make_label(canonical):
    repo, package, name = _split_canonical(canonical)

    def same_package_label(target_name):
        return _make_label(_canonical(repo, package, target_name))

    def relative(text):
        return _make_label(_resolve_label(text, repo, package))

    return api_record(
        fields = {
            "name": name,
            "package": package,
            "repo_name": repo,
            "workspace_name": repo,
            "workspace_root": "external/" + repo if repo else "",
            "same_package_label": same_package_label,
            "relative": relative,
        },
        identity = ("Label", canonical),
        text = canonical,
        data = {"kind": "Label", "canonical": canonical},
    )

def Label(text):
    if type(text) != "string":
        data = api_data(text)
        if type(data) == "dict" and data.get("kind") == "Label":
            return text
        _fail("Label() expects a string")
    context = _caller_context()
    if context == None:
        _fail("Label() requires a calling file")
    return _make_label(_resolve_label(text, context["repo"], context["package"]))

def _is_label(value):
    data = api_data(value)
    return type(data) == "dict" and data.get("kind") == "Label"

# --- files ------------------------------------------------------------------

def _basename(path):
    return path.split("/")[-1]

def _dirname(path):
    index = path.rfind("/")
    return path[:index] if index >= 0 else ""

def _extension(path):
    name = _basename(path)
    index = name.rfind(".")
    return name[index + 1:] if index >= 0 else ""

def _join(*parts):
    return "/".join([part for part in parts if part])

def _repo_root(repo):
    return "external/" + repo if repo else ""

def _short_path(repo, relative):
    return "../" + repo + "/" + relative if repo else relative

def _make_file(path, short_path, root, is_source, owner, is_directory = False, repo = "", is_symlink = False):
    return api_record(
        fields = {
            "path": path,
            "short_path": short_path,
            "basename": _basename(path),
            "dirname": _dirname(path),
            "extension": _extension(path),
            "root": struct(path = root),
            "is_source": is_source,
            "is_directory": is_directory,
            "is_symlink": is_symlink,
            "owner": _make_label(owner) if owner else None,
            "tree_relative_path": None,
        },
        identity = ("File", path),
        text = ("<source file " if is_source else ("<generated directory " if is_directory else "<generated file ")) + short_path + ">",
        data = {"kind": "File", "path": path, "short_path": short_path, "is_source": is_source, "is_directory": is_directory, "repo": repo, "owner": owner, "root": root},
    )

def _source_file(canonical):
    repo, package, name = _split_canonical(canonical)
    relative = _join(package, name)
    return _make_file(_join(_repo_root(repo), relative), _short_path(repo, relative), _repo_root(repo), True, canonical, repo = repo)

def _file_data(value):
    data = api_data(value)
    if type(data) == "dict" and data.get("kind") == "File":
        return data
    return None

# --- depsets ----------------------------------------------------------------

_ORDERS = ["default", "stable", "postorder", "preorder", "topological"]

def _depset_data(value):
    data = api_data(value)
    if type(data) == "dict" and data.get("kind") == "depset":
        return data
    return None

def _depset_token(args, kwargs):
    return None

def depset(direct = None, order = "default", transitive = None, items = None):
    if items != None:
        _fail("depset: parameter 'items' is no longer supported; use 'direct'")
    if order not in _ORDERS:
        _fail("depset: invalid order '" + str(order) + "'")
    if order == "stable":
        order = "default"
    direct = list(direct) if direct != None else []
    if type(direct) != "list":
        _fail("depset: direct must be a list")
    children = []
    for child in transitive or []:
        data = _depset_data(child)
        if data == None:
            _fail("depset: transitive must contain depsets, got " + type(child))
        if not data["direct"] and not data["transitive"]:
            continue
        if data["order"] != order and data["order"] != "default" and order != "default":
            _fail("depset: order '" + data["order"] + "' is incompatible with order '" + order + "'")
        children.append(child)
    # A depset with no direct items and one child behaves as that child.
    if not direct and len(children) == 1 and _depset_data(children[0])["order"] == order:
        return children[0]
    data = {"kind": "depset", "direct": direct, "transitive": children, "order": order, "token": api_callable(_depset_token)}
    if evaluation_stack()["module"] == "<source>":
        data["memo"] = []

    def to_list():
        return _depset_to_list(data)

    return api_record(fields = {"to_list": to_list}, data = data, text = "depset(...)", truthy = bool(direct or children))

def _depset_flatten(root):
    order = root["order"]
    result = []
    seen = {}
    if order == "preorder":
        stack = [root]
        visited = {}
        for _ in range(1 << 30):
            if not stack:
                break
            node = stack.pop()
            if node["token"] in visited:
                continue
            visited[node["token"]] = True
            for item in node["direct"]:
                if item not in seen:
                    seen[item] = True
                    result.append(item)
            for child in reversed(node["transitive"]):
                stack.append(_depset_data(child))
        return result
    topological = order == "topological"
    # Post-order walk; topological order is the reverse of a post-order walk
    # over reversed children and reversed direct items.
    stack = [(root, False)]
    visited = {}
    for _ in range(1 << 30):
        if not stack:
            break
        node, expanded = stack.pop()
        if expanded:
            items = reversed(node["direct"]) if topological else node["direct"]
            for item in items:
                if item not in seen:
                    seen[item] = True
                    result.append(item)
            continue
        if node["token"] in visited:
            continue
        visited[node["token"]] = True
        stack.append((node, True))
        children = node["transitive"] if topological else reversed(node["transitive"])
        for child in children:
            data = _depset_data(child)
            if data["token"] not in visited:
                stack.append((data, False))
    if topological:
        return list(reversed(result))
    return result

def _depset_to_list(data):
    memo = data.get("memo")
    if memo:
        return list(memo[0])
    result = _depset_flatten(data)
    if memo != None:
        memo.append(result)
    return list(result)

def _to_list(value):
    data = _depset_data(value)
    if data != None:
        return _depset_to_list(data)
    return list(value)

def _empty_depset():
    return depset()

# --- providers --------------------------------------------------------------

def _provider_data(value):
    data = api_data(value)
    if type(data) == "dict" and data.get("kind") == "provider":
        return data
    return None

def _instance_data(value):
    data = api_data(value)
    if type(data) == "dict" and data.get("kind") == "instance":
        return data
    return None

def _json_unwrap(value):
    t = type(value)
    if value == None or t in ["bool", "int", "float", "string"]:
        return value
    if t in ["list", "tuple"]:
        return [_json_unwrap(item) for item in value]
    if t == "dict":
        return {str(k): _json_unwrap(v) for k, v in value.items()}
    data = api_data(value)
    if type(data) == "dict":
        kind = data.get("kind")
        if kind == "instance":
            return {k: _json_unwrap(v) for k, v in data["values"].items()}
        if kind == "Label":
            return str(value)
        if kind == "File":
            return data["path"]
        if kind == "depset":
            return [_json_unwrap(item) for item in _depset_to_list(data)]
    if t == "struct":
        out = {}
        for attr_name in dir(value):
            if not attr_name.startswith("_"):
                val = getattr(value, attr_name)
                if type(val) != "function" and type(val) != "builtin_function_or_method":
                    out[attr_name] = _json_unwrap(val)
        return out
    return str(value)

def _make_instance(provider, data, values):
    name = data["name"] or "<anonymous provider>"
    fields = dict(values)

    def to_json():
        return json_encode_struct(fields)

    return api_record(
        fields = fields,
        data = {"kind": "instance", "provider": provider, "values": values},
        text = name + "(" + ", ".join([key + " = " + repr(value) for key, value in values.items()]) + ")",
        structural_equality = True,
    )

def json_encode_struct(fields):
    return json.encode(_json_unwrap(fields))

def provider(doc = "", fields = None, init = None):
    data = {"kind": "provider", "name": None, "fields": fields, "init": init}
    allowed = None
    if fields != None:
        allowed = {name: True for name in (fields.keys() if type(fields) == "dict" else fields)}
    holder = []

    def raw(args, kwargs):
        if args:
            _fail((data["name"] or "provider") + ": unexpected positional arguments")
        if allowed != None:
            for key in kwargs:
                if key not in allowed:
                    _fail("got unexpected field '" + key + "' in call to instantiate provider " + (data["name"] or "<anonymous>"))
        return _make_instance(holder[0], data, kwargs)

    def named(name):
        if data["name"] == None:
            data["name"] = name

    if init == None:
        result = api_callable(raw, data = data, on_export = named)
        holder.append(result)
        return result

    def initialized(args, kwargs):
        values = init(*args, **kwargs)
        if type(values) != "dict":
            _fail((data["name"] or "provider") + ": init must return a dict")
        return raw([], values)

    result = api_callable(initialized, data = data, on_export = named)
    holder.append(result)
    return (result, api_callable(raw, data = data))

def _builtin_provider(name, fields = None):
    result = provider(fields = fields)
    _provider_data(result)["name"] = name
    return result

DefaultInfo = _builtin_provider("DefaultInfo")
OutputGroupInfo = _builtin_provider("OutputGroupInfo")
RunEnvironmentInfo = _builtin_provider("RunEnvironmentInfo")
InstrumentedFilesInfo = _builtin_provider("InstrumentedFilesInfo")
ExecutionInfo = _builtin_provider("ExecutionInfo")
TemplateVariableInfo = _builtin_provider("TemplateVariableInfo")
FilesToRunProvider = _builtin_provider("FilesToRunProvider")
PackageSpecificationInfo = _builtin_provider("PackageSpecificationInfo")
ConstraintSettingInfo = _builtin_provider("ConstraintSettingInfo")
ConstraintValueInfo = _builtin_provider("ConstraintValueInfo")
PlatformInfo = _builtin_provider("PlatformInfo")
ToolchainInfo = _builtin_provider("ToolchainInfo")
FeatureFlagInfo = _builtin_provider("FeatureFlagInfo")
BuildSettingInfo = _builtin_provider("BuildSettingInfo")

def _config_matching(matches):
    return {"matches": matches}

testing = struct(
    ExecutionInfo = ExecutionInfo,
    TestEnvironment = lambda environment, inherited_environment = []: RunEnvironmentInfo(environment = environment, inherited_environment = inherited_environment),
    analysis_test = lambda *args, **kwargs: _fail("testing.analysis_test is not supported by Struo's Bazel engine"),
)

coverage_common = struct(
    instrumented_files_info = lambda ctx, source_attributes = [], dependency_attributes = [], extensions = None, metadata_files = [], **kwargs: InstrumentedFilesInfo(source_attributes = source_attributes, dependency_attributes = dependency_attributes),
)

def _unsupported(name):
    def call(*args, **kwargs):
        _fail(name + " is not supported by Struo's Bazel engine")
    return call

platform_common = struct(
    ToolchainInfo = ToolchainInfo,
    TemplateVariableInfo = TemplateVariableInfo,
    ConstraintSettingInfo = ConstraintSettingInfo,
    ConstraintValueInfo = ConstraintValueInfo,
    PlatformInfo = PlatformInfo,
)

config_common = struct(
    FeatureFlagInfo = FeatureFlagInfo,
    toolchain_type = lambda name, mandatory = True: struct(toolchain_type = name, mandatory = mandatory),
)

# --- attribute schemas ------------------------------------------------------

def _attr(kind, default = None, mandatory = False, doc = "", **options):
    data = {"kind": "attr", "type": kind, "default": default, "mandatory": mandatory}
    data.update(options)
    cfg = data.get("cfg")
    if cfg != None and type(cfg) != "string":
        cdata = api_data(cfg)
        if type(cdata) != "dict" or cdata.get("kind") != "transition":
            _fail("attr: unsupported cfg " + str(cfg))
    elif cfg not in [None, "target", "exec", "host", "none"]:
        _fail("attr: unsupported cfg " + str(cfg))
    if cfg == "host":
        data["cfg"] = "exec"
    context = _caller_context()
    if type(default) == "function":
        data["default_fn"] = default
        data["default"] = None
        if context != None:
            data["default_origin"] = [context["repo"], context["package"]]
    elif context != None and default != None and kind in ["label", "label_list", "label_keyed_string_dict", "string_keyed_label_dict"]:
        data["default"] = _canonical_attr_value(kind, default, context["repo"], context["package"])
    return api_record(data = data, text = "<attr." + kind + ">")

def _label_attr(default = None, mandatory = False, doc = "", executable = False, allow_files = None, allow_single_file = None, allow_rules = None, providers = [], cfg = None, aspects = [], flags = [], skip_validations = False, configurable = None):
    if allow_single_file != None and allow_single_file != False:
        allow_files = allow_single_file
    return _attr("label", default = default, mandatory = mandatory, executable = executable, allow_files = allow_files, single_file = allow_single_file != None and allow_single_file != False, providers = providers, cfg = cfg, aspects = aspects)

def _label_list_attr(default = [], mandatory = False, doc = "", allow_files = None, allow_rules = None, providers = [], cfg = None, aspects = [], flags = [], allow_empty = True, skip_validations = False, configurable = None):
    return _attr("label_list", default = default, mandatory = mandatory, allow_files = allow_files, providers = providers, cfg = cfg, aspects = aspects, allow_empty = allow_empty)

def _simple(kind, empty):
    def make(default = empty, mandatory = False, doc = "", values = [], allow_empty = True, configurable = None, **kwargs):
        return _attr(kind, default = default, mandatory = mandatory, values = values, allow_empty = allow_empty)
    return make

def _keyed_label_attr(kind):
    def make(default = {}, mandatory = False, doc = "", allow_files = None, allow_rules = None, providers = [], cfg = None, aspects = [], flags = [], allow_empty = True, configurable = None):
        return _attr(kind, default = default, mandatory = mandatory, allow_files = allow_files, providers = providers, cfg = cfg, aspects = aspects, allow_empty = allow_empty)
    return make

def _output_attr(doc = "", mandatory = False):
    return _attr("output", mandatory = mandatory)

def _output_list_attr(allow_empty = True, doc = "", mandatory = False):
    return _attr("output_list", default = [], mandatory = mandatory, allow_empty = allow_empty)

attr = struct(
    label = _label_attr,
    label_list = _label_list_attr,
    label_keyed_string_dict = _keyed_label_attr("label_keyed_string_dict"),
    string_keyed_label_dict = _keyed_label_attr("string_keyed_label_dict"),
    string = _simple("string", ""),
    string_list = _simple("string_list", []),
    string_dict = _simple("string_dict", {}),
    string_list_dict = _simple("string_list_dict", {}),
    int = _simple("int", 0),
    int_list = _simple("int_list", []),
    bool = _simple("bool", False),
    output = _output_attr,
    output_list = _output_list_attr,
    license = _simple("license", []),
)

def _attr_data(value):
    data = api_data(value)
    if type(data) == "dict" and data.get("kind") == "attr":
        return data
    _fail("expected an attr.* schema, got " + type(value))

# --- select -----------------------------------------------------------------

def select(conditions, no_match_error = ""):
    if type(conditions) != "dict" or not conditions:
        _fail("select({...}) expects a non-empty dictionary")
    context = _caller_context()
    resolved = {}
    for key, value in conditions.items():
        if type(key) == "string" and key == "//conditions:default":
            resolved["//conditions:default"] = value
        else:
            canonical = _resolve_label(key, context["repo"], context["package"]) if context != None else key
            if canonical == "@@bazel_tools//conditions:default":
                canonical = "//conditions:default"
            resolved[canonical] = value
    return api_record(data = {"kind": "select", "conditions": resolved, "no_match_error": no_match_error}, text = "select(" + repr(resolved) + ")", operators = True)

def _select_data(value):
    data = api_data(value)
    if type(data) == "dict" and (data.get("kind") == "select" or "operator" in data):
        return data
    return None

def _is_select(value):
    return _select_data(value) != None

# --- attribute values -------------------------------------------------------

_LABEL_TYPES = ["label", "label_list", "label_keyed_string_dict", "string_keyed_label_dict"]

def _canonical_attr_value(kind, value, repo, package):
    if value == None:
        return None
    if kind == "label":
        return _resolve_label(value, repo, package)
    if kind == "label_list":
        if type(value) not in ["list", "tuple"]:
            _fail("expected a list of labels, got " + type(value))
        return [_resolve_label(item, repo, package) for item in value]
    if kind == "label_keyed_string_dict":
        return {_resolve_label(key, repo, package): item for key, item in value.items()}
    if kind == "string_keyed_label_dict":
        return {key: _resolve_label(item, repo, package) for key, item in value.items()}
    if kind == "output":
        return _resolve_label(value, repo, package)
    if kind == "output_list":
        return [_resolve_label(item, repo, package) for item in value]
    return value

def _encode_value(kind, value, repo, package):
    # JSON form of a possibly configurable attribute value.
    data = _select_data(value)
    if data != None:
        if "operator" in data:
            operands = data["operands"]
            return {"$" + ("concat" if data["operator"] == "+" else "merge"): [_encode_value(kind, operands[0], repo, package), _encode_value(kind, operands[1], repo, package)]}
        return {"$select": [[condition, _encode_value(kind, item, repo, package)] for condition, item in data["conditions"].items()], "$no_match_error": data["no_match_error"]}
    canonical = _canonical_attr_value(kind, value, repo, package)
    if type(canonical) == "tuple":
        canonical = list(canonical)
    if type(canonical) == "dict" and any([type(key) != "string" for key in canonical]):
        return {"$dict": [[key, item] for key, item in canonical.items()]}
    if type(canonical) == "list":
        return [_plain_json(item) for item in canonical]
    if type(canonical) == "dict":
        return {key: _plain_json(item) for key, item in canonical.items()}
    return _plain_json(canonical)

def _plain_json(value):
    if _is_label(value):
        return api_data(value)["canonical"]
    if type(value) == "tuple":
        return [_plain_json(item) for item in value]
    if type(value) == "list":
        return [_plain_json(item) for item in value]
    if type(value) == "dict":
        return {key: _plain_json(item) for key, item in value.items()}
    if value == None or type(value) in ["string", "int", "bool"]:
        return value
    _fail("attribute values must be strings, numbers, booleans, labels, lists or dictionaries, got " + type(value))
'''

_BAZEL_ENGINE_API_LOADING = r'''
# --- packages and glob ------------------------------------------------------

_PACKAGES = _ENGINE.get("packages", {})

def _package_key(context):
    return "@@" + context["repo"] + "//" + context["package"]

def _package_files(context):
    record = _PACKAGES.get(_package_key(context))
    if record == None:
        _fail("Bazel package " + _package_key(context) + " has no supplied file listing")
    return record["files"]

def _glob_segment(pattern, text):
    # `*` matches any run of characters within one path segment.
    parts = pattern.split("*")
    if len(parts) == 1:
        return pattern == text
    if not text.startswith(parts[0]) or not text.endswith(parts[-1]) or len(text) < len(parts[0]) + len(parts[-1]):
        return False
    position = len(parts[0])
    end = len(text) - len(parts[-1])
    for middle in parts[1:-1]:
        index = text.find(middle, position, end)
        if index < 0:
            return False
        position = index + len(middle)
    return True

def _glob_match(pattern, path):
    segments = pattern.split("/")
    parts = path.split("/")
    # States are (segment index, part index) pairs; `**` can absorb parts.
    states = {(0, 0): True}
    for _ in range(len(segments) + len(parts) + 2):
        following = {}
        for state in states:
            segment, part = state
            if segment == len(segments):
                if part == len(parts):
                    return True
                continue
            if segments[segment] == "**":
                following[(segment + 1, part)] = True
                if part < len(parts):
                    following[(segment, part + 1)] = True
            elif part < len(parts) and _glob_segment(segments[segment], parts[part]):
                following[(segment + 1, part + 1)] = True
        if not following:
            return False
        states = following
    return False

def _validate_glob_pattern(pattern):
    if type(pattern) != "string" or not pattern or pattern.startswith("/") or pattern.endswith("/") or "//" in pattern:
        _fail("glob pattern '" + str(pattern) + "' is not valid")
    for segment in pattern.split("/"):
        if segment == "." or segment == "..":
            _fail("glob pattern '" + pattern + "' contains a '" + segment + "' segment")
        if "**" in segment and segment != "**":
            _fail("recursive wildcard must be its own segment in glob pattern '" + pattern + "'")

def glob(include = [], exclude = [], exclude_directories = 1, allow_empty = None):
    context = _package_context()
    if type(include) == "string":
        _fail("glob: include must be a list of strings")
    if allow_empty == None:
        allow_empty = _MAJOR < 8
    files = _package_files(context)
    candidates = list(files)
    if not exclude_directories:
        directories = {}
        for path in files:
            parts = path.split("/")
            for index in range(1, len(parts)):
                directories["/".join(parts[:index])] = True
        candidates = sorted(candidates + directories.keys())
    for pattern in list(include) + list(exclude):
        _validate_glob_pattern(pattern)
    result = {}
    for pattern in include:
        matched = [path for path in candidates if _glob_match(pattern, path)]
        if not matched and not allow_empty:
            _fail("glob pattern '" + pattern + "' didn't match anything, but allow_empty is set to False (the default value of allow_empty can be set with --incompatible_disallow_empty_glob).")
        for path in matched:
            result[path] = True
    for pattern in exclude:
        for path in list(result.keys()):
            if _glob_match(pattern, path):
                result.pop(path)
    if not result and not allow_empty:
        _fail("glob(" + repr(list(include)) + ") is empty, but allow_empty is set to False")
    return sorted(result.keys())

def subpackages(include, exclude = [], allow_empty = False):
    context = _package_context()
    record = _PACKAGES.get(_package_key(context))
    result = [path for path in record.get("subpackages", []) if any([_glob_match(pattern, path) for pattern in include]) and not any([_glob_match(pattern, path) for pattern in exclude])]
    if not result and not allow_empty:
        _fail("subpackages pattern matched nothing")
    return sorted(result)

def package_name():
    return _package_context()["package"]

def repository_name():
    return "@" + _package_context()["repo"]

def repo_name():
    return _package_context()["repo"]

def module_name():
    context = _caller_context()
    return _REPOS.get(context["repo"], {}).get("module_name")

def module_version():
    context = _caller_context()
    return _REPOS.get(context["repo"], {}).get("module_version")

def package_relative_label(value):
    context = _package_context()
    return _make_label(_resolve_label(value, context["repo"], context["package"]))

def _package_defaults_for(pkg_key, repo):
    merged = dict(_ENGINE.get("repo_defaults", {}).get(repo, {}))
    for rec in recorded_intents(match_fields = {"kind": "package", "package": pkg_key}):
        merged.update(rec["attrs"])
    return merged

def package_default_visibility():
    context = _package_context()
    vis = _package_defaults_for(_package_key(context), context["repo"]).get("default_visibility")
    if vis != None:
        return [_make_label(v) for v in vis]
    return [_make_label("@@//visibility:private")]

def package(**kwargs):
    context = _package_context()
    allowed = ["default_visibility", "default_testonly", "default_deprecation", "features", "licenses", "default_applicable_licenses", "default_package_metadata", "default_compatible_with", "default_restricted_to", "distribs"]
    for key in kwargs:
        if key not in allowed:
            _fail("package() got unexpected keyword argument '" + key + "'")
    attrs = {}
    for key, value in kwargs.items():
        if key == "default_visibility":
            attrs[key] = [_resolve_label(item, context["repo"], context["package"]) for item in value]
        elif key in ["default_testonly", "features", "default_deprecation", "default_compatible_with"]:
            attrs[key] = _plain_json(value)
    record_intent({"kind": "package", "package": _package_key(context), "attrs": attrs})

def exports_files(srcs, visibility = None, licenses = None):
    context = _package_context()
    for src in srcs:
        record_intent({"kind": "exports", "label": _resolve_label(src, context["repo"], context["package"])})

def licenses(license_types):
    _package_context()

def package_group(name, packages = [], includes = []):
    context = _package_context()
    group_attrs = {
        "name": name,
        "packages": list(packages),
        "includes": [_resolve_label(label, context["repo"], context["package"]) for label in includes],
    }
    record_intent({"kind": "rule", "package": _package_key(context), "label": _canonical(context["repo"], context["package"], name), "rule_key": "native%package_group", "rule_kind": "package_group", "attrs": group_attrs, "outputs": []})

def environment_group(**kwargs):
    _package_context()

def existing_rules():
    context = _package_context()
    key = _package_key(context)
    result = {}
    for record in recorded_intents(match_fields = {"kind": "rule", "package": key}):
        attrs = dict(record["raw"]) if "raw" in record else dict(record["attrs"])
        attrs["kind"] = record["rule_kind"]
        attrs["name"] = record["attrs"]["name"]
        result[attrs["name"]] = attrs
    return result

def existing_rule(name):
    return existing_rules().get(name)

# --- rules ------------------------------------------------------------------

_COMMON_ATTRS = {
    "visibility": "label_list",
    "tags": "string_list",
    "testonly": "bool",
    "features": "string_list",
    "deprecation": "string",
    "compatible_with": "label_list",
    "restricted_to": "label_list",
    "target_compatible_with": "label_list",
    "exec_compatible_with": "label_list",
    "exec_properties": "string_dict",
    "licenses": "string_list",
    "applicable_licenses": "label_list",
    "package_metadata": "label_list",
    "aspect_hints": "label_list",
    "toolchains": "label_list",
    "description": "string",
    "generator_name": "string",
    "generator_function": "string",
    "generator_location": "string",
    "distribs": "string_list",
}

_EXECUTABLE_ATTRS = {"args": "string_list", "env": "string_dict", "env_inherit": "string_list", "output_licenses": "string_list"}
_TEST_ATTRS = {"size": "string", "timeout": "string", "flaky": "bool", "shard_count": "int", "local": "bool"}

def _schema(data):
    schema = {}
    for name, kind in _COMMON_ATTRS.items():
        schema[name] = {"type": kind, "default": None, "mandatory": False, "implicit": True}
    if data.get("executable") or data.get("test"):
        for name, kind in _EXECUTABLE_ATTRS.items():
            schema[name] = {"type": kind, "default": None, "mandatory": False, "implicit": True}
    if data.get("test"):
        for name, kind in _TEST_ATTRS.items():
            schema[name] = {"type": kind, "default": None, "mandatory": False, "implicit": True}
        schema["size"]["default"] = "medium"
    for name, value in data["attrs"].items():
        schema[name] = value
    return schema

def _substitute_output(template, name):
    return template.replace("%{name}", name)

def _call_with_attr_params(fn, raw_attrs, schema):
    info = api_callable_parameters(fn)
    if info == None:
        return fn()
    if info["has_kwargs"]:
        all_kwargs = {}
        for k, spec in schema.items():
            if not k.startswith("_") and spec.get("default_fn") == None:
                val = raw_attrs[k] if k in raw_attrs else spec.get("default")
                if type(val) != "dict" or ("$select" not in val and "$concat" not in val and "$merge" not in val):
                    all_kwargs[k] = val
        all_kwargs["name"] = raw_attrs["name"]
        return fn(**all_kwargs)
    matched = {}
    for pname in info["names"]:
        if pname == "name":
            matched[pname] = raw_attrs["name"]
        elif pname in raw_attrs:
            val = raw_attrs[pname]
            if type(val) != "dict" or ("$select" not in val and "$concat" not in val and "$merge" not in val):
                matched[pname] = val
            else:
                matched[pname] = None
        elif pname in schema:
            matched[pname] = schema[pname].get("default")
    return fn(**matched)

def _instantiate(data, args, kwargs):
    if args:
        _fail((data["name"] or "rule") + ": rules accept only keyword arguments")
    if data["name"] == None:
        _fail("rule must be exported before it is called")
    context = _package_context()
    name = kwargs.get("name")
    if type(name) != "string" or not name:
        _fail(data["name"] + ": missing mandatory 'name' attribute")
    _validate_name(name, name)
    label = _canonical(context["repo"], context["package"], name)
    schema = _schema(data)
    attrs = {"name": name}
    for key, value in kwargs.items():
        if key == "name":
            continue
        spec = schema.get(key)
        if spec == None or key.startswith("_"):
            _fail(data["name"] + " rule '" + name + "': no such attribute '" + key + "'")
        if value == None:
            continue
        attrs[key] = _encode_value(spec["type"], value, context["repo"], context["package"])
    pkg_defaults = _package_defaults_for(_package_key(context), context["repo"])
    if "visibility" not in attrs and "default_visibility" in pkg_defaults:
        attrs["visibility"] = list(pkg_defaults["default_visibility"])
    if "testonly" not in attrs and pkg_defaults.get("default_testonly"):
        attrs["testonly"] = True
    if "features" in pkg_defaults:
        attrs["features"] = list(pkg_defaults["features"]) + list(attrs.get("features") or [])
    for key, spec in schema.items():
        if spec.get("mandatory") and key not in attrs:
            _fail(data["name"] + " rule '" + name + "': missing value for mandatory attribute '" + key + "'")
    # Evaluate computed default functions (`attr.label(default = fn)`, etc.)
    for key, spec in schema.items():
        if key not in attrs and spec.get("default_fn") != None:
            computed = _call_with_attr_params(spec["default_fn"], attrs, schema)
            if computed != None:
                origin = spec.get("default_origin") or [context["repo"], context["package"]]
                attrs[key] = _encode_value(spec["type"], computed, origin[0], origin[1])
    outputs = []
    computed_outputs = {}
    for key, spec in schema.items():
        if spec["type"] in ["output", "output_list"] and key in attrs:
            value = attrs[key]
            for item in ([value] if spec["type"] == "output" else value):
                if type(item) != "string":
                    _fail(data["name"] + " rule '" + name + "': output attribute '" + key + "' is not configurable")
                outputs.append(item)
    raw_outputs = data.get("outputs")
    if type(raw_outputs) == "dict":
        for key, template in raw_outputs.items():
            out_lbl = _canonical(context["repo"], context["package"], _substitute_output(template, name))
            outputs.append(out_lbl)
            computed_outputs[key] = out_lbl
    elif type(raw_outputs) == "function":
        out_map = _call_with_attr_params(raw_outputs, attrs, schema)
        for key, template in (out_map or {}).items():
            out_lbl = _canonical(context["repo"], context["package"], _substitute_output(template, name))
            outputs.append(out_lbl)
            computed_outputs[key] = out_lbl
    outputs.extend(data.get("implicit_outputs", lambda attrs: [])(attrs) if data.get("implicit_outputs") else [])
    record_intent({"kind": "rule", "package": _package_key(context), "label": label, "rule_key": data["key"], "rule_kind": data["name"], "attrs": attrs, "outputs": outputs, "computed_outputs": computed_outputs})
    return None

def _rule_handler(data):
    def call(args, kwargs):
        if data.get("initializer") != None:
            kwargs = _initialize(data, kwargs)
        if data.get("macro_wrapper") != None:
            return data["macro_wrapper"](**kwargs)
        return _instantiate(data, args, kwargs)
    return call

def _initialize(data, kwargs):
    initial = dict(kwargs)
    name = initial.pop("name")
    result = data["initializer"](name = name, **initial)
    if type(result) != "dict":
        _fail(data["name"] + ": initializer must return a dict")
    merged = dict(kwargs)
    merged.update(result)
    merged["name"] = name
    return merged

def rule(implementation = None, test = False, attrs = {}, outputs = None, executable = False, output_to_genfiles = False, fragments = [], host_fragments = [], _skylark_testable = False, toolchains = [], doc = "", provides = [], dependency_resolution_rule = False, exec_compatible_with = [], analysis_test = False, build_setting = None, cfg = None, exec_groups = None, initializer = None, parent = None, extendable = None, subrules = []):
    if implementation == None:
        _fail("rule() requires an implementation")
    module = evaluation_stack()["module"]
    schema = {}
    merged_toolchains = list(toolchains)
    merged_provides = list(provides)
    merged_fragments = list(fragments)
    merged_subrules = list(subrules)
    merged_executable = executable or test or analysis_test
    merged_test = test or analysis_test
    merged_cfg = cfg
    merged_outputs = outputs
    if parent != None:
        pdata = _rule_data(parent)
        if pdata == None:
            _fail("rule() parent must be a Starlark rule")
        for k, v in pdata["attrs"].items():
            schema[k] = dict(v)
        merged_toolchains = list(pdata.get("toolchains", [])) + merged_toolchains
        merged_provides = list(pdata.get("provides", [])) + merged_provides
        merged_fragments = list(pdata.get("fragments", [])) + merged_fragments
        merged_subrules = list(pdata.get("subrules", [])) + merged_subrules
        merged_executable = merged_executable or pdata.get("executable", False)
        merged_test = merged_test or pdata.get("test", False)
        if merged_cfg == None:
            merged_cfg = pdata.get("cfg")
        if merged_outputs == None:
            merged_outputs = pdata.get("outputs")
    for name, value in attrs.items():
        if value == None:
            schema.pop(name, None)
            continue
        spec = dict(_attr_data(value))
        if name.startswith("_") and spec.get("default") == None and spec.get("default_fn") == None and spec["type"] in _LABEL_TYPES:
            _fail("private attribute '" + name + "' must have a default value")
        schema[name] = spec
    for sr in merged_subrules:
        sdata = api_data(sr)
        if type(sdata) == "dict" and sdata.get("kind") == "subrule":
            for sname, sspec in sdata["attrs"].items():
                schema[sname] = dict(sspec)
            merged_toolchains = merged_toolchains + list(sdata.get("toolchains", []))
    if build_setting != None:
        schema["build_setting_default"] = {"type": api_data(build_setting)["type"], "default": None, "mandatory": True}
    data = {
        "kind": "rule", "name": None, "module": module, "key": None,
        "implementation": implementation, "attrs": schema, "outputs": merged_outputs,
        "executable": merged_executable, "test": merged_test, "toolchains": merged_toolchains,
        "provides": merged_provides, "fragments": merged_fragments, "subrules": merged_subrules,
        "build_setting": api_data(build_setting) if build_setting != None else None,
        "initializer": initializer, "cfg": merged_cfg, "analysis_test": analysis_test,
        "exec_groups": dict(exec_groups or {}), "exec_compatible_with": list(exec_compatible_with or []),
    }

    def named(name):
        if data["name"] == None:
            data["name"] = name
            data["key"] = module + "%" + name

    return api_callable(_rule_handler(data), data = data, on_export = named)

def _rule_data(value):
    data = api_data(value)
    if type(data) == "dict" and data.get("kind") == "rule":
        return data
    return None

def macro(implementation, attrs = {}, inherit_attrs = None, finalizer = False, doc = ""):
    merged_attrs = {}
    if inherit_attrs != None and inherit_attrs != "common":
        rdata = _rule_data(inherit_attrs)
        if rdata != None:
            for k, v in rdata.get("attrs", {}).items():
                if not k.startswith("_"):
                    merged_attrs[k] = v
    for k, v in attrs.items():
        if v == None:
            merged_attrs.pop(k, None)
        else:
            merged_attrs[k] = v
    data = {"kind": "rule", "name": None, "macro_implementation": implementation, "attrs": merged_attrs, "finalizer": bool(finalizer)}

    def wrapper(**kwargs):
        name = kwargs.pop("name")
        visibility = kwargs.pop("visibility", None)
        values = {}
        for key, spec in merged_attrs.items():
            value = kwargs.pop(key, None)
            if value == None and spec != None:
                sd = _attr_data(spec) if type(spec) != "dict" else spec
                value = sd.get("default")
            values[key] = value
        values.update(kwargs)
        return implementation(name = name, visibility = visibility, **values)

    data["macro_wrapper"] = wrapper

    def named(name):
        if data["name"] == None:
            data["name"] = name

    return api_callable(_rule_handler(data), data = data, on_export = named)

def _aspect_data(value):
    data = api_data(value)
    if type(data) == "dict" and data.get("kind") == "aspect":
        return data
    return None

def aspect(implementation = None, attr_aspects = [], attrs = {}, required_providers = [], required_aspect_providers = [], provides = [], requires = [], fragments = [], host_fragments = [], toolchains = [], incompatible_use_toolchain_transition = False, doc = "", apply_to_generating_rules = False, exec_compatible_with = [], exec_groups = None, subrules = []):
    module = evaluation_stack()["module"]
    schema = {}
    for name, value in attrs.items():
        schema[name] = dict(_attr_data(value))
    data = {
        "kind": "aspect",
        "name": None,
        "key": None,
        "module": module,
        "implementation": implementation,
        "attr_aspects": list(attr_aspects),
        "attrs": schema,
        "required_providers": list(required_providers),
        "required_aspect_providers": list(required_aspect_providers),
        "provides": list(provides),
        "requires": list(requires),
        "toolchains": list(toolchains),
        "apply_to_generating_rules": bool(apply_to_generating_rules),
    }

    def named(name):
        if data["name"] == None:
            data["name"] = name
            data["key"] = module + "%" + name

    def _uninvokable(args, kwargs):
        _fail("aspects cannot be called directly")

    return api_callable(_uninvokable, data = data, on_export = named)

def _transition_data(value):
    data = api_data(value)
    if type(data) == "dict" and data.get("kind") == "transition":
        return data
    return None

def transition(implementation = None, inputs = [], outputs = []):
    data = {
        "kind": "transition",
        "implementation": implementation,
        "inputs": list(inputs),
        "outputs": list(outputs),
    }
    return api_record(fields = {}, data = data, text = "<transition>")

def exec_group(toolchains = [], exec_compatible_with = []):
    return struct(toolchains = toolchains, exec_compatible_with = exec_compatible_with)

def subrule(implementation, attrs = {}, toolchains = [], fragments = [], subrules = []):
    schema = {}
    for name, value in attrs.items():
        schema[name] = dict(_attr_data(value))
    data = {
        "kind": "subrule",
        "implementation": implementation,
        "attrs": schema,
        "toolchains": list(toolchains),
        "fragments": list(fragments),
        "subrules": list(subrules),
    }

    def call(args, kwargs):
        return implementation(*args, **kwargs)

    return api_callable(call, data = data)

def repository_rule(implementation = None, attrs = {}, local = False, environ = [], configure = False, remotable = False, doc = ""):
    def call(**kwargs):
        _fail("repository rules cannot be called from BUILD or .bzl files")
    return call

def module_extension(implementation = None, tag_classes = {}, doc = "", environ = [], os_dependent = False, arch_dependent = False):
    return struct(implementation = implementation, tag_classes = tag_classes)

def tag_class(attrs = {}, doc = ""):
    return struct(attrs = attrs)

def visibility(value):
    pass

def _build_setting(kind, flag):
    return api_record(data = {"type": kind, "flag": flag}, text = "<build setting " + kind + ">")

config = struct(
    string = lambda flag = False, allow_multiple = False: _build_setting("string", flag),
    bool = lambda flag = False: _build_setting("bool", flag),
    int = lambda flag = False: _build_setting("int", flag),
    string_list = lambda flag = False, repeatable = False: _build_setting("string_list", flag),
    exec = lambda exec_group = None: "exec",
    target = lambda: "target",
    none = lambda: "none",
)

def print(*args, sep = " "):
    pass
'''

_BAZEL_ENGINE_API_ANALYSIS = r'''
_CONFIG = _ENGINE.get("config", {})
_DEFAULT_PATH = "/bin:/usr/bin:/usr/local/bin"
_TOP = 1 << 30

def _short_hash(text):
    # Deterministic 8-hex-char FNV-1a-style hash for transitioned config mnemonics.
    h = 2166136261
    for ch in text.elems():
        h = ((h ^ ord(ch)) * 16777619) % 4294967296
    hex_chars = "0123456789abcdef"
    out = []
    for _ in range(8):
        out.append(hex_chars[h % 16])
        h = h // 16
    return "".join(reversed(out))

def _configuration(name, overrides = None):
    ov = overrides or {}
    is_tool = (name == "exec") or bool(ov.get("is_tool", False))
    cpu = ov.get("cpu") or _CONFIG.get("cpu", "k8")
    if is_tool:
        mode = ov.get("compilation_mode") or "opt"
        base_mnemonic = cpu + "-" + mode + "-exec"
    else:
        mode = ov.get("compilation_mode") or _CONFIG.get("compilation_mode", "fastbuild")
        base_mnemonic = cpu + "-" + mode
    settings = dict(_CONFIG.get("build_settings", {}))
    settings.update(ov.get("settings", {}))
    defines = dict(_CONFIG.get("defines", {}))
    defines.update(ov.get("defines", {}))
    copts = list(ov.get("copts") if "copts" in ov else _CONFIG.get("copts", []))
    cxxopts = list(ov.get("cxxopts") if "cxxopts" in ov else _CONFIG.get("cxxopts", []))
    conlyopts = list(ov.get("conlyopts") if "conlyopts" in ov else _CONFIG.get("conlyopts", []))
    linkopts = list(ov.get("linkopts") if "linkopts" in ov else _CONFIG.get("linkopts", []))
    features = list(ov.get("features") if "features" in ov else _CONFIG.get("features", []))
    disabled_features = list(ov.get("disabled_features") if "disabled_features" in ov else _CONFIG.get("disabled_features", []))
    platforms = list(ov.get("platforms") if "platforms" in ov else _CONFIG.get("platforms", []))
    transition_sig = ov.get("transition_sig", "")
    mnemonic = (base_mnemonic + "-ST-" + transition_sig) if transition_sig else base_mnemonic
    return {
        "name": name,
        "mnemonic": mnemonic,
        "bin": "bazel-out/" + mnemonic + "/bin",
        "testlogs": "bazel-out/" + mnemonic + "/testlogs",
        "compilation_mode": mode,
        "cpu": cpu,
        "is_tool": is_tool,
        "settings": settings,
        "defines": defines,
        "copts": copts,
        "cxxopts": cxxopts,
        "conlyopts": conlyopts,
        "linkopts": linkopts,
        "features": features,
        "disabled_features": disabled_features,
        "platforms": platforms,
    }

def _canonicalize_setting_key(key, repo = ""):
    if key.startswith("//command_line_option:"):
        return key
    if key.startswith("@@"):
        return key
    if key.startswith("@") or key.startswith("//"):
        return _resolve_label(key, repo, "")
    return key

def _intern_transition_config(state, base_config, output_settings):
    # Apply transition output settings on top of base_config and intern by deterministic key.
    ov = {
        "is_tool": base_config["is_tool"],
        "cpu": base_config["cpu"],
        "compilation_mode": base_config["compilation_mode"],
        "settings": dict(base_config["settings"]),
        "defines": dict(base_config["defines"]),
        "copts": list(base_config["copts"]),
        "cxxopts": list(base_config["cxxopts"]),
        "conlyopts": list(base_config["conlyopts"]),
        "linkopts": list(base_config["linkopts"]),
        "features": list(base_config["features"]),
        "disabled_features": list(base_config["disabled_features"]),
        "platforms": list(base_config["platforms"]),
    }
    changed = {}
    for raw_k, val in output_settings.items():
        k = _canonicalize_setting_key(raw_k)
        changed[k] = val
        if k == "//command_line_option:compilation_mode":
            ov["compilation_mode"] = str(val)
        elif k == "//command_line_option:cpu":
            ov["cpu"] = str(val)
        elif k == "//command_line_option:copt":
            ov["copts"] = list(val)
        elif k == "//command_line_option:cxxopt":
            ov["cxxopts"] = list(val)
        elif k == "//command_line_option:conlyopt":
            ov["conlyopts"] = list(val)
        elif k == "//command_line_option:linkopt":
            ov["linkopts"] = list(val)
        elif k == "//command_line_option:features":
            ov["features"] = list(val)
        elif k == "//command_line_option:platforms":
            ov["platforms"] = list(val) if type(val) == "list" else [str(val)]
        elif k == "//command_line_option:define":
            for item in (val if type(val) == "list" else [val]):
                dk, _, dv = str(item).partition("=")
                ov["defines"][dk] = dv
        else:
            ov["settings"][k] = val
    sig_parts = [
        "mode=" + ov["compilation_mode"],
        "cpu=" + ov["cpu"],
        "tool=" + str(ov["is_tool"]),
        "copts=" + repr(ov["copts"]),
        "cxxopts=" + repr(ov["cxxopts"]),
        "features=" + repr(ov["features"]),
        "platforms=" + repr(ov["platforms"]),
        "defines=" + repr(sorted(ov["defines"].items())),
        "settings=" + repr(sorted(ov["settings"].items())),
    ]
    sig = _short_hash("|".join(sig_parts))
    cfg_name = ("exec" if ov["is_tool"] else "target") + "#ST-" + sig
    if cfg_name not in state["configs"]:
        ov["transition_sig"] = sig
        state["configs"][cfg_name] = _configuration(cfg_name, ov)
    return cfg_name

def _read_setting_for_transition(state, config, raw_key):
    k = _canonicalize_setting_key(raw_key)
    if k == "//command_line_option:compilation_mode":
        return config["compilation_mode"]
    if k == "//command_line_option:cpu":
        return config["cpu"]
    if k == "//command_line_option:copt":
        return list(config["copts"])
    if k == "//command_line_option:cxxopt":
        return list(config["cxxopts"])
    if k == "//command_line_option:conlyopt":
        return list(config["conlyopts"])
    if k == "//command_line_option:linkopt":
        return list(config["linkopts"])
    if k == "//command_line_option:features":
        return list(config["features"])
    if k == "//command_line_option:platforms":
        return list(config["platforms"])
    if k == "//command_line_option:define":
        return [dk + "=" + dv for dk, dv in sorted(config["defines"].items())]
    if k in config["settings"]:
        return config["settings"][k]
    rec = state["records"].get(k)
    if rec != None:
        return rec["attrs"].get("build_setting_default")
    return None

def _apply_transition(state, trans_data, base_config, attrs):
    settings_in = {}
    for inp in trans_data["inputs"]:
        settings_in[inp] = _read_setting_for_transition(state, base_config, inp)
    attr_fields = {}
    for k, v in attrs.items():
        if type(v) == "string" and (v.startswith("@@") or v.startswith("//")):
            attr_fields[k] = _make_label(v)
        else:
            attr_fields[k] = v
    res = trans_data["implementation"](settings_in, struct(**attr_fields))
    if type(res) == "list":
        split_map = {}
        for idx, item in enumerate(res):
            split_map[str(idx)] = _intern_transition_config(state, base_config, item)
        return ("split", split_map)
    if type(res) == "dict":
        # Split transition returns {split_key: {setting: value}}, while 1:1 returns {setting: value}.
        is_split = bool(res) and all([type(v) == "dict" and not k.startswith("//") and not k.startswith("@") for k, v in res.items()])
        if is_split:
            split_map = {}
            for sk, item in res.items():
                split_map[sk] = _intern_transition_config(state, base_config, item)
            return ("split", split_map)
        return ("single", _intern_transition_config(state, base_config, res))
    _fail("transition implementation must return a dict or list of dicts")

_ConfigMatchInfo = provider()
_AliasInfo = provider()
_UNBOUND = api_record(text = "<unbound>")

# --- configured targets -----------------------------------------------------

def _target_view(state, label, configured):
    providers = configured["providers"]
    default = providers.get(DefaultInfo)
    fields = {
        "label": _make_label(label),
        "files": getattr(default, "files", None) or _empty_depset(),
        "files_to_run": getattr(default, "files_to_run", None),
        "default_runfiles": getattr(default, "default_runfiles", None),
        "data_runfiles": getattr(default, "data_runfiles", None),
    }
    for name, value in configured.get("legacy", {}).items():
        fields[name] = value
    return api_record(fields = fields, items = providers, identity = ("Target", label, configured["config"]["name"]), text = "<target " + label + ">", data = {"kind": "Target", "label": label, "configured": configured})

def _file_target(state, label, file, config):
    # Matches Bazel's InputFile/OutputFileConfiguredTarget: file targets have empty
    # default/data runfiles and enter runfiles only via `data = [...]` (DefaultInfo.files)
    # or explicit `ctx.runfiles(files = ...)`.
    empty_rf = _runfiles(state, [])
    providers = {DefaultInfo: DefaultInfo(files = depset([file]), default_runfiles = empty_rf, data_runfiles = empty_rf, files_to_run = struct(executable = None, runfiles_manifest = None, repo_mapping_manifest = None))}
    return {"label": label, "config": config, "providers": providers, "kind": "file", "files": [file]}

def _lookup(state, label):
    record = state["records"].get(label)
    if record != None:
        return ("rule", record)
    owner = state["outputs"].get(label)
    if owner != None:
        return ("output", owner)
    repo, package, name = _split_canonical(label)
    if repo.startswith("[unknown repo '"):
        _fail("invalid label '" + label + "': no repository visible as " + repo)
    key = "@@" + repo + "//" + package
    package_record = _PACKAGES.get(key)
    if package_record == None:
        _fail("no such package '" + ("@@" + repo if repo else "") + "//" + package + "': BUILD file not found")
    if name in state["file_index"].get(key, {}):
        return ("source", None)
    for subpackage in package_record.get("subpackages", []):
        if name == subpackage or name.startswith(subpackage + "/"):
            _fail("Label '" + label + "' is invalid because '" + _join(package, subpackage) + "' is a subpackage")
    _fail("no such target '" + label + "': target '" + name + "' not declared in package '" + package + "'")

def _attr_kind(spec):
    return spec["type"]

def _resolve_configurable(state, value, config, label, attribute):
    if type(value) == "dict":
        if "$select" in value:
            matches = []
            default = _UNBOUND
            for condition, item in value["$select"]:
                if condition == "//conditions:default":
                    default = item
                    continue
                matched = _condition_matches(state, condition, config)
                if matched != None:
                    matches.append((condition, item, matched))
            if not matches:
                if default != _UNBOUND:
                    return _resolve_configurable(state, default, config, label, attribute)
                _fail(value.get("$no_match_error") or ("configurable attribute '" + attribute + "' in " + label + " doesn't match this configuration. Would a default condition help?"))
            if len(matches) > 1:
                best = None
                for candidate in matches:
                    if all([_specializes(candidate[2], other[2]) for other in matches]):
                        best = candidate
                if best == None:
                    _fail("Illegal ambiguous match on configurable attribute '" + attribute + "' in " + label + ": " + ", ".join([m[0] for m in matches]))
                return _resolve_configurable(state, best[1], config, label, attribute)
            return _resolve_configurable(state, matches[0][1], config, label, attribute)
        if "$concat" in value:
            left = _resolve_configurable(state, value["$concat"][0], config, label, attribute)
            right = _resolve_configurable(state, value["$concat"][1], config, label, attribute)
            if type(left) == "dict":
                merged = dict(left)
                merged.update(right)
                return merged
            return left + right
        if "$merge" in value:
            merged = dict(_resolve_configurable(state, value["$merge"][0], config, label, attribute))
            merged.update(_resolve_configurable(state, value["$merge"][1], config, label, attribute))
            return merged
        if "$dict" in value:
            return {key: item for key, item in value["$dict"]}
    return value

def _specializes(left, right):
    for key in right:
        if key not in left:
            return False
    return True

def _condition_matches(state, condition, config):
    configured = state["configured"].get(condition + "|" + config["name"])
    if configured == None:
        _fail("internal error: select condition " + condition + " was not analyzed")
    info = configured["providers"].get(_ConfigMatchInfo)
    if info != None:
        return info.settings if info.matches else None
    value = configured["providers"].get(ConstraintValueInfo)
    if value != None:
        return {value.label: True} if value.label in _platform_constraints(state, config) else None
    _fail(condition + " is not a valid select() condition")

# The constraint values of the target platform: the first `--platforms`
# entry's `constraint_values` and those of its parents, as in Bazel, or the
# host's when no platform is selected or its package is not loaded.
def _platform_constraints(state, config):
    platforms = config.get("platforms") or []
    if not platforms:
        return state["constraints"]
    label = _resolve_label(platforms[0], "", "")
    cached = state.setdefault("platform_constraints", {}).get(label)
    if cached != None:
        return cached
    values = {}
    pending = [label]
    seen = {}
    for _ in range(len(state["records"]) + 1):
        if not pending:
            break
        current = pending.pop()
        if current in seen:
            continue
        seen[current] = True
        record = state["records"].get(current)
        if record == None or record.get("rule_kind") != "platform":
            if current == label:
                return state["constraints"]
            continue
        for value in record["attrs"].get("constraint_values") or []:
            values[_resolve_label(value, "", "")] = True
        pending.extend([_resolve_label(parent, "", "") for parent in record["attrs"].get("parents") or []])
    state["platform_constraints"][label] = values
    return values

def _select_conditions(value, out):
    if type(value) == "dict":
        if "$select" in value:
            for condition, item in value["$select"]:
                if condition != "//conditions:default":
                    out[condition] = True
                _select_conditions(item, out)
        elif "$concat" in value:
            _select_conditions(value["$concat"][0], out)
            _select_conditions(value["$concat"][1], out)
        elif "$merge" in value:
            _select_conditions(value["$merge"][0], out)
            _select_conditions(value["$merge"][1], out)

def _rule_for(state, record):
    key = record["rule_key"]
    if key.startswith("native%"):
        rule = _NATIVE_RULES.get(key[len("native%"):])
    else:
        rule = state["rules"].get(key)
    if rule == None:
        _fail("rule class " + key + " for " + record["label"] + " is not available")
    return rule

def _schema_of(state, record):
    return _schema(_rule_data(_rule_for(state, record)))

def _dep_config_plan(state, spec, config, attrs):
    cfg = spec.get("cfg")
    if cfg == "exec":
        return ("single", "exec")
    if cfg != None and type(cfg) != "string":
        tdata = _transition_data(cfg)
        if tdata != None:
            return _apply_transition(state, tdata, config, attrs)
    return ("single", config["name"])

def _dep_config(spec, config):
    cfg = spec.get("cfg")
    if cfg == "exec":
        return "exec"
    return config["name"]

def _dep_labels(kind, value):
    if value == None:
        return []
    if kind == "label":
        return [value]
    if kind == "label_list":
        return list(value)
    if kind == "label_keyed_string_dict":
        return list(value.keys())
    if kind == "string_keyed_label_dict":
        return list(value.values())
    return []

def _resolved_attrs(state, record, config):
    schema = _schema_of(state, record)
    attrs = {}
    for name, spec in schema.items():
        if name in record["attrs"]:
            value = _resolve_configurable(state, record["attrs"][name], config, record["label"], name)
        else:
            value = spec.get("default")
            if value == None:
                value = _type_default(spec["type"])
        attrs[name] = value
    attrs["name"] = record["attrs"]["name"]
    return (schema, attrs)

def _type_default(kind):
    if kind in ["label_list", "string_list", "int_list", "output_list", "license"]:
        return []
    if kind in ["string_dict", "string_list_dict", "label_keyed_string_dict", "string_keyed_label_dict"]:
        return {}
    if kind == "string":
        return ""
    if kind == "int":
        return 0
    if kind == "bool":
        return False
    return None

_NON_DEPENDENCY_ATTRS = ["visibility", "compatible_with", "restricted_to", "applicable_licenses", "package_metadata", "aspect_hints"]

def _matching_toolchain_impls(state, config):
    candidates = []
    seen = {}
    ordered_labels = list(_ENGINE.get("registered_toolchains", [])) + list(_CONFIG.get("extra_toolchains", []))
    for lbl in ordered_labels:
        if lbl in state["records"] and lbl not in seen:
            seen[lbl] = True
            candidates.append(lbl)
    for lbl in sorted(state["records"].keys()):
        rec = state["records"][lbl]
        if rec.get("rule_kind") == "toolchain" and lbl not in seen:
            seen[lbl] = True
            candidates.append(lbl)
    return candidates

def _analyze(state, requests):
    order = []
    stack = [(label, config, 0) for label, config in reversed(requests)]
    active = {}
    for _ in range(_TOP):
        if not stack:
            break
        label, config_name, stage = stack[-1]
        key = label + "|" + config_name
        if key in state["configured"]:
            stack.pop()
            continue
        config = state["configs"][config_name]
        kind, record = _lookup(state, label)
        if kind == "source":
            stack.pop()
            state["configured"][key] = _file_target(state, label, _source_file(label), config)
            continue
        if kind == "output":
            owner = record + "|" + config_name
            if owner not in state["configured"]:
                if owner in active:
                    _fail("cycle in dependency graph at " + label)
                stack.append((record, config_name, 0))
                continue
            stack.pop()
            state["configured"][key] = _file_target(state, label, state["configured"][owner]["outputs"][label], config)
            continue
        if stage == 0:
            if key in active:
                _fail("cycle in dependency graph: " + " -> ".join([entry[0] for entry in stack if entry[0] in [k.split("|")[0] for k in active]] + [label]))
            active[key] = True
            conditions = {}
            for value in record["attrs"].values():
                _select_conditions(value, conditions)
            stack[-1] = (label, config_name, 1)
            for condition in sorted(conditions.keys()):
                if condition + "|" + config_name not in state["configured"]:
                    stack.append((condition, config_name, 0))
            rdata = _rule_data(_rule_for(state, record))
            if rdata.get("toolchains") and not state.get("toolchains_scheduled"):
                state["toolchains_scheduled"] = True
                for tc_lbl in _matching_toolchain_impls(state, config):
                    if tc_lbl + "|" + config_name not in state["configured"]:
                        stack.append((tc_lbl, config_name, 0))
            continue
        if stage == 1:
            rdata = _rule_data(_rule_for(state, record))
            schema, attrs = _resolved_attrs(state, record, config)
            rule_cfg = rdata.get("cfg")
            if rule_cfg != None:
                tdata = _transition_data(rule_cfg)
                if tdata != None:
                    mode, dest = _apply_transition(state, tdata, config, attrs)
                    dest_cfg = dest if mode == "single" else list(dest.values())[0]
                    if dest_cfg != config_name:
                        trans_key = label + "|" + dest_cfg
                        if trans_key not in state["configured"]:
                            stack[-1] = (label, config_name, 3)
                            state["pending"][key] = ("incoming_redirect", trans_key)
                            stack.append((label, dest_cfg, 0))
                            continue
                        stack.pop()
                        active.pop(key)
                        state["configured"][key] = state["configured"][trans_key]
                        order.append(key)
                        continue
            tcw = attrs.get("target_compatible_with") or []
            if tcw:
                platform_cs = _platform_constraints(state, config)
                early_unmet = []
                for c_lbl in tcw:
                    c_conf = state["configured"].get(c_lbl + "|" + config_name)
                    if c_conf != None:
                        c_val = c_conf["providers"].get(ConstraintValueInfo)
                        c_match = c_conf["providers"].get(_ConfigMatchInfo)
                        if c_val != None and c_val.label not in platform_cs:
                            early_unmet.append(c_lbl)
                        elif c_val == None and c_match != None and not c_match.matches:
                            early_unmet.append(c_lbl)
                    elif c_lbl not in platform_cs and c_lbl in state["records"] and state["records"][c_lbl]["rule_kind"] == "constraint_value":
                        early_unmet.append(c_lbl)
                if early_unmet:
                    stack.pop()
                    active.pop(key)
                    state["configured"][key] = {
                        "label": label,
                        "kind": rdata.get("name"),
                        "record": record,
                        "config": config,
                        "attrs": attrs,
                        "outputs": {},
                        "providers": {DefaultInfo: DefaultInfo(files = _empty_depset())},
                        "incompatible": True,
                        "unmet": early_unmet,
                        "dep_plans": {},
                        "repos": {_split_canonical(label)[0]: True},
                    }
                    order.append(key)
                    continue
            dep_plans = {}
            for name, spec in schema.items():
                if name in _NON_DEPENDENCY_ATTRS or spec["type"] in ["output", "output_list"]:
                    continue
                dep_plans[name] = _dep_config_plan(state, spec, config, attrs)
            state["pending"][key] = (schema, attrs, dep_plans)
            stack[-1] = (label, config_name, 2)
            for name, spec in schema.items():
                if name not in dep_plans:
                    continue
                plan_mode, plan_val = dep_plans[name]
                cfgs = [plan_val] if plan_mode == "single" else list(plan_val.values())
                for dep in _dep_labels(spec["type"], attrs.get(name)):
                    for target_config in cfgs:
                        if dep + "|" + target_config not in state["configured"]:
                            stack.append((dep, target_config, 0))
            continue
        if stage == 3:
            stack.pop()
            active.pop(key)
            _, trans_key = state["pending"].pop(key)
            state["configured"][key] = state["configured"][trans_key]
            order.append(key)
            continue
        stack.pop()
        active.pop(key)
        schema, attrs, dep_plans = state["pending"].pop(key)
        state["configured"][key] = _analyze_rule(state, record, schema, attrs, config, dep_plans)
        order.append(key)
    return order

# --- aspect execution & toolchain resolution --------------------------------

def _target_has_required_providers(providers, required):
    if not required:
        return True
    for entry in required:
        if type(entry) in ["list", "tuple"]:
            if all([p in providers for p in entry]):
                return True
        else:
            if entry in providers:
                return True
    return False

def _apply_aspect(state, configured, aspect_data):
    aspect_key = aspect_data.get("key") or str(aspect_data.get("name") or "anon_aspect")
    target_key = configured["label"] + "|" + configured["config"]["name"]
    cache_key = target_key + "::" + aspect_key
    if cache_key in state["aspect_configured"]:
        return state["aspect_configured"][cache_key]
    if configured.get("kind") == "file" or "record" not in configured:
        state["aspect_configured"][cache_key] = {}
        return {}
    record = configured["record"]
    schema = _schema_of(state, record)
    attrs = configured.get("attrs", {})
    config = configured["config"]
    dep_plans = configured.get("dep_plans", {})
    attr_aspects = aspect_data.get("attr_aspects", [])
    propagate_all = "*" in attr_aspects

    rule_attr_values = {}
    rule_files_values = {}
    rule_file_values = {}
    for key, spec in schema.items():
        kind = spec["type"]
        val = attrs.get(key)
        if kind not in _LABEL_TYPES or key in _NON_DEPENDENCY_ATTRS:
            rule_attr_values[key] = val
            continue
        plan = dep_plans.get(key, ("single", _dep_config(spec, config)))
        dep_cfg = plan[1] if plan[0] == "single" else list(plan[1].values())[0]
        recurse = [aspect_data] if (propagate_all or key in attr_aspects) else []
        if kind == "label":
            t = _dep_target(state, val, dep_cfg, recurse) if val != None else None
            rule_attr_values[key] = t
            tlist = [t] if t != None else []
        elif kind == "label_list":
            tlist = [_dep_target(state, item, dep_cfg, recurse) for item in val]
            rule_attr_values[key] = tlist
        elif kind == "label_keyed_string_dict":
            rule_attr_values[key] = {_dep_target(state, item, dep_cfg, recurse): txt for item, txt in val.items()}
            tlist = list(rule_attr_values[key].keys())
        else:
            rule_attr_values[key] = {txt: _dep_target(state, item, dep_cfg, recurse) for txt, item in val.items()}
            tlist = list(rule_attr_values[key].values())
        files = []
        for t in tlist:
            files.extend(_files_of(t))
        rule_files_values[key] = files
        rule_file_values[key] = files[0] if files else None
    rule_attr_values["name"] = attrs.get("name", "")

    if not _target_has_required_providers(configured["providers"], aspect_data.get("required_providers", [])):
        state["aspect_configured"][cache_key] = {}
        return {}

    aspect_attr_vals = {}
    for aname, aspec in aspect_data.get("attrs", {}).items():
        default = aspec.get("default")
        if aspec["type"] == "label" and default != None:
            if default + "|" + config["name"] not in state["configured"]:
                _analyze(state, [(default, config["name"])])
            aspect_attr_vals[aname] = _dep_target(state, default, config["name"])
        else:
            aspect_attr_vals[aname] = default if default != None else _type_default(aspec["type"])

    holder = []
    aspect_actions = _make_actions(state, configured, config, holder)
    tc_record = _resolve_toolchains_for_rule(state, aspect_data, config, configured["label"])
    aspect_ctx = api_record(fields = {
        "label": _make_label(configured["label"]),
        "attr": struct(**aspect_attr_vals),
        "rule": struct(
            attr = struct(**rule_attr_values),
            files = struct(**rule_files_values),
            file = struct(**rule_file_values),
            kind = configured.get("kind", ""),
            label = _make_label(configured["label"]),
        ),
        "actions": aspect_actions,
        "bin_dir": struct(path = config["bin"]),
        "genfiles_dir": struct(path = config["bin"]),
        "workspace_name": _ENGINE.get("workspace_name", "_main"),
        "configuration": struct(coverage_enabled = False, default_shell_env = {"PATH": _DEFAULT_PATH}, host_path_separator = ":", is_tool_configuration = lambda: config["is_tool"], short_id = config["mnemonic"]),
        "toolchains": tc_record,
        "runfiles": lambda files = [], transitive_files = None, collect_data = False, collect_default = False, symlinks = {}, root_symlinks = {}: _runfiles(state, files, transitive_files, symlinks, root_symlinks),
        "var": _make_variables(state, config),
        "features": list(config["features"]),
        "disabled_features": list(config["disabled_features"]),
        "fragments": _make_fragments(config),
        "aspect_ids": [aspect_key],
    }, text = "<aspect_ctx for " + aspect_key + " on " + configured["label"] + ">")
    holder.append(aspect_ctx)
    target_view = _target_view(state, configured["label"], configured)
    result = aspect_data["implementation"](target_view, aspect_ctx)
    out_providers = {}
    if result == None:
        result = []
    if type(result) not in ["list", "tuple"]:
        result = [result]
    for value in result:
        inst = _instance_data(value)
        if inst != None:
            out_providers[inst["provider"]] = value
    state["aspect_configured"][cache_key] = out_providers
    return out_providers

def _resolve_toolchains_for_rule(state, rule_data, config, owner_label):
    declared = rule_data.get("toolchains", [])
    if not declared:
        return api_record(items = {}, text = "<toolchain context>")
    repo, package, _ = _split_canonical(owner_label)
    cfg_key = config["name"]
    if cfg_key not in state["toolchain_resolved"]:
        tc_map = {}
        constraints = _platform_constraints(state, config)
        for tc_lbl in _matching_toolchain_impls(state, config):
            configured_tc = state["configured"].get(tc_lbl + "|" + cfg_key)
            if configured_tc == None:
                continue
            attrs = configured_tc.get("attrs", {})
            tc_type = attrs.get("toolchain_type")
            if not tc_type or tc_type in tc_map:
                continue
            ok = True
            for c_lbl in (attrs.get("target_compatible_with") or []) + (attrs.get("exec_compatible_with") or []):
                if c_lbl not in constraints:
                    ok = False
                    break
            if not ok:
                continue
            for setting_lbl in (attrs.get("target_settings") or []):
                if _condition_matches(state, setting_lbl, config) == None:
                    ok = False
                    break
            if not ok:
                continue
            impl_lbl = attrs.get("toolchain")
            if impl_lbl != None:
                impl_cfg = state["configured"].get(impl_lbl + "|" + cfg_key)
                if impl_cfg != None:
                    tc_info = impl_cfg["providers"].get(ToolchainInfo)
                    if tc_info != None:
                        tc_map[tc_type] = tc_info
        default_cc = ToolchainInfo(cc_toolchain = _cc_default_toolchain())
        for cc_tt in ["@@bazel_tools//tools/cpp:toolchain_type", "@@rules_cc//cc:toolchain_type", "@@rules_cc+//cc:toolchain_type"]:
            if cc_tt not in tc_map:
                tc_map[cc_tt] = default_cc
        if "@@bazel_tools//tools/test:default_test_toolchain_type" not in tc_map:
            tc_map["@@bazel_tools//tools/test:default_test_toolchain_type"] = ToolchainInfo()
        default_sh = ToolchainInfo(path = _cc_tool("bash") or "/bin/bash")
        for sh_tt in ["@@bazel_tools//tools/sh:toolchain_type", "@@rules_shell//shell:toolchain_type", "@@rules_shell+//shell:toolchain_type"]:
            if sh_tt not in tc_map:
                tc_map[sh_tt] = default_sh
        default_py = ToolchainInfo(py3_runtime = PyRuntimeInfo(interpreter_path = _cc_tool("python3") or "/usr/bin/python3", python_version = "PY3", files = _empty_depset()))
        for py_tt in ["@@bazel_tools//tools/python:toolchain_type", "@@rules_python//python:toolchain_type", "@@rules_python+//python:toolchain_type"]:
            if py_tt not in tc_map:
                tc_map[py_tt] = default_py
        state["toolchain_resolved"][cfg_key] = tc_map
    tc_map = state["toolchain_resolved"][cfg_key]

    items = {}
    for entry in declared:
        mandatory = True
        raw_name = entry
        if type(entry) == "struct" and hasattr(entry, "toolchain_type"):
            raw_name = entry.toolchain_type
            mandatory = bool(getattr(entry, "mandatory", True))
        if _is_label(raw_name):
            canonical = api_data(raw_name)["canonical"]
            raw_str = str(raw_name)
        else:
            raw_str = str(raw_name)
            canonical = _resolve_label(raw_str, repo, package)
        resolved = tc_map.get(canonical)
        if resolved == None and mandatory:
            _fail(owner_label + ": no matching toolchain found for toolchain type " + canonical)
        items[canonical] = resolved
        items[raw_str] = resolved
        items[_make_label(canonical)] = resolved
        if canonical.startswith("@@//"):
            items[canonical[2:]] = resolved
    return api_record(items = items, text = "<toolchain context>")

# --- rule contexts ----------------------------------------------------------

def _dep_target(state, dep, config_name, aspects = []):
    configured = state["configured"][dep + "|" + config_name]
    alias = configured.get("alias")
    if alias != None:
        configured = alias
    if not aspects:
        return _target_view(state, configured["label"], configured)
    merged_providers = dict(configured["providers"])
    for asp in aspects:
        adata = _aspect_data(asp) if type(asp) != "dict" else asp
        if adata != None:
            merged_providers.update(_apply_aspect(state, configured, adata))
    merged_cfg = dict(configured)
    merged_cfg["providers"] = merged_providers
    return _target_view(state, configured["label"], merged_cfg)

def _files_of(target):
    return target.files.to_list()

def _output_file(state, config, label, owner):
    repo, package, name = _split_canonical(label)
    relative = _join(package, name)
    path = _join(config["bin"], _repo_root(repo), relative)
    return _declare(state, path, _short_path(repo, relative), config["bin"], owner, repo)

def _declare(state, path, short_path, root, owner, repo, is_directory = False, is_symlink = False):
    if path in state["declared"]:
        _fail("output file '" + path + "' is declared by both " + state["declared"][path] + " and " + owner)
    state["declared"][path] = owner
    return _make_file(path, short_path, root, False, owner, is_directory = is_directory, repo = repo, is_symlink = is_symlink)

def _analyze_rule(state, record, schema, attrs, config, dep_plans = {}):
    label = record["label"]
    rule = _rule_for(state, record)
    data = _rule_data(rule)
    repo, package, name = _split_canonical(label)
    configured = {
        "label": label,
        "config": config,
        "kind": data["name"],
        "outputs": {},
        "providers": {},
        "record": record,
        "dep_plans": dep_plans,
        "repos": _transitive_repos(state, repo, schema, attrs, config, dep_plans),
    }
    for output_label in record.get("outputs", []):
        configured["outputs"][output_label] = _output_file(state, config, output_label, label)
    hidden = _hidden_dependency(state, label, schema, attrs)
    if hidden != None:
        configured["visibility_error"] = hidden
    if data["name"] == "alias":
        actual = _dep_target(state, attrs["actual"], config["name"])
        return {"visibility_error": hidden, "label": label, "config": config, "alias": api_data(actual)["configured"], "providers": api_data(actual)["configured"]["providers"], "outputs": {}, "repos": configured["repos"], "incompatible": api_data(actual)["configured"].get("incompatible", False), "unmet": [], "incompatible_through": attrs["actual"] if api_data(actual)["configured"].get("incompatible") else None}
    unmet = _incompatible(state, attrs, config)
    through = None if unmet else _incompatible_dependency(state, schema, attrs, config, dep_plans)
    ctx = _make_ctx(state, record, data, schema, attrs, config, configured, dep_plans)
    if unmet or through != None:
        configured["incompatible"] = True
        configured["unmet"] = unmet
        configured["incompatible_through"] = through
        configured["providers"] = {DefaultInfo: DefaultInfo(files = _empty_depset())}
        return configured
    if data.get("native"):
        result = data["implementation"](ctx, configured, state)
    else:
        result = data["implementation"](ctx)
    providers = {}
    if result == None:
        result = []
    if type(result) != "list" and type(result) != "tuple":
        if _instance_data(result) != None:
            result = [result]
        else:
            _fail(label + ": rule implementation must return a list of providers")
    for value in result:
        instance = _instance_data(value)
        if instance == None:
            _fail(label + ": rule implementation returned a non-provider value of type " + type(value))
        if instance["provider"] in providers:
            _fail(label + ": multiple values for provider " + str(_provider_data(instance["provider"])["name"]))
        providers[instance["provider"]] = value
    for required_p in data.get("provides", []):
        if required_p not in providers:
            pname = _provider_data(required_p)["name"] if _provider_data(required_p) != None else str(required_p)
            _fail(label + ": rule declared provides=[" + str(pname) + "] but implementation did not return it")
    _finish_default_info(state, ctx, data, configured, providers, config)
    configured["providers"] = providers
    _check_generated(state, configured)
    return configured

# Bazel refuses a dependency its consumer cannot see. Checked for explicit
# attributes between targets of the main repository; implicit attributes
# belong to the rule, and external repositories are trusted as loaded.
# Returns the first hidden dependency, or None, so only the consumer fails.
def _hidden_dependency(state, label, schema, attrs):
    repo, package, _ = _split_canonical(label)
    if repo != "":
        return
    for name, spec in schema.items():
        if name.startswith("_") or name in _NON_DEPENDENCY_ATTRS or name == "target_compatible_with" or spec["type"] not in _LABEL_TYPES:
            continue
        for dep in _dep_labels(spec["type"], attrs.get(name)):
            dep_repo, dep_package, _ = _split_canonical(dep)
            if dep_repo != "" or dep_package == package:
                continue
            owner = state["records"].get(dep)
            if owner == None and dep in state["outputs"]:
                owner = state["records"].get(state["outputs"][dep])
            if owner == None or owner.get("kind") != "rule":
                continue
            if not _visibility_allows(state, owner["attrs"].get("visibility") or [], package, {}):
                return owner["label"]
    return None

def _visibility_allows(state, entries, package, seen):
    for entry in entries:
        _, entry_package, entry_name = _split_canonical(entry)
        if entry_package == "visibility":
            if entry_name == "public":
                return True
        elif entry_name == "__pkg__":
            if entry_package == package:
                return True
        elif entry_name == "__subpackages__":
            if entry_package == "" or package == entry_package or package.startswith(entry_package + "/"):
                return True
        elif _package_group_allows(state, entry, package, seen):
            return True
    return False

def _package_group_allows(state, label, package, seen):
    if label in seen:
        return False
    seen[label] = True
    record = state["records"].get(label)
    if record == None or record.get("rule_kind") != "package_group":
        return False
    allowed = False
    for spec in record["attrs"].get("packages") or []:
        negated = spec.startswith("-")
        pattern = spec[1:] if negated else spec
        if pattern == "public":
            matched = True
        elif pattern == "private" or not pattern.startswith("//"):
            matched = False
        elif pattern.endswith("/..."):
            prefix = pattern[2:-4]
            matched = prefix == "" or package == prefix or package.startswith(prefix + "/")
        else:
            matched = package == pattern[2:]
        if matched and negated:
            return False
        allowed = allowed or matched
    if allowed:
        return True
    for include in record["attrs"].get("includes") or []:
        if _package_group_allows(state, include, package, seen):
            return True
    return False

def _transitive_repos(state, repo, schema, attrs, config, dep_plans = {}):
    repos = {repo: True}
    for name, spec in schema.items():
        if name in _NON_DEPENDENCY_ATTRS or spec["type"] not in _LABEL_TYPES:
            continue
        plan = dep_plans.get(name, ("single", _dep_config(spec, config)))
        cfgs = [plan[1]] if plan[0] == "single" else list(plan[1].values())
        for dep in _dep_labels(spec["type"], attrs.get(name)):
            for target_config in cfgs:
                configured = state["configured"].get(dep + "|" + target_config)
                if configured == None:
                    continue
                for item in configured.get("repos", {_split_canonical(dep)[0]: True}):
                    repos[item] = True
    return repos

# The `target_compatible_with` labels the configuration does not satisfy.
def _incompatible(state, attrs, config):
    unmet = []
    for constraint in attrs.get("target_compatible_with") or []:
        configured = state["configured"].get(constraint + "|" + config["name"])
        if configured == None:
            continue
        value = configured["providers"].get(ConstraintValueInfo)
        if value != None and value.label not in _platform_constraints(state, config):
            unmet.append(constraint)
        elif value == None and configured["providers"].get(_ConfigMatchInfo) != None and not configured["providers"][_ConfigMatchInfo].matches:
            unmet.append(constraint)
    return unmet

# As in Bazel, a target that depends on an incompatible target is itself
# incompatible, so its implementation never sees the missing dependency.
# Returns the label of the first such dependency, or None.
def _incompatible_dependency(state, schema, attrs, config, dep_plans):
    for name, spec in schema.items():
        if name in _NON_DEPENDENCY_ATTRS or name == "target_compatible_with" or spec["type"] not in _LABEL_TYPES:
            continue
        plan = dep_plans.get(name, ("single", _dep_config(spec, config)))
        cfgs = [plan[1]] if plan[0] == "single" else list(plan[1].values())
        for dep in _dep_labels(spec["type"], attrs.get(name)):
            for target_config in cfgs:
                configured = state["configured"].get(dep + "|" + target_config)
                if configured != None and configured.get("incompatible"):
                    return dep
    return None

def _check_generated(state, configured):
    for path, owner in configured.get("declared", {}).items():
        if path not in state["generating"]:
            _fail(configured["label"] + ": output '" + path + "' was declared but not created by any action")

def _finish_default_info(state, ctx, data, configured, providers, config):
    default = providers.get(DefaultInfo)
    predeclared = list(configured["outputs"].values())
    executable = None
    if getattr(default, "executable", None) != None:
        executable = default.executable
    elif data.get("executable"):
        executable = configured.get("predeclared_executable")
    if data.get("executable") and executable == None:
        _fail(configured["label"] + ": executable rules must create an executable")
    if getattr(default, "files", None) != None:
        files = default.files
    else:
        files = depset(predeclared + ([executable] if executable != None and executable not in predeclared else []))
    runfiles = None
    data_runfiles = None
    if default != None:
        runfiles = getattr(default, "default_runfiles", None) or getattr(default, "runfiles", None)
        data_runfiles = getattr(default, "data_runfiles", None) or runfiles
    if runfiles == None:
        runfiles = _runfiles(state, [])
    if data_runfiles == None:
        data_runfiles = runfiles
    files_to_run = struct(executable = None, runfiles_manifest = None, repo_mapping_manifest = None)
    if executable != None and _file_data(executable)["path"] not in state["generating"] and not _file_data(executable)["is_source"]:
        _fail(configured["label"] + ": the rule's executable '" + _file_data(executable)["path"] + "' was not created by any action")
    if executable != None and data.get("runfiles_support", True):
        runfiles = _merge_runfiles(state, [_runfiles(state, [executable]), runfiles])
        data_runfiles = _merge_runfiles(state, [_runfiles(state, [executable]), data_runfiles])
        tree = _emit_runfiles_tree(state, configured, executable, runfiles, config)
        files_to_run = struct(executable = executable, runfiles_manifest = tree["manifest"], repo_mapping_manifest = tree["repo_mapping"], _runfiles_tree = tree["tree"])
        configured["runfiles_tree"] = tree
        state["executables"][_file_data(executable)["path"]] = files_to_run
    elif executable != None:
        files_to_run = struct(executable = executable, runfiles_manifest = None, repo_mapping_manifest = None, _runfiles_tree = None)
    providers[DefaultInfo] = DefaultInfo(files = files, default_runfiles = runfiles, data_runfiles = data_runfiles, files_to_run = files_to_run, executable = executable)
    configured["executable"] = executable
    if data.get("test"):
        _emit_test(state, configured, executable, providers, config)

# --- runfiles ---------------------------------------------------------------

def _runfiles_data(value):
    data = api_data(value)
    if type(data) == "dict" and data.get("kind") == "runfiles":
        return data
    return None

def _make_runfiles(state, files, symlinks, root_symlinks, empty):
    data = {"kind": "runfiles", "files": files, "symlinks": symlinks, "root_symlinks": root_symlinks, "empty_filenames": empty}

    def merge(other):
        return _merge_runfiles(state, [result[0], other])

    def merge_all(others):
        return _merge_runfiles(state, [result[0]] + list(others))

    result = [api_record(fields = {"files": files, "symlinks": symlinks, "root_symlinks": root_symlinks, "empty_filenames": empty, "merge": merge, "merge_all": merge_all}, data = data, text = "<runfiles>")]
    return result[0]

def _runfiles(state, files, transitive_files = None, symlinks = {}, root_symlinks = {}):
    links = []
    for path, file in symlinks.items():
        links.append(_symlink_entry(path, file))
    roots = []
    for path, file in root_symlinks.items():
        roots.append(_symlink_entry(path, file))
    return _make_runfiles(state, depset(list(files), transitive = [transitive_files] if transitive_files != None else []), depset(links), depset(roots), _empty_depset())

def _symlink_entry(path, file):
    if type(file) != "string" and _file_data(file) == None:
        _fail("runfiles symlinks must map paths to Files")
    return api_record(fields = {"path": path, "target_file": file}, identity = ("SymlinkEntry", path, _file_data(file)["path"]), text = "SymlinkEntry(" + path + ")")

def _merge_runfiles(state, values):
    files = []
    symlinks = []
    roots = []
    empty = []
    for value in values:
        if value == None:
            continue
        data = _runfiles_data(value)
        if data == None:
            _fail("expected runfiles, got " + type(value))
        files.append(data["files"])
        symlinks.append(data["symlinks"])
        roots.append(data["root_symlinks"])
        empty.append(data["empty_filenames"])
    return _make_runfiles(state, depset(transitive = files), depset(transitive = symlinks), depset(transitive = roots), depset(transitive = empty))

def _runfiles_path(file):
    data = _file_data(file)
    short = data["short_path"]
    if short.startswith("../"):
        return short[3:]
    return _ENGINE.get("workspace_name", "_main") + "/" + short

def _runfiles_entries(runfiles):
    data = _runfiles_data(runfiles)
    entries = {}
    for file in data["files"].to_list():
        entries[_runfiles_path(file)] = _file_data(file)["path"]
    workspace = _ENGINE.get("workspace_name", "_main")
    for entry in data["symlinks"].to_list():
        entries[workspace + "/" + entry.path] = _file_data(entry.target_file)["path"]
    for entry in data["root_symlinks"].to_list():
        entries[entry.path] = _file_data(entry.target_file)["path"]
    return entries

def _merge_mapping_rows(first, second, mappings):
    # Consecutive module extension repos with identical mappings share one row.
    if first.count("+") < 2 or second.count("+") < 2:
        return False
    if first[:first.rfind("+") + 1] != second[:second.rfind("+") + 1]:
        return False
    return mappings[first] == mappings[second]

def _repo_mapping_content(runfiles, transitive_repos):
    data = _runfiles_data(runfiles)
    workspace = _ENGINE.get("workspace_name", "_main")
    in_paths = {}
    for file in data["files"].to_list():
        in_paths[_file_data(file)["repo"]] = True
    if data["symlinks"].to_list():
        in_paths[""] = True
    for entry in data["root_symlinks"].to_list():
        in_paths[entry.path.split("/")[0]] = True
    names = sorted([repo for repo in transitive_repos if repo in _REPOS])
    mappings = {repo: _REPOS[repo]["mapping"] for repo in names}
    lines = []
    index = 0
    for _ in range(len(names) + 1):
        if index >= len(names):
            break
        first = names[index]
        size = 1
        for _ in range(len(names)):
            if index + size < len(names) and _merge_mapping_rows(first, names[index + size], mappings):
                size += 1
            else:
                break
        source = first if size == 1 else first[:first.rfind("+") + 1] + "*"
        for apparent in sorted(mappings[first].keys()):
            canonical = mappings[first][apparent]
            if apparent and canonical in in_paths:
                lines.append(source + "," + apparent + "," + (workspace if canonical == "" else canonical))
        index += size
    return "".join([line + "\n" for line in lines])

def _symlink_targets(runfiles):
    data = _runfiles_data(runfiles)
    return [entry.target_file for entry in data["symlinks"].to_list() + data["root_symlinks"].to_list()]

def _emit_runfiles_tree(state, configured, executable, runfiles, config):
    data = _file_data(executable)
    base = data["path"]
    owner = configured["label"]
    repo = data["repo"]
    short = data["short_path"]
    entries = _runfiles_entries(runfiles)
    repo_mapping = _declare(state, base + ".repo_mapping", short + ".repo_mapping", config["bin"], owner, repo)
    entries["_repo_mapping"] = base + ".repo_mapping"
    manifest = _declare(state, base + ".runfiles_manifest", short + ".runfiles_manifest", config["bin"], owner, repo)
    links = _declare(state, base + ".runfiles/MANIFEST", short + ".runfiles/MANIFEST", config["bin"], owner, repo)
    tree = _declare(state, base + ".runfiles", short + ".runfiles", config["bin"], owner, repo, is_directory = True)
    _record_action(state, configured, config, {"mnemonic": "RepoMappingManifest", "kind": "write", "inputs": [], "outputs": [repo_mapping], "file_contents": _repo_mapping_content(runfiles, configured["repos"]), "is_executable": False})
    content = "".join([name + " " + entries[name] + "\n" for name in sorted(entries.keys())])
    _record_action(state, configured, config, {"mnemonic": "SourceSymlinkManifest", "kind": "write", "inputs": [], "outputs": [manifest], "file_contents": content, "is_executable": False})
    _record_action(state, configured, config, {"mnemonic": "SymlinkTree", "kind": "symlink_tree", "inputs": [manifest], "outputs": [links]})
    _record_action(state, configured, config, {"mnemonic": "RunfilesTree", "kind": "runfiles_tree", "inputs": depset([links, repo_mapping] + _symlink_targets(runfiles), transitive = [_runfiles_data(runfiles)["files"]]), "outputs": [tree], "entries": entries})
    return {"manifest": manifest, "repo_mapping": repo_mapping, "tree": tree, "links": links, "entries": entries}

def _emit_test(state, configured, executable, providers, config):
    label = configured["label"]
    repo, package, name = _split_canonical(label)
    attrs = configured["attrs"]
    logs = _join(config["testlogs"], _repo_root(repo), package, name)
    outputs = []
    for file in ["test.log", "test.xml", "test.cache_status", "test.outputs"]:
        outputs.append(_declare(state, logs + "/" + file, logs + "/" + file, config["testlogs"], label, repo, is_directory = file == "test.outputs"))
    tree = configured["runfiles_tree"]["tree"]
    environment = providers.get(RunEnvironmentInfo)
    env = dict(attrs.get("env") or {})
    inherited = list(attrs.get("env_inherit") or [])
    if environment != None:
        env.update(getattr(environment, "environment", {}) or {})
        inherited.extend(getattr(environment, "inherited_environment", []) or [])
    _record_action(state, configured, config, {"mnemonic": "TestRunner", "kind": "test", "arguments": ["external/bazel_tools/tools/test/test-setup.sh", _file_data(executable)["short_path"]], "inputs": [tree, _source_file("@@bazel_tools//tools/test:test-setup.sh"), _source_file("@@bazel_tools//tools/test:generate-xml.sh")], "outputs": outputs, "env": {"PATH": _DEFAULT_PATH}})
    configured["test"] = {
        "executable": _file_data(executable)["path"],
        "runfiles": _file_data(tree)["path"],
        "size": attrs.get("size") or "medium",
        "timeout": attrs.get("timeout") or "",
        "shard_count": attrs.get("shard_count") or 0,
        "env": {key: _expand_location_text(state, configured, value) for key, value in env.items()},
        "env_inherit": inherited,
        "args": [_expand_location_text(state, configured, arg) for arg in (attrs.get("args") or [])],
        "logs": logs,
    }

# --- actions ----------------------------------------------------------------

def _record_action(state, configured, config, action):
    action["owner"] = configured["label"]
    action["config"] = config["mnemonic"]
    for output in action["outputs"]:
        path = _file_data(output)["path"]
        if path in state["generating"]:
            _fail(configured["label"] + ": output '" + path + "' is generated by more than one action")
        state["generating"][path] = len(state["actions"])
    state["actions"].append(action)

def _as_files(value, what):
    if value == None:
        return []
    if _depset_data(value) != None:
        return [value]
    if type(value) not in ["list", "tuple"]:
        _fail(what + " must be a list or depset of Files, got " + type(value))
    return list(value)

def _input_depset(direct, transitive):
    return depset(direct, transitive = transitive)

def _split_inputs(values, what):
    direct = []
    transitive = []
    for value in values:
        if _depset_data(value) != None:
            transitive.append(value)
        elif _file_data(value) != None:
            direct.append(value)
        else:
            _fail(what + " must contain Files, got " + type(value))
    return (direct, transitive)

def _tool_inputs(state, tools):
    direct = []
    transitive = []
    for tool in tools:
        if _depset_data(tool) != None:
            transitive.append(tool)
            for file in tool.to_list():
                runner = state["executables"].get(_file_data(file)["path"])
                if runner != None:
                    direct.append(runner._runfiles_tree)
            continue
        file = _file_data(tool)
        if file != None:
            direct.append(tool)
            runner = state["executables"].get(file["path"])
            if runner != None:
                direct.append(runner._runfiles_tree)
            continue
        runner = getattr(tool, "executable", None)
        if runner != None:
            direct.append(runner)
            tree = getattr(tool, "_runfiles_tree", None)
            if tree != None:
                direct.append(tree)
            continue
        _fail("tools must contain Files or FilesToRunProvider values, got " + type(tool))
    return (direct, transitive)

def _arg_string(value):
    file = _file_data(value)
    if file != None:
        return file["path"]
    if _is_label(value):
        return api_data(value)["canonical"]
    if type(value) == "string":
        return value
    return str(value)

def _expand_args(value):
    data = api_data(value)
    if type(data) == "dict" and data.get("kind") == "Args":
        return _args_values(data)
    return [_arg_string(value)]

def _shell_quote(value):
    if value and all([character in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789@%_-+=:,./" for character in value.elems()]):
        return value
    return "'" + value.replace("'", "'\\''") + "'"

def _command_line(state, configured, config, arguments, outputs):
    argv = []
    param_index = 0
    for value in arguments:
        data = api_data(value)
        if type(data) == "dict" and data.get("kind") == "Args":
            values = _args_values(data)
            settings = data["settings"]
            if settings["param_file"] != None and settings["use_always"]:
                primary = _file_data(outputs[0])
                path = primary["path"] + "-" + str(param_index) + ".params"
                param_index += 1
                file = _declare(state, path, primary["short_path"] + "-" + str(param_index) + ".params", config["bin"], configured["label"], primary["repo"])
                _record_action(state, configured, config, {"mnemonic": "ParamFile", "kind": "write", "inputs": [], "outputs": [file], "file_contents": _param_file_content(values, settings["format"]), "is_executable": False})
                argv.append(settings["param_file"].replace("%s", path))
                configured.setdefault("param_files", []).append(file)
                configured["_last_param_file"] = file
            else:
                argv.extend(values)
        else:
            argv.append(_arg_string(value))
    return argv

def _param_file_content(values, format):
    if format == "shell":
        return "".join([_shell_quote(value) + "\n" for value in values])
    return "".join([value + "\n" for value in values])

def _make_actions(state, configured, config, ctx_holder):
    label = configured["label"]
    repo, package, name = _split_canonical(label)
    configured["declared"] = {}

    def _sibling_dir(sibling):
        sdata = _file_data(sibling)
        if sdata["is_source"]:
            r = _repo_root(sdata["repo"])
            sp = sdata["path"]
            if r and sp.startswith(r + "/"):
                sp = sp[len(r) + 1:]
            return _dirname(sp)
        prefix = _join(sdata["root"], _repo_root(sdata["repo"]))
        sp = sdata["path"]
        if prefix and sp.startswith(prefix + "/"):
            sp = sp[len(prefix) + 1:]
        return _dirname(sp)

    def declare_file(filename, sibling = None):
        relative = _join(package, filename) if sibling == None else _join(_sibling_dir(sibling), filename)
        path = _join(config["bin"], _repo_root(repo), relative)
        predeclared = configured.get("predeclared_executable")
        if predeclared != None and _file_data(predeclared)["path"] == path:
            if path in state["declared"]:
                _fail(label + ": output '" + path + "' is already declared")
            state["declared"][path] = label
            configured["declared"][path] = label
            return predeclared
        file = _declare(state, path, _short_path(repo, relative), config["bin"], label, repo)
        configured["declared"][path] = label
        return file

    def declare_directory(filename, sibling = None):
        relative = _join(package, filename) if sibling == None else _join(_sibling_dir(sibling), filename)
        path = _join(config["bin"], _repo_root(repo), relative)
        file = _declare(state, path, _short_path(repo, relative), config["bin"], label, repo, is_directory = True)
        configured["declared"][path] = label
        return file

    def declare_symlink(filename, sibling = None):
        relative = _join(package, filename) if sibling == None else _join(_sibling_dir(sibling), filename)
        path = _join(config["bin"], _repo_root(repo), relative)
        file = _declare(state, path, _short_path(repo, relative), config["bin"], label, repo, is_symlink = True)
        configured["declared"][path] = label
        return file

    def _spawn(outputs, inputs, executable_argv, tools, arguments, mnemonic, env, use_default_shell_env, execution_requirements, extra_direct):
        if not outputs:
            _fail(label + ": actions must declare at least one output")
        direct, transitive = _split_inputs(_as_files(inputs, "inputs"), "inputs")
        tool_direct, tool_transitive = _tool_inputs(state, _as_files(tools, "tools"))
        argv = executable_argv + _command_line(state, configured, config, arguments, outputs)
        param_files = configured.pop("param_files", [])
        environment = {}
        if use_default_shell_env:
            environment["PATH"] = _DEFAULT_PATH
        environment.update(env or {})
        _record_action(state, configured, config, {
            "mnemonic": mnemonic,
            "kind": "spawn",
            "arguments": argv,
            "inputs": depset(direct + tool_direct + extra_direct + param_files, transitive = transitive + tool_transitive),
            "outputs": list(outputs),
            "env": environment,
            "execution_info": dict(execution_requirements or {}),
        })

    def run(outputs, inputs = [], unused_inputs_list = None, executable = None, tools = None, arguments = [], mnemonic = None, progress_message = None, use_default_shell_env = False, env = None, execution_requirements = None, input_manifests = None, exec_group = None, shadowed_action = None, resource_set = None, toolchain = None):
        extra = []
        if type(executable) == "string":
            program = executable
        elif _file_data(executable) != None:
            program = _file_data(executable)["path"]
            extra.append(executable)
            runner = state["executables"].get(program)
            if runner != None:
                extra.append(runner._runfiles_tree)
        elif getattr(executable, "executable", None) != None:
            program = _file_data(executable.executable)["path"]
            extra.append(executable.executable)
            if getattr(executable, "_runfiles_tree", None) != None:
                extra.append(executable._runfiles_tree)
        else:
            _fail(label + ": run() requires an executable")
        _spawn(outputs, inputs, [program], tools, arguments, mnemonic or "Action", env, use_default_shell_env, execution_requirements, extra)

    def run_shell(outputs, inputs = [], tools = None, arguments = [], mnemonic = None, command = None, progress_message = None, use_default_shell_env = False, env = None, execution_requirements = None, input_manifests = None, exec_group = None, shadowed_action = None, resource_set = None, toolchain = None):
        if type(command) in ["list", "tuple"]:
            prefix = [_arg_string(item) for item in command]
        else:
            prefix = ["/bin/bash", "-c", command]
            if arguments:
                prefix.append("")
        _spawn(outputs, inputs, prefix, tools, arguments, mnemonic or "Action", env, use_default_shell_env, execution_requirements, [])

    def write(output, content, is_executable = False, mnemonic = None):
        data = api_data(content)
        if type(data) == "dict" and data.get("kind") == "Args":
            content = _param_file_content(_args_values(data), data["settings"]["format"])
        elif type(content) != "string":
            _fail(label + ": write() content must be a string or Args")
        _record_action(state, configured, config, {"mnemonic": mnemonic or "FileWrite", "kind": "write", "inputs": [], "outputs": [output], "file_contents": content, "is_executable": is_executable})

    def expand_template(template, output, substitutions = {}, is_executable = False, computed_substitutions = None):
        merged = dict(substitutions)
        if computed_substitutions != None:
            cdata = api_data(computed_substitutions)
            if type(cdata) == "dict" and cdata.get("kind") == "TemplateDict":
                for entry in cdata["entries"]:
                    if entry["kind"] == "single":
                        merged[entry["key"]] = _arg_string(entry["value"])
                    else:
                        vals = _mapped(_to_list(entry["values"]), entry["map_each"])
                        if entry["uniquify"]:
                            seen = {}
                            uniq = []
                            for v in vals:
                                if v not in seen:
                                    seen[v] = True
                                    uniq.append(v)
                            vals = uniq
                        vals = [_format(entry["format_each"], v) for v in vals]
                        joined = _format(entry["format_joined"], entry["join_with"].join(vals))
                        merged[entry["key"]] = joined
        _record_action(state, configured, config, {"mnemonic": "TemplateExpand", "kind": "template", "inputs": [template], "outputs": [output], "template": _file_data(template)["path"], "substitutions": merged, "is_executable": is_executable})

    def symlink(output, target_file = None, target_path = None, is_executable = False, progress_message = None, use_exec_root_for_source = None):
        if target_path != None:
            _record_action(state, configured, config, {"mnemonic": "UnresolvedSymlink", "kind": "symlink", "inputs": [], "outputs": [output], "target_path": str(target_path), "is_executable": is_executable})
            return
        if target_file == None:
            _fail(label + ": symlink() requires target_file or target_path")
        _record_action(state, configured, config, {"mnemonic": "ExecutableSymlink" if is_executable else "Symlink", "kind": "symlink", "inputs": [target_file], "outputs": [output], "is_executable": is_executable})

    def do_nothing(mnemonic, inputs = []):
        pass

    def args():
        return _make_args()

    def template_dict():
        entries = []
        td_holder = []

        def add(key, value, format = "%s"):
            entries.append({"kind": "single", "key": key, "value": _format(format, _arg_string(value))})
            return td_holder[0]

        def add_joined(key, values, join_with, map_each = None, format_each = None, format_joined = None, uniquify = False, allow_closure = False):
            entries.append({"kind": "joined", "key": key, "values": values, "join_with": join_with, "map_each": map_each, "format_each": format_each, "format_joined": format_joined, "uniquify": uniquify})
            return td_holder[0]

        td_holder.append(api_record(fields = {"add": add, "add_joined": add_joined}, data = {"kind": "TemplateDict", "entries": entries}, text = "<TemplateDict>"))
        return td_holder[0]

    return struct(
        declare_file = declare_file,
        declare_directory = declare_directory,
        declare_symlink = declare_symlink,
        run = run,
        run_shell = run_shell,
        write = write,
        expand_template = expand_template,
        symlink = symlink,
        do_nothing = do_nothing,
        args = args,
        template_dict = template_dict,
    )

# --- Args -------------------------------------------------------------------

def _make_args():
    items = []
    settings = {"param_file": None, "use_always": False, "format": "shell"}
    holder = []

    def add(name_or_value, value = _UNBOUND, format = None):
        if value == _UNBOUND:
            items.append({"kind": "single", "value": name_or_value, "format": format})
        else:
            items.append({"kind": "single", "name": name_or_value, "value": value, "format": format})
        return holder[0]

    def add_all(name_or_values, values = _UNBOUND, map_each = None, format_each = None, before_each = None, omit_if_empty = True, uniquify = False, expand_directories = True, terminate_with = None, allow_closure = False):
        if values == _UNBOUND:
            name = None
            values = name_or_values
        else:
            name = name_or_values
        items.append({"kind": "all", "name": name, "values": values, "map_each": map_each, "format_each": format_each, "before_each": before_each, "omit_if_empty": omit_if_empty, "uniquify": uniquify, "terminate_with": terminate_with})
        return holder[0]

    def add_joined(name_or_values, values = _UNBOUND, join_with = None, map_each = None, format_each = None, format_joined = None, omit_if_empty = True, uniquify = False, expand_directories = True, allow_closure = False):
        if values == _UNBOUND:
            name = None
            values = name_or_values
        else:
            name = name_or_values
        if join_with == None:
            _fail("add_joined requires join_with")
        items.append({"kind": "joined", "name": name, "values": values, "map_each": map_each, "format_each": format_each, "format_joined": format_joined, "join_with": join_with, "omit_if_empty": omit_if_empty, "uniquify": uniquify})
        return holder[0]

    def use_param_file(param_file_arg, use_always = False):
        if "%s" not in param_file_arg:
            _fail("use_param_file: param_file_arg must contain '%s'")
        settings["param_file"] = param_file_arg
        settings["use_always"] = use_always
        return holder[0]

    def set_param_file_format(format):
        if format not in ["shell", "multiline", "flag_per_line"]:
            _fail("invalid param file format: " + format)
        settings["format"] = format
        return holder[0]

    holder.append(api_record(fields = {"add": add, "add_all": add_all, "add_joined": add_joined, "use_param_file": use_param_file, "set_param_file_format": set_param_file_format}, data = {"kind": "Args", "items": items, "settings": settings}, text = "<Args>"))
    return holder[0]

def _format(template, value):
    if template == None:
        return value
    if template.count("%s") != 1:
        _fail("format string must contain exactly one '%s': " + template)
    return template.replace("%s", value)

def _mapped(values, map_each):
    result = []
    for value in values:
        if map_each == None:
            result.append(_arg_string(value))
            continue
        mapped = map_each(value)
        if mapped == None:
            continue
        if type(mapped) in ["list", "tuple"]:
            result.extend([_arg_string(item) for item in mapped])
        else:
            result.append(_arg_string(mapped))
    return result

def _args_values(data):
    argv = []
    for item in data["items"]:
        if item["kind"] == "single":
            value = _arg_string(item["value"])
            if item.get("name") != None:
                argv.append(item["name"])
            argv.append(_format(item["format"], value))
            continue
        values = _to_list(item["values"])
        values = _mapped(values, item["map_each"])
        if item["uniquify"]:
            seen = {}
            unique = []
            for value in values:
                if value not in seen:
                    seen[value] = True
                    unique.append(value)
            values = unique
        values = [_format(item["format_each"], value) for value in values]
        if not values and item["omit_if_empty"]:
            continue
        if item["kind"] == "all":
            if item["name"] != None:
                argv.append(item["name"])
            for value in values:
                if item["before_each"] != None:
                    argv.append(item["before_each"])
                argv.append(value)
            if item["terminate_with"] != None:
                argv.append(item["terminate_with"])
        else:
            if item["name"] != None:
                argv.append(item["name"])
            argv.append(_format(item["format_joined"], item["join_with"].join(values)))
    return argv
'''

_BAZEL_ENGINE_API_CONTEXT = r'''
# --- rule context -----------------------------------------------------------

_RUNFILES_ATTRS = ["srcs", "deps", "data"]

def _make_fragments(config):
    return struct(
        cpp = struct(
            copts = list(config["copts"]),
            cxxopts = list(config["cxxopts"]),
            conlyopts = list(config["conlyopts"]),
            linkopts = list(config["linkopts"]),
            custom_malloc = None,
            apple_bitcode_mode = "none",
            minimum_os_version = lambda: None,
        ),
        py = struct(
            default_python_version = "PY3",
            has_py2_only_sources = False,
            disable_py2 = True,
        ),
        java = struct(
            default_javac_flags = [],
            default_jvm_opts = [],
        ),
        platform = struct(
            host_platform = _make_label("@@platforms//host:host"),
            platforms = [_make_label(p) for p in config.get("platforms", [])] if config.get("platforms") else [_make_label("@@platforms//host:host")],
        ),
        apple = struct(
            single_arch_cpu = config["cpu"],
            single_arch_platform = struct(name_in_plist = "MacOSX"),
        ),
    )

def _coerce_build_setting(bs_spec, raw):
    if raw == None:
        return None
    kind = bs_spec["type"]
    if kind == "bool":
        if type(raw) == "bool":
            return raw
        return str(raw).lower() in ["true", "1", "yes"]
    if kind == "int":
        return int(raw)
    if kind == "string_list":
        if type(raw) == "list":
            return list(raw)
        return [s for s in str(raw).split(",") if s]
    return str(raw)

def _filter_allowed_files(files, allow_files):
    if type(allow_files) == "list" and allow_files:
        return [f for f in files if any([_file_data(f)["path"].endswith(ext) for ext in allow_files])]
    return files

def _tokenize_shell(text):
    tokens = []
    cur = []
    quote = ""
    esc = False
    for ch in text.elems():
        if esc:
            cur.append(ch)
            esc = False
        elif ch == "\\" and quote != "'":
            esc = True
        elif quote:
            if ch == quote:
                quote = ""
            else:
                cur.append(ch)
        elif ch in ["'", '"']:
            quote = ch
        elif ch in " \t\n\r":
            if cur:
                tokens.append("".join(cur))
                cur = []
        else:
            cur.append(ch)
    if cur:
        tokens.append("".join(cur))
    return tokens

def _make_ctx(state, record, data, schema, attrs, config, configured, dep_plans = {}):
    label = record["label"]
    repo, package, name = _split_canonical(label)
    configured["attrs"] = attrs
    attr_values = {}
    split_attr_values = {}
    file_values = {}
    files_values = {}
    executable_values = {}
    output_values = {}
    targets_by_label = {}
    for key, spec in schema.items():
        kind = spec["type"]
        value = attrs.get(key)
        if kind in ["output", "output_list"]:
            if value == None:
                output_values[key] = None if kind == "output" else []
                attr_values[key] = output_values[key]
                continue
            items = [value] if kind == "output" else value
            files = [configured["outputs"][item] for item in items]
            output_values[key] = files[0] if kind == "output" else files
            attr_values[key] = output_values[key]
            continue
        if kind not in _LABEL_TYPES or key in _NON_DEPENDENCY_ATTRS:
            attr_values[key] = _make_label(value) if kind == "label" and value != None else ([_make_label(item) for item in value] if kind == "label_list" and key in _NON_DEPENDENCY_ATTRS else value)
            continue
        plan = dep_plans.get(key, ("single", _dep_config(spec, config)))
        attr_aspects = spec.get("aspects", [])
        if plan[0] == "split":
            split_map = plan[1]
            targets = []
            if kind == "label":
                split_dict = {}
                for sk, scfg in split_map.items():
                    t = _dep_target(state, value, scfg, attr_aspects) if value != None else None
                    split_dict[sk] = t
                    if t != None:
                        targets.append(t)
                split_attr_values[key] = split_dict
                attr_values[key] = targets
            elif kind == "label_list":
                split_dict = {}
                for sk, scfg in split_map.items():
                    ts = [_dep_target(state, item, scfg, attr_aspects) for item in value]
                    split_dict[sk] = ts
                    targets.extend(ts)
                split_attr_values[key] = split_dict
                attr_values[key] = targets
            else:
                first_cfg = list(split_map.values())[0]
                attr_values[key] = {_dep_target(state, item, first_cfg, attr_aspects): text for item, text in value.items()} if kind == "label_keyed_string_dict" else {text: _dep_target(state, item, first_cfg, attr_aspects) for text, item in value.items()}
                targets = list(attr_values[key].keys()) if kind == "label_keyed_string_dict" else list(attr_values[key].values())
        else:
            dep_config = plan[1]
            if kind == "label":
                target = _dep_target(state, value, dep_config, attr_aspects) if value != None else None
                attr_values[key] = target
                targets = [target] if target != None else []
            elif kind == "label_list":
                targets = [_dep_target(state, item, dep_config, attr_aspects) for item in value]
                attr_values[key] = targets
            elif kind == "label_keyed_string_dict":
                attr_values[key] = {_dep_target(state, item, dep_config, attr_aspects): text for item, text in value.items()}
                targets = list(attr_values[key].keys())
            else:
                attr_values[key] = {text: _dep_target(state, item, dep_config, attr_aspects) for text, item in value.items()}
                targets = list(attr_values[key].values())
        # Validate required providers on dependency attributes
        req_provs = spec.get("providers", [])
        if req_provs:
            for target in targets:
                if not _target_has_required_providers(api_data(target)["configured"]["providers"], req_provs):
                    _fail(label + ": dependency '" + api_data(target)["label"] + "' on attribute '" + key + "' does not provide required provider")
        for target in targets:
            targets_by_label[api_data(target)["label"]] = target
        files = []
        for target in targets:
            files.extend(_files_of(target))
        allow_files = spec.get("allow_files")
        if allow_files != None or spec.get("single_file"):
            filtered = _filter_allowed_files(files, allow_files)
            files_values[key] = filtered
            if spec.get("single_file") or kind == "label":
                if len(filtered) > 1 and spec.get("single_file"):
                    _fail(label + ": attribute '" + key + "' must produce a single file")
                file_values[key] = filtered[0] if filtered else None
        else:
            files_values[key] = files
        if spec.get("executable") and kind == "label":
            if targets:
                runner = targets[0].files_to_run
                executable = runner.executable if runner != None else None
                if executable == None:
                    _fail(label + ": '" + api_data(targets[0])["label"] + "' given for attribute '" + key + "' is not executable")
                executable_values[key] = executable
            else:
                executable_values[key] = None
    attr_values["name"] = name
    configured["targets_by_label"] = targets_by_label
    configured["toolchain_targets"] = list(attr_values.get("toolchains") or [])
    if data.get("executable"):
        relative = _join(package, name)
        executable = _make_file(_join(config["bin"], _repo_root(repo), relative), _short_path(repo, relative), config["bin"], False, label, repo = repo)
        configured["predeclared_executable"] = executable
        output_values["executable"] = executable
    for key, out_lbl in record.get("computed_outputs", {}).items():
        output_values[key] = configured["outputs"][out_lbl]
    holder = []

    def runfiles(files = [], transitive_files = None, collect_data = False, collect_default = False, symlinks = {}, root_symlinks = {}, skip_conflict_checking = False):
        result = _runfiles(state, files, transitive_files, symlinks, root_symlinks)
        if collect_data or collect_default:
            merged = [result]
            for key in _RUNFILES_ATTRS:
                value = attr_values.get(key)
                for target in ([value] if type(value) != "list" else value) if value != None else []:
                    if api_data(target) == None or api_data(target).get("kind") != "Target":
                        continue
                    default = target[DefaultInfo] if DefaultInfo in target else None
                    if default == None:
                        continue
                    if collect_data and key == "data" and default.files != None:
                        merged.append(_runfiles(state, [], default.files, {}, {}))
                    if collect_data:
                        merged.append(default.data_runfiles)
                    if collect_default:
                        merged.append(default.default_runfiles)
            result = _merge_runfiles(state, merged)
        return result

    def expand_location(input, targets = [], short_paths = False):
        return _expand_locations(state, configured, input, {api_data(target)["label"]: target for target in targets}, "rootpath" if short_paths else "execpath")

    def expand_make_variables(attribute_name, command, additional_substitutions):
        return _expand_make(state, configured, config, command, additional_substitutions, label + " attribute " + attribute_name)

    def target_platform_has_constraint(constraint_value):
        return constraint_value.label in _platform_constraints(state, config)

    def resolve_tools(tools = []):
        direct, trans = _tool_inputs(state, _as_files(tools, "tools"))
        return (depset(direct, transitive = trans), [])

    def resolve_command(command = "", attribute = None, expand_locations = False, make_variables = None, tools = [], label_dict = {}, execution_requirements = {}):
        cmd = command
        if expand_locations:
            cmd = _expand_locations(state, configured, cmd, {api_data(t)["label"]: t for t in targets_by_label.values()}, "execpath")
        if make_variables != None:
            cmd = _expand_make(state, configured, config, cmd, make_variables, label)
        direct, trans = _tool_inputs(state, _as_files(tools, "tools"))
        return (depset(direct, transitive = trans).to_list(), ["/bin/bash", "-c", cmd], [])

    def check_placeholders(template, allowed_placeholders):
        idx = 0
        n = len(template)
        for _ in range(n + 1):
            pos = template.find("%{", idx)
            if pos < 0:
                return True
            end = template.find("}", pos + 2)
            if end < 0:
                return False
            ph = template[pos + 2:end]
            if ph not in allowed_placeholders:
                return False
            idx = end + 1
        return True

    actions = _make_actions(state, configured, config, holder)
    tc_record = _resolve_toolchains_for_rule(state, data, config, label)
    ctx_var = _make_variables(state, config)
    for tc_t in configured["toolchain_targets"]:
        tv = tc_t[TemplateVariableInfo] if TemplateVariableInfo in tc_t else None
        if tv != None:
            ctx_var.update(tv.variables)

    # Combine config features + target features (excluding disabled ones)
    eff_features = list(config["features"])
    eff_disabled = list(config["disabled_features"])
    for f in (attrs.get("features") or []):
        if f.startswith("-"):
            eff_disabled.append(f[1:])
        else:
            eff_features.append(f)

    # Resolve Starlark build_setting_value from config["settings"] or default
    bs_spec = data.get("build_setting")
    bs_val = attrs.get("build_setting_default")
    if bs_spec != None:
        if label in config["settings"]:
            bs_val = _coerce_build_setting(bs_spec, config["settings"][label])
        elif label.startswith("@@//") and label[2:] in config["settings"]:
            bs_val = _coerce_build_setting(bs_spec, config["settings"][label[2:]])

    fields = {
        "label": _make_label(label),
        "attr": struct(**attr_values),
        "split_attr": struct(**split_attr_values),
        "file": struct(**file_values),
        "files": struct(**files_values),
        "executable": struct(**executable_values),
        "outputs": struct(**output_values),
        "actions": actions,
        "runfiles": runfiles,
        "expand_location": expand_location,
        "expand_make_variables": expand_make_variables,
        "resolve_tools": resolve_tools,
        "resolve_command": resolve_command,
        "tokenize": _tokenize_shell,
        "check_placeholders": check_placeholders,
        "var": ctx_var,
        "bin_dir": struct(path = config["bin"]),
        "genfiles_dir": struct(path = config["bin"]),
        "workspace_name": _ENGINE.get("workspace_name", "_main"),
        "configuration": struct(coverage_enabled = False, default_shell_env = {"PATH": _DEFAULT_PATH}, host_path_separator = ":", is_tool_configuration = lambda: config["is_tool"], short_id = config["mnemonic"]),
        "toolchains": tc_record,
        "target_platform_has_constraint": target_platform_has_constraint,
        "build_setting_value": bs_val,
        "features": eff_features,
        "disabled_features": eff_disabled,
        "coverage_instrumented": lambda target = None: False,
        "fragments": _make_fragments(config),
        "aspect_ids": [],
        "info_file": None,
        "version_file": None,
        "exec_groups": dict(data.get("exec_groups", {})),
    }
    ctx = api_record(fields = fields, text = "<rule context for " + label + ">")
    holder.append(ctx)
    return ctx

def _toolchain_key(value):
    if type(value) == "string":
        return value
    data = api_data(value)
    if type(data) == "dict" and data.get("kind") == "Label":
        return data["canonical"]
    return str(value)

# --- make variables and location expansion ----------------------------------

def _make_variables(state, config):
    return {
        "COMPILATION_MODE": config["compilation_mode"],
        "BINDIR": config["bin"],
        "GENDIR": config["bin"],
        "TARGET_CPU": _CONFIG["target_cpu"],
    }

def _location_files(target, function, label):
    if function in ["location", "execpath", "rootpath", "rlocationpath"]:
        runner = target.files_to_run
        if runner != None and runner.executable != None:
            return [runner.executable]
        files = _files_of(target)
        if len(files) != 1:
            _fail(label + ": label '" + api_data(target)["label"] + "' in $(" + function + ") expression expands to " + str(len(files)) + " files, please use $(" + function + "s) instead")
        return files
    return _files_of(target)

def _location_path(file, function):
    data = _file_data(file)
    if function.startswith("rootpath"):
        return data["short_path"]
    if function.startswith("rlocationpath"):
        return _runfiles_path(file)
    return data["path"]

def _expand_locations(state, configured, text, targets, location_style):
    repo, package, name = _split_canonical(configured["label"])
    result = []
    index = 0
    for _ in range(len(text) + 1):
        start = text.find("$(", index)
        if start < 0:
            break
        end = text.find(")", start)
        if end < 0:
            break
        body = text[start + 2:end]
        parts = body.split(" ", 1)
        function = parts[0]
        if function not in ["location", "locations", "execpath", "execpaths", "rootpath", "rootpaths", "rlocationpath", "rlocationpaths"] or len(parts) != 2:
            result.append(text[index:end + 1])
            index = end + 1
            continue
        canonical = _resolve_label(parts[1].strip(), repo, package)
        target = targets.get(canonical)
        if target == None:
            target = configured["targets_by_label"].get(canonical)
        files = None
        if target == None:
            output = configured["outputs"].get(canonical)
            if output != None:
                files = [output]
            else:
                _fail(configured["label"] + ": label '" + canonical + "' in $(" + function + ") expression is not a declared prerequisite of this rule")
        else:
            files = _location_files(target, function, configured["label"])
        style = function
        if function in ["location", "locations"]:
            style = location_style
        result.append(text[index:start])
        result.append(" ".join([_location_path(file, style) for file in files]))
        index = end + 1
    result.append(text[index:])
    return "".join(result)

def _expand_location_text(state, configured, text):
    return _expand_locations(state, configured, text, {}, "rootpath")

def _expand_make(state, configured, config, text, extra, where):
    variables = _make_variables(state, config)
    for target in configured.get("toolchain_targets", []):
        info = target[TemplateVariableInfo] if TemplateVariableInfo in target else None
        if info != None:
            variables.update(info.variables)
    variables.update(extra)
    result = []
    index = 0
    for _ in range(len(text) + 1):
        start = text.find("$", index)
        if start < 0:
            break
        result.append(text[index:start])
        if start + 1 >= len(text):
            _fail(where + ": '$' at end of string")
        following = text[start + 1]
        if following == "$":
            result.append("$")
            index = start + 2
        elif following == "(":
            end = text.find(")", start)
            if end < 0:
                _fail(where + ": unterminated $( in '" + text + "'")
            name = text[start + 2:end]
            if name not in variables:
                _fail(where + ": $(" + name + ") not defined")
            result.append(variables[name])
            index = end + 1
        else:
            if following not in variables:
                _fail(where + ": $" + following + " not defined")
            result.append(variables[following])
            index = start + 2
    result.append(text[index:])
    return "".join(result)
'''

_BAZEL_ENGINE_API_NATIVE = r'''
# --- native rules -----------------------------------------------------------

_GENRULE_SETUP = "external/bazel_tools/tools/genrule/genrule-setup.sh"

def _native(name, implementation, attrs, **kwargs):
    value = rule(implementation = implementation, attrs = attrs, **kwargs)
    data = _rule_data(value)
    data["name"] = name
    data["key"] = "native%" + name
    data["native"] = True
    data["runfiles_support"] = name != "genrule"
    return value

def _genrule_impl(ctx, configured, state):
    config = configured["config"]
    outs = ctx.outputs.outs
    srcs = ctx.files.srcs
    command = ctx.attr.cmd_bash or ctx.attr.cmd
    if not command:
        _fail(str(ctx.label) + ": missing value for mandatory attribute 'cmd' in 'genrule' rule")
    if not outs:
        _fail(str(ctx.label) + ": Genrules without outputs don't make sense")
    repo, package, name = _split_canonical(configured["label"])
    ruledir = _join(config["bin"], _repo_root(repo), package)
    locations = configured
    if ctx.attr.executable:
        if len(outs) != 1:
            _fail(str(ctx.label) + ": an executable genrule needs exactly one output")
        executable = outs[0]
        outs = [ctx.actions.declare_file(".generated/" + executable.path[len(ruledir) + 1:])]
        locations = dict(configured, outputs = {key: outs[0] for key in configured["outputs"]})
        ruledir = _join(ruledir, ".generated")
    targets = {}
    for target in ctx.attr.srcs + ctx.attr.tools + ctx.attr.toolchains:
        targets[api_data(target)["label"]] = target
    command = _expand_locations(state, locations, command, targets, "execpath")
    extra = {
        "SRCS": " ".join([_file_data(file)["path"] for file in srcs]),
        "OUTS": " ".join([_file_data(file)["path"] for file in outs]),
        "RULEDIR": ruledir,
        "@D": outs[0].dirname if len(outs) == 1 else ruledir,
    }
    if len(srcs) == 1:
        extra["<"] = _file_data(srcs[0])["path"]
    if len(outs) == 1:
        extra["@"] = _file_data(outs[0])["path"]
    configured["toolchain_targets"] = ctx.attr.toolchains
    command = _expand_make(state, configured, config, command, extra, str(ctx.label) + " attribute cmd")
    tool_direct, tool_transitive = _tool_inputs(state, [target.files for target in ctx.attr.tools] + [target.files_to_run for target in ctx.attr.tools if target.files_to_run != None and target.files_to_run.executable != None])
    requirements = {tag: "" for tag in ctx.attr.tags if tag in ["no-sandbox", "no-cache", "no-remote", "local", "requires-network", "no-remote-exec", "no-remote-cache"]}
    if ctx.attr.local:
        requirements["local"] = ""
    _record_action(state, configured, config, {
        "mnemonic": "Genrule",
        "kind": "spawn",
        "arguments": ["/bin/bash", "-c", "source " + _GENRULE_SETUP + "; " + command],
        "inputs": depset(srcs + tool_direct + [_source_file("@@bazel_tools//tools/genrule:genrule-setup.sh")], transitive = tool_transitive),
        "outputs": list(outs),
        "env": {"PATH": _DEFAULT_PATH},
        "execution_info": requirements,
    })
    if ctx.attr.executable:
        ctx.actions.symlink(output = executable, target_file = outs[0], is_executable = True)
        return [DefaultInfo(files = depset([executable]), executable = executable)]
    return [DefaultInfo(files = depset(outs))]

def _filegroup_impl(ctx, configured, state):
    files = depset(transitive = [target.files for target in ctx.attr.srcs])
    if ctx.attr.output_group:
        groups = []
        for target in ctx.attr.srcs:
            info = target[OutputGroupInfo] if OutputGroupInfo in target else None
            group = getattr(info, ctx.attr.output_group, None) if info != None else None
            if group == None:
                _fail(str(ctx.label) + ": output group '" + ctx.attr.output_group + "' not found")
            groups.append(group)
        files = depset(transitive = groups)
    runfiles = ctx.runfiles(collect_data = True, collect_default = True)
    return [DefaultInfo(files = files, runfiles = runfiles)]

# Bazel reads a flag's value from the configuration, so a flag whose rule
# returns its own BuildSettingInfo, as Skylib's flags do, still matches.
def _flag_setting_value(state, cfg, label, target):
    for key in [label, label[2:] if label.startswith("@@//") else label]:
        if key in cfg["settings"]:
            return cfg["settings"][key]
    if BuildSettingInfo in target:
        return target[BuildSettingInfo].value
    record = state["records"].get(label)
    return record["attrs"].get("build_setting_default") if record != None else None

def _config_setting_impl(ctx, configured, state):
    settings = {}
    matches = True
    cfg = configured["config"]
    values = dict(ctx.attr.values)
    for key, value in values.items():
        settings["values:" + key] = True
        if key == "compilation_mode":
            current = cfg["compilation_mode"]
        elif key == "cpu":
            current = cfg["cpu"]
        elif key == "define":
            dk, _, dv = value.partition("=")
            current = value if cfg["defines"].get(dk) == dv else None
        else:
            current = _CONFIG.get("values", {}).get(key)
        if current != value:
            matches = False
    for key, value in ctx.attr.define_values.items():
        settings["define:" + key] = True
        if cfg["defines"].get(key) != value:
            matches = False
    for target, value in ctx.attr.flag_values.items():
        label = api_data(target)["label"]
        settings["flag:" + label] = True
        current = _flag_setting_value(state, cfg, label, target)
        if current == None or str(current).lower() != str(value).lower():
            matches = False
    constraints = _platform_constraints(state, cfg)
    for target in ctx.attr.constraint_values:
        value = target[ConstraintValueInfo]
        settings[value.label] = True
        if value.label not in constraints:
            matches = False
    return [_ConfigMatchInfo(matches = matches, settings = settings)]

def _constraint_setting_impl(ctx, configured, state):
    default = ctx.attr.default_constraint_value
    return [ConstraintSettingInfo(label = configured["label"], default_constraint_value = default)]

def _constraint_value_impl(ctx, configured, state):
    return [ConstraintValueInfo(label = configured["label"], constraint = ctx.attr.constraint_setting)]

def _platform_impl(ctx, configured, state):
    values = [target[ConstraintValueInfo].label for target in ctx.attr.constraint_values]
    for parent in ctx.attr.parents:
        values.extend(parent[PlatformInfo].constraints)
    return [PlatformInfo(label = configured["label"], constraints = values)]

def _test_suite_impl(ctx, configured, state):
    return [DefaultInfo(files = depset(transitive = [target.files for target in ctx.attr.tests]))]

def _toolchain_type_impl(ctx, configured, state):
    return []

def _toolchain_impl(ctx, configured, state):
    return []

def _alias_impl(ctx, configured, state):
    _fail("alias is handled by the analysis engine")

def _build_setting_impl(ctx, configured, state):
    return [BuildSettingInfo(value = ctx.build_setting_value)]


_NATIVE_RULES = {
    "genrule": _native("genrule", _genrule_impl, {
        "srcs": attr.label_list(allow_files = True),
        "outs": attr.output_list(mandatory = True),
        "cmd": attr.string(),
        "cmd_bash": attr.string(),
        "cmd_bat": attr.string(),
        "cmd_ps": attr.string(),
        "tools": attr.label_list(allow_files = True, cfg = "exec"),
        "executable": attr.bool(),
        "local": attr.bool(),
        "message": attr.string(),
        "output_to_bindir": attr.bool(),
        "output_licenses": attr.string_list(),
        "stamp": attr.int(),
        "heuristic_label_expansion": attr.bool(),
    }),
    "filegroup": _native("filegroup", _filegroup_impl, {
        "srcs": attr.label_list(allow_files = True),
        "data": attr.label_list(allow_files = True),
        "output_group": attr.string(),
    }),
    "alias": _native("alias", _alias_impl, {"actual": attr.label(mandatory = True)}),
    "config_setting": _native("config_setting", _config_setting_impl, {
        "values": attr.string_dict(),
        "define_values": attr.string_dict(),
        "flag_values": attr.label_keyed_string_dict(),
        "constraint_values": attr.label_list(),
    }),
    "constraint_setting": _native("constraint_setting", _constraint_setting_impl, {"default_constraint_value": attr.string()}),
    "constraint_value": _native("constraint_value", _constraint_value_impl, {"constraint_setting": attr.label(mandatory = True)}),
    "platform": _native("platform", _platform_impl, {
        "constraint_values": attr.label_list(),
        "parents": attr.label_list(),
        "exec_properties": attr.string_dict(),
        "flags": attr.string_list(),
        "remote_execution_properties": attr.string(),
        "missing_toolchain_error": attr.string(),
        "required_settings": attr.label_list(),
        "check_toolchain_types": attr.bool(),
        "allowed_toolchain_types": attr.label_list(),
    }),
    "test_suite": _native("test_suite", _test_suite_impl, {"tests": attr.label_list()}),
    "toolchain_type": _native("toolchain_type", _toolchain_type_impl, {"no_match_error": attr.string()}),
    "toolchain": _native("toolchain", _toolchain_impl, {
        "toolchain": attr.label(mandatory = True),
        "toolchain_type": attr.label(mandatory = True),
        "exec_compatible_with": attr.label_list(),
        "target_compatible_with": attr.label_list(),
        "target_settings": attr.label_list(),
        "use_target_platform_constraints": attr.bool(),
    }),
    "package_group": _native("package_group", _toolchain_impl, {"packages": attr.string_list(), "includes": attr.label_list()}),
}
'''

_BAZEL_ENGINE_API_NATIVE_EXPORTS = r'''
_NATIVE_RULES.update(_LANG_NATIVE_RULES)

def _native_call(rule_name):
    rule_value = _NATIVE_RULES[rule_name]
    return lambda **kwargs: rule_value(**kwargs)

native = struct(
    genrule = _native_call("genrule"),
    filegroup = _native_call("filegroup"),
    alias = _native_call("alias"),
    config_setting = _native_call("config_setting"),
    constraint_setting = _native_call("constraint_setting"),
    constraint_value = _native_call("constraint_value"),
    platform = _native_call("platform"),
    test_suite = _native_call("test_suite"),
    toolchain_type = _native_call("toolchain_type"),
    toolchain = _native_call("toolchain"),
    sh_library = _native_call("sh_library"),
    sh_binary = _native_call("sh_binary"),
    sh_test = _native_call("sh_test"),
    cc_library = _native_call("cc_library"),
    cc_binary = _native_call("cc_binary"),
    cc_test = _native_call("cc_test"),
    cc_import = _native_call("cc_import"),
    cc_shared_library = _native_call("cc_shared_library"),
    cc_toolchain = _native_call("cc_toolchain"),
    cc_toolchain_alias = _native_call("cc_toolchain_alias"),
    py_library = _native_call("py_library"),
    py_binary = _native_call("py_binary"),
    py_test = _native_call("py_test"),
    py_runtime = _native_call("py_runtime"),
    go_library = _native_call("go_library"),
    go_source = _native_call("go_source"),
    go_embed_data = _native_call("go_embed_data"),
    go_binary = _native_call("go_binary"),
    go_test = _native_call("go_test"),
    rust_library = _native_call("rust_library"),
    rust_proc_macro = _native_call("rust_proc_macro"),
    rust_binary = _native_call("rust_binary"),
    rust_test = _native_call("rust_test"),
    cargo_build_script = _native_call("cargo_build_script"),
    proto_library = _native_call("proto_library"),
    cc_proto_library = _native_call("cc_proto_library"),
    py_proto_library = _native_call("py_proto_library"),
    java_proto_library = _native_call("java_proto_library"),
    rust_proto_library = _native_call("rust_proto_library"),
    java_library = _native_call("java_library"),
    java_binary = _native_call("java_binary"),
    java_test = _native_call("java_test"),
    java_import = _native_call("java_import"),
    java_plugin = _native_call("java_plugin"),
    swift_library = _native_call("swift_library"),
    swift_binary = _native_call("swift_binary"),
    swift_test = _native_call("swift_test"),
    android_library = _native_call("android_library"),
    android_binary = _native_call("android_binary"),
    android_local_test = _native_call("android_local_test"),
    aar_import = _native_call("aar_import"),
    package_group = package_group,
    exports_files = exports_files,
    glob = glob,
    subpackages = subpackages,
    package_name = package_name,
    package_default_visibility = package_default_visibility,
    repository_name = repository_name,
    repo_name = repo_name,
    module_name = module_name,
    module_version = module_version,
    package_relative_label = package_relative_label,
    existing_rule = existing_rule,
    existing_rules = existing_rules,
    environment_group = environment_group,
    licenses = licenses,
    bazel_version = "9.3.3",
)

genrule = native.genrule
filegroup = native.filegroup
alias = native.alias
config_setting = native.config_setting
constraint_setting = native.constraint_setting
constraint_value = native.constraint_value
platform = native.platform
test_suite = native.test_suite
toolchain_type = native.toolchain_type
toolchain = native.toolchain
sh_library = native.sh_library
sh_binary = native.sh_binary
sh_test = native.sh_test
cc_library = native.cc_library
cc_binary = native.cc_binary
cc_test = native.cc_test
cc_import = native.cc_import
cc_shared_library = native.cc_shared_library
cc_toolchain = native.cc_toolchain
cc_toolchain_alias = native.cc_toolchain_alias
py_library = native.py_library
py_binary = native.py_binary
py_test = native.py_test
py_runtime = native.py_runtime
go_library = native.go_library
go_source = native.go_source
go_embed_data = native.go_embed_data
go_binary = native.go_binary
go_test = native.go_test
rust_library = native.rust_library
rust_proc_macro = native.rust_proc_macro
rust_binary = native.rust_binary
rust_test = native.rust_test
cargo_build_script = native.cargo_build_script
proto_library = native.proto_library
cc_proto_library = native.cc_proto_library
py_proto_library = native.py_proto_library
java_proto_library = native.java_proto_library
rust_proto_library = native.rust_proto_library
java_library = native.java_library
java_binary = native.java_binary
java_test = native.java_test
java_import = native.java_import
java_plugin = native.java_plugin
swift_library = native.swift_library
swift_binary = native.swift_binary
swift_test = native.swift_test
android_library = native.android_library
android_binary = native.android_binary
android_local_test = native.android_local_test
aar_import = native.aar_import
'''

_BAZEL_ENGINE_API_DRIVER = r'''
# --- driver -----------------------------------------------------------------

def _serialize_file(value):
    return _file_data(value)["path"]

def _serialize_inputs(value):
    if _depset_data(value) != None:
        return [_serialize_file(file) for file in value.to_list()]
    return [_serialize_file(file) for file in value]

def _serialize_action(action):
    result = {
        "mnemonic": action["mnemonic"],
        "kind": action["kind"],
        "owner": action["owner"],
        "configuration": action["config"],
        "inputs": _serialize_inputs(action["inputs"]),
        "outputs": [_serialize_file(file) for file in action["outputs"]],
    }
    dir_outputs = [_serialize_file(file) for file in action["outputs"] if _file_data(file).get("is_directory")]
    if dir_outputs:
        result["dir_outputs"] = dir_outputs
    for key in ["arguments", "env", "file_contents", "is_executable", "template", "substitutions", "entries", "execution_info", "target_path"]:
        if key in action:
            result[key] = action[key]
    return result

def _analysis_state():
    state = {
        "records": {}, "outputs": {}, "rules": {}, "file_index": {}, "configured": {},
        "aspect_configured": {}, "toolchain_resolved": {},
        "pending": {}, "declared": {}, "generating": {}, "actions": [], "executables": {},
        "configs": {"target": _configuration("target"), "exec": _configuration("exec")},
        "constraints": {label: True for label in _CONFIG.get("constraints", [])},
        "toolchains": {}, "toolchain_items": {},
    }
    for key, record in _PACKAGES.items():
        state["file_index"][key] = {path: True for path in record["files"]}
    for record in recorded_intents():
        if record["kind"] != "rule":
            continue
        label = record["label"]
        if label in state["records"] or label in state["outputs"]:
            _fail("target '" + label + "' is declared more than once")
        state["records"][label] = record
        for output in record["outputs"]:
            if output in state["outputs"] or output in state["records"]:
                _fail("generated file '" + output + "' conflicts with an existing target")
            state["outputs"][output] = label
        key = record["rule_key"]
        if not key.startswith("native%") and key not in state["rules"]:
            module, _, name = key.rpartition("%")
            value = loaded_symbol(module, name)
            if _rule_data(value) == None:
                _fail("rule " + name + " used by " + label + " is not exported by " + module)
            state["rules"][key] = value
    return state

def _target_summary(state, key):
    configured = state["configured"][key]
    default = configured["providers"].get(DefaultInfo)
    outputs = []
    if default != None and getattr(default, "files", None) != None:
        outputs = [_serialize_file(file) for file in default.files.to_list()]
    groups = configured["providers"].get(OutputGroupInfo)
    hidden = []
    validation = []
    if groups != None:
        hidden = [_serialize_file(file) for file in (getattr(groups, "_hidden_top_level_INTERNAL_", None) or _empty_depset()).to_list()]
        validation = [_serialize_file(file) for file in (getattr(groups, "_validation", None) or _empty_depset()).to_list()]
    tree = configured.get("runfiles_tree")
    rec_attrs = configured.get("attrs", {})
    summary = {
        "label": configured["label"],
        "kind": configured.get("kind"),
        "configuration": configured["config"]["mnemonic"],
        "outputs": outputs + hidden + validation,
        "incompatible": configured.get("incompatible", False),
        "visibility_error": configured.get("visibility_error"),
        "tests": list(rec_attrs.get("tests") or []) if configured.get("kind") == "test_suite" else [],
        "unmet": list(configured.get("unmet") or []),
        "incompatible_through": configured.get("incompatible_through"),
        "executable": _serialize_file(configured["executable"]) if configured.get("executable") != None else None,
        "runfiles": _serialize_file(tree["tree"]) if tree != None else None,
        "tags": list(rec_attrs.get("tags") or []),
        "args": [_expand_location_text(state, configured, arg) for arg in (rec_attrs.get("args") or [])],
    }
    env_info = configured["providers"].get(RunEnvironmentInfo)
    if env_info != None:
        summary["run_env"] = dict(getattr(env_info, "environment", {}) or {})
        summary["run_env_inherit"] = list(getattr(env_info, "inherited_environment", []) or [])
    if configured.get("test") != None:
        summary["test"] = configured["test"]
    return summary

def _analyze_requests(requests):
    state = _analysis_state()
    roots = []
    for label in requests:
        if label not in state["records"]:
            _lookup(state, label)
        roots.append((label, "target"))
    _analyze(state, roots)
    return {
        "actions": [_serialize_action(action) for action in state["actions"]],
        "targets": [_target_summary(state, label + "|target") for label in requests],
        "rules": sorted(state["records"].keys()),
    }

def _requested_rules(scope_packages = None):
    records = recorded_intents(match_fields = {"kind": "rule"})
    if scope_packages == None:
        return sorted([record["label"] for record in records])
    scope_set = {pk: True for pk in scope_packages}
    out = []
    for record in records:
        repo, pkg, _ = _split_canonical(record["label"])
        if "@@" + repo + "//" + pkg in scope_set:
            out.append(record["label"])
    return sorted(out)

def _collect_labels(kind, value, out):
    if value == None:
        return
    if type(value) == "dict" and ("$select" in value or "$concat" in value or "$merge" in value):
        if "$select" in value:
            for condition, item in value["$select"]:
                if condition != "//conditions:default":
                    out[condition] = True
                _collect_labels(kind, item, out)
        else:
            for item in value.get("$concat") or value.get("$merge"):
                _collect_labels(kind, item, out)
        return
    if type(value) == "dict" and "$dict" in value:
        value = {key: item for key, item in value["$dict"]}
    for label in _dep_labels(kind, value):
        out[label] = True

def _query_graph():
    """Exports the loaded target graph for Bazel query evaluation."""
    targets = {}
    for pkg_key, pkg_rec in _PACKAGES.items():
        repo, pkg, _ = _split_canonical(pkg_key + ":_")
        for f in pkg_rec["files"]:
            lbl = _canonical(repo, pkg, f)
            targets[lbl] = {"kind": "source", "rule_kind": "", "attrs": {}, "deps": [], "manual": False, "package": pkg_key}
    rules_cache = {}
    for record in recorded_intents():
        if record["kind"] != "rule":
            continue
        lbl = record["label"]
        repo, pkg, _ = _split_canonical(lbl)
        pkg_key = "@@" + repo + "//" + pkg
        rk = record["rule_key"]
        if rk.startswith("native%"):
            rv = _NATIVE_RULES.get(rk[len("native%"):])
        else:
            if rk not in rules_cache:
                mod, _, nm = rk.rpartition("%")
                rules_cache[rk] = loaded_symbol(mod, nm)
            rv = rules_cache[rk]
        schema = _schema(_rule_data(rv)) if rv != None and _rule_data(rv) != None else {}
        deps = {}
        for aname, spec in schema.items():
            if spec["type"] not in _LABEL_TYPES or aname in _NON_DEPENDENCY_ATTRS:
                continue
            if aname in record["attrs"]:
                _collect_labels(spec["type"], record["attrs"][aname], deps)
            elif spec.get("default") != None:
                _collect_labels(spec["type"], spec["default"], deps)
        tags = record["attrs"].get("tags") or []
        manual = type(tags) == "list" and "manual" in tags
        targets[lbl] = {
            "kind": "rule",
            "rule_kind": record["rule_kind"],
            "attrs": record["attrs"],
            "deps": sorted(deps.keys()),
            "manual": manual,
            "package": pkg_key,
        }
        for out_lbl in record.get("outputs", []):
            targets[out_lbl] = {"kind": "output", "rule_kind": "", "attrs": {}, "deps": [lbl], "manual": False, "package": pkg_key}
    return {"targets": targets, "repos": dict(_REPOS.get("", {}))}

_CLOSURE_CONFIG_KINDS = {
    "config_setting": True,
    "alias": True,
    "constraint_setting": True,
    "constraint_value": True,
    "platform": True,
    "bool_flag": True,
    "bool_setting": True,
    "string_flag": True,
    "string_setting": True,
    "string_list_flag": True,
    "string_list_setting": True,
    "int_flag": True,
    "int_setting": True,
    "label_flag": True,
    "label_setting": True,
}

def _resolve_configurable_for_closure(state, value, config):
    if type(value) == "dict":
        if "$select" in value:
            matches = []
            default = _UNBOUND
            for condition, item in value["$select"]:
                if condition == "//conditions:default":
                    default = item
                    continue
                if condition + "|" + config["name"] not in state["configured"]:
                    continue
                matched = _condition_matches(state, condition, config)
                if matched != None:
                    matches.append((condition, item, matched))
            if not matches:
                if default != _UNBOUND:
                    return _resolve_configurable_for_closure(state, default, config)
                return None
            if len(matches) > 1:
                best = None
                for candidate in matches:
                    if all([_specializes(candidate[2], other[2]) for other in matches]):
                        best = candidate
                if best != None:
                    return _resolve_configurable_for_closure(state, best[1], config)
                return None
            return _resolve_configurable_for_closure(state, matches[0][1], config)
        if "$concat" in value:
            left = _resolve_configurable_for_closure(state, value["$concat"][0], config)
            right = _resolve_configurable_for_closure(state, value["$concat"][1], config)
            if left == None:
                return right
            if right == None:
                return left
            if type(left) == "dict" and type(right) == "dict":
                merged = dict(left)
                merged.update(right)
                return merged
            return left + right
        if "$merge" in value:
            left = _resolve_configurable_for_closure(state, value["$merge"][0], config)
            right = _resolve_configurable_for_closure(state, value["$merge"][1], config)
            merged = dict(left or {})
            merged.update(right or {})
            return merged
        if "$dict" in value:
            return {key: item for key, item in value["$dict"]}
    return value

def _loading_closure(scope_packages = None):
    """Packages referenced by the requested (or all loaded) rules for the active configuration that were not supplied."""
    rule_records = recorded_intents(match_fields = {"kind": "rule"})
    records_by_label = {r["label"]: r for r in rule_records}
    outputs_to_owner = {}
    for r in rule_records:
        for out_lbl in r.get("outputs", []):
            outputs_to_owner[out_lbl] = r["label"]
    rules = {}
    schemas = {}

    def _rule_schema(record):
        key = record["rule_key"]
        if key in schemas:
            return schemas[key]
        if key.startswith("native%"):
            value = _NATIVE_RULES.get(key[len("native%"):])
        else:
            if key not in rules:
                module, _, name = key.rpartition("%")
                rules[key] = loaded_symbol(module, name)
            value = rules[key]
        data = _rule_data(value)
        sc = _schema(data) if data != None else None
        schemas[key] = sc
        return sc

    # Determine root records: if scope_packages is set, start from targets in those
    # packages and walk only their reachable closure (matching Bazel target-level analysis);
    # otherwise include all loaded rule records.
    scope_set = {pk: True for pk in scope_packages} if scope_packages != None else None
    if scope_set != None:
        active_records = {}
        queue = []
        for r in rule_records:
            repo, pkg, _ = _split_canonical(r["label"])
            if "@@" + repo + "//" + pkg in scope_set:
                active_records[r["label"]] = r
                queue.append(r)
        # First pass: expand all select() conditions & config rules reachable from active_records
        conds = {}
        cond_missing = {}
        visited_cond = {}
        for _ in range(len(rule_records) + 1):
            if not queue:
                break
            nxt = []
            for record in queue:
                schema = _rule_schema(record)
                if schema == None:
                    continue
                is_cfg_rule = record["rule_kind"] in _CLOSURE_CONFIG_KINDS
                for name, spec in schema.items():
                    if name in record["attrs"]:
                        _select_conditions(record["attrs"][name], conds)
                    if is_cfg_rule and spec["type"] in _LABEL_TYPES and name not in _NON_DEPENDENCY_ATTRS:
                        tmp = {}
                        if name in record["attrs"]:
                            _collect_labels(spec["type"], record["attrs"][name], tmp)
                        elif spec.get("default") != None:
                            _collect_labels(spec["type"], spec["default"], tmp)
                        for lbl in tmp:
                            conds[lbl] = True
                    elif name == "target_compatible_with" and name in record["attrs"]:
                        tmp = {}
                        _collect_labels(spec["type"], record["attrs"][name], tmp)
                        for lbl in tmp:
                            conds[lbl] = True
            for lbl in list(conds.keys()):
                if lbl in visited_cond:
                    continue
                visited_cond[lbl] = True
                repo, package, _ = _split_canonical(lbl)
                if repo.startswith("[unknown repo '"):
                    continue
                pk = "@@" + repo + "//" + package
                if pk not in _PACKAGES:
                    cond_missing[pk] = True
                elif lbl in records_by_label and lbl not in active_records:
                    active_records[lbl] = records_by_label[lbl]
                    nxt.append(records_by_label[lbl])
            queue = nxt
        if cond_missing:
            return sorted(cond_missing.keys())

        # Now walk ONLY selected deps starting from scope roots!
        state = _analysis_state()
        cfg = state["configs"]["target"]
        cond_requests = []
        for lbl in sorted(conds.keys()):
            repo, _, _ = _split_canonical(lbl)
            if repo.startswith("[unknown repo '"):
                continue
            if lbl in state["records"]:
                cond_requests.append((lbl, "target"))
        if cond_requests:
            _analyze(state, cond_requests)

        platform_constraints = _platform_constraints(state, cfg)
        missing = {}
        walked = {}
        bfs = []
        for r in rule_records:
            repo, pkg, _ = _split_canonical(r["label"])
            if "@@" + repo + "//" + pkg in scope_set:
                walked[r["label"]] = True
                bfs.append(r)
        for _ in range(len(rule_records) + 1):
            if not bfs:
                break
            nxt_bfs = []
            new_conds = {}
            for record in bfs:
                schema = _rule_schema(record)
                if schema == None:
                    continue
                # Check if any new select conditions in this transitive record need loading/analysis
                for name, spec in schema.items():
                    if name in record["attrs"]:
                        _select_conditions(record["attrs"][name], new_conds)
                if "target_compatible_with" in record["attrs"]:
                    tmp = {}
                    _collect_labels("label_list", record["attrs"]["target_compatible_with"], tmp)
                    for lbl in tmp:
                        new_conds[lbl] = True
            new_cond_missing = {}
            new_cond_reqs = []
            for lbl in sorted(new_conds.keys()):
                if lbl in conds:
                    continue
                conds[lbl] = True
                repo, package, _ = _split_canonical(lbl)
                if repo.startswith("[unknown repo '"):
                    continue
                pk = "@@" + repo + "//" + package
                if pk not in _PACKAGES:
                    new_cond_missing[pk] = True
                elif lbl in state["records"]:
                    new_cond_reqs.append((lbl, "target"))
            if new_cond_missing:
                return sorted(new_cond_missing.keys())
            if new_cond_reqs:
                _analyze(state, new_cond_reqs)

            for record in bfs:
                schema = _rule_schema(record)
                if schema == None:
                    continue
                if "target_compatible_with" in record["attrs"]:
                    tcw = _resolve_configurable_for_closure(state, record["attrs"]["target_compatible_with"], cfg)
                    incompatible = False
                    for c_lbl in (tcw or []):
                        if c_lbl not in platform_constraints:
                            incompatible = True
                            break
                    if incompatible:
                        continue
                labels = {}
                for name, spec in schema.items():
                    if spec["type"] not in _LABEL_TYPES or name in _NON_DEPENDENCY_ATTRS:
                        continue
                    raw_val = record["attrs"][name] if name in record["attrs"] else spec.get("default")
                    if raw_val == None:
                        continue
                    resolved = _resolve_configurable_for_closure(state, raw_val, cfg)
                    if resolved != None:
                        for lbl in _dep_labels(spec["type"], resolved):
                            labels[lbl] = True
                for label in labels:
                    repo, package, _ = _split_canonical(label)
                    if repo.startswith("[unknown repo '"):
                        continue
                    pk = "@@" + repo + "//" + package
                    if pk not in _PACKAGES:
                        missing[pk] = True
                    else:
                        owner_lbl = outputs_to_owner.get(label, label)
                        if owner_lbl in records_by_label and owner_lbl not in walked:
                            walked[owner_lbl] = True
                            nxt_bfs.append(records_by_label[owner_lbl])
            bfs = nxt_bfs
        return sorted(missing.keys())

    # Full-workspace closure (scope_packages == None)
    conds = {}
    cond_missing = {}

    # Pass 1: Ensure every select() condition, target_compatible_with constraint,
    # and config_setting/flag/platform package is loaded before evaluating select().
    for record in rule_records:
        schema = _rule_schema(record)
        if schema == None:
            continue
        is_cfg_rule = record["rule_kind"] in _CLOSURE_CONFIG_KINDS
        for name, spec in schema.items():
            if name in record["attrs"]:
                _select_conditions(record["attrs"][name], conds)
            if is_cfg_rule and spec["type"] in _LABEL_TYPES and name not in _NON_DEPENDENCY_ATTRS:
                tmp = {}
                if name in record["attrs"]:
                    _collect_labels(spec["type"], record["attrs"][name], tmp)
                elif spec.get("default") != None:
                    _collect_labels(spec["type"], spec["default"], tmp)
                for lbl in tmp:
                    conds[lbl] = True
            elif name == "target_compatible_with" and name in record["attrs"]:
                tmp = {}
                _collect_labels(spec["type"], record["attrs"][name], tmp)
                for lbl in tmp:
                    conds[lbl] = True
    for lbl in conds:
        repo, package, _ = _split_canonical(lbl)
        if repo.startswith("[unknown repo '"):
            continue
        pk = "@@" + repo + "//" + package
        if pk not in _PACKAGES:
            cond_missing[pk] = True
    if cond_missing:
        return sorted(cond_missing.keys())

    # Pass 2: Analyze select() conditions & constraints under the active config,
    # then collect only packages referenced by selected branches of compatible targets.
    state = _analysis_state()
    cfg = state["configs"]["target"]
    cond_requests = []
    for lbl in sorted(conds.keys()):
        repo, _, _ = _split_canonical(lbl)
        if repo.startswith("[unknown repo '"):
            continue
        if lbl in state["records"]:
            cond_requests.append((lbl, "target"))
    if cond_requests:
        _analyze(state, cond_requests)

    missing = {}
    platform_constraints = _platform_constraints(state, cfg)
    for record in rule_records:
        schema = _rule_schema(record)
        if schema == None:
            continue
        # Skip deps of targets whose target_compatible_with is incompatible on this platform.
        if "target_compatible_with" in record["attrs"]:
            tcw = _resolve_configurable_for_closure(state, record["attrs"]["target_compatible_with"], cfg)
            incompatible = False
            for c_lbl in (tcw or []):
                if c_lbl not in platform_constraints:
                    incompatible = True
                    break
            if incompatible:
                continue
        labels = {}
        for name, spec in schema.items():
            if spec["type"] not in _LABEL_TYPES or name in _NON_DEPENDENCY_ATTRS:
                continue
            raw_val = record["attrs"][name] if name in record["attrs"] else spec.get("default")
            if raw_val == None:
                continue
            resolved = _resolve_configurable_for_closure(state, raw_val, cfg)
            if resolved != None:
                for lbl in _dep_labels(spec["type"], resolved):
                    labels[lbl] = True
        for label in labels:
            repo, package, _ = _split_canonical(label)
            if repo.startswith("[unknown repo '"):
                continue
            key = "@@" + repo + "//" + package
            if key not in _PACKAGES:
                missing[key] = True
    return sorted(missing.keys())

_struo_builtins = struct(
    CcInfo = CcInfo,
    PyInfo = PyInfo,
    PyRuntimeInfo = PyRuntimeInfo,
    GoInfo = GoInfo,
    CrateInfo = CrateInfo,
    BuildScriptInfo = BuildScriptInfo,
    ProtoInfo = ProtoInfo,
    JavaInfo = JavaInfo,
    SwiftInfo = SwiftInfo,
    AndroidInfo = AndroidInfo,
    cc_common = cc_common,
    DefaultInfo = DefaultInfo,
    OutputGroupInfo = OutputGroupInfo,
    RunEnvironmentInfo = RunEnvironmentInfo,
    TemplateVariableInfo = TemplateVariableInfo,
    ToolchainInfo = ToolchainInfo,
    PlatformInfo = PlatformInfo,
    ConstraintSettingInfo = ConstraintSettingInfo,
    ConstraintValueInfo = ConstraintValueInfo,
    InstrumentedFilesInfo = InstrumentedFilesInfo,
    PackageSpecificationInfo = PackageSpecificationInfo,
    FeatureFlagInfo = FeatureFlagInfo,
    BuildSettingInfo = BuildSettingInfo,
    HOST_CONSTRAINTS = _HOST_CONSTRAINTS,
)
struo_engine = struct(analyze = _analyze_requests, rules = _requested_rules, closure = _loading_closure, graph = _query_graph, builtins = _struo_builtins)
'''

BAZEL_ENGINE_API = (
    _BAZEL_ENGINE_API_CORE
    + _BAZEL_ENGINE_API_LOADING
    + _BAZEL_ENGINE_API_ANALYSIS
    + _BAZEL_ENGINE_API_CONTEXT
    + _BAZEL_ENGINE_API_NATIVE
    + _BAZEL_ENGINE_API_LANG_RULES
    + _BAZEL_ENGINE_API_NATIVE_EXPORTS
    + _BAZEL_ENGINE_API_DRIVER
)
