# Only the trusted prelude sees these bindings. The manifest runs in a separate module.
def unavailable(*args, **kwargs):
    fail("This rule needs a native host operation")

action_history_key = unavailable
content_sha256 = unavailable
copy_path = unavailable
defer_graph = unavailable
expand_actions = unavailable
execution_context = unavailable
execution_path = unavailable
glob_matches = unavailable
host_cached_command = unavailable
host_directory_exists = unavailable
host_env = unavailable
host_file_exists = unavailable
host_file_read = unavailable
host_path_canonicalize = unavailable
host_path_exists = unavailable
host_symlink_target = unavailable
prepare_path = unavailable
workspace_root = unavailable
write_path = unavailable
json_encode = json.encode
json_decode = json.decode

def execution_platform():
    return _current["platform"]

def host_os():
    return execution_platform().get("host_os", execution_platform()["os"])

def host_arch():
    return execution_platform()["arch"]

def host_which(name):
    return host_which_optional(name) or fail("No remote tool: " + name)

def host_which_optional(name):
    return execution_platform().get("tools", {"bash": "/bin/bash", "sh": "/bin/sh"}).get(name)

def host_command(argv):
    return execution_platform()["probes"][json.encode(argv)]

def transitive_set(direct, transitive):
    children = [item.items for item in transitive if item != None]
    items = depset(direct, transitive = children)
    return struct(items = items, to_list = lambda order = "default": depset(direct, order = order, transitive = children).to_list())

def cmd_args(values, format = "{}", before_each = None):
    args = []
    for value in values if type(values) == "list" else values.to_list():
        if before_each:
            args.append(before_each)
        args.append(format.format(value))
    return args

_current = {}

def declare_output(name):
    return _current["dir"] + "/" + name

def glob(patterns):
    # The host expands srcs to exact paths and provider files before analysis.
    return patterns

def run_action(**action):
    action["argv"] = [arg for item in action["argv"] for arg in (item if type(item) == "list" else [item])]
    if type(action["inputs"]) != "list":
        action["inputs"] = action["inputs"].to_list()
    _current["actions"].append(action)

def analyze(request):
    if "tokens" in request:
        tokens = request["tokens"] + ["default"]
        return [_resolve_configured_value(t, tokens, t.get("name", ""), "target") for t in request["targets"]]
    kinds = {"genrule": genrule, "filegroup": filegroup, "alias": alias, "c_library": c_library}
    _current["platform"] = request["platform"]
    providers = {}
    result = []
    for target in request["targets"]:
        name = target["name"]
        sources = []
        deps = []
        for path in target.get("srcs", []):
            if path.startswith("./"):
                dep = providers[path[2:]]
                deps.append(dep)
                sources.extend(dep["files"])
            else:
                sources.append(path)
        _current["dir"] = ".struo/out/" + name
        _current["actions"] = []
        roles = {"srcs": deps}
        if target["kind"] == "alias":
            roles["actual"] = [providers[target["attrs"]["actual"][2:]]]
        ctx = {
            "verb": "build",
            "label": {"id": name, "package": "", "name": name},
            "attr": target.get("attrs", {}),
            "build_dir": _current["dir"],
            "deps_by_role": roles,
            "deps": [],
            "srcs": sources,
        }
        provider = kinds[target["kind"]]["impl"](ctx)
        providers[name] = provider
        result.append({"name": name, "actions": _current["actions"], "files": provider.get("files", [provider.get("default_output")])})
    return result
