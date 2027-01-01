# Only the trusted prelude sees these bindings. The manifest runs in a separate module.
def unavailable(*args, **kwargs):
    fail("This rule needs a native host operation")

action_history_key = unavailable
content_sha256 = unavailable
copy_path = unavailable
defer_graph = unavailable
execution_context = unavailable
execution_path = unavailable
glob_matches = unavailable
host_cached_command = unavailable
host_command = unavailable
host_directory_exists = unavailable
host_env = unavailable
host_file_exists = unavailable
host_file_read = unavailable
host_path_canonicalize = unavailable
host_symlink_target = unavailable
host_which = unavailable
host_which_optional = unavailable
prepare_path = unavailable
transitive_set = unavailable
workspace_root = unavailable
write_path = unavailable
json_encode = json.encode
json_decode = json.decode

def execution_platform():
    return _current["platform"]

def host_os():
    return "wasm"

_current = {}

def declare_output(name):
    return _current["dir"] + "/" + name

def glob(patterns):
    # The host expands srcs to exact paths and provider files before analysis.
    return patterns

def run_action(**action):
    _current["actions"].append(action)

def analyze(request):
    kinds = {"genrule": genrule, "filegroup": filegroup, "alias": alias}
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
            "srcs": sources,
        }
        provider = kinds[target["kind"]]["impl"](ctx)
        providers[name] = provider
        result.append({"name": name, "actions": _current["actions"], "files": provider["files"]})
    return result
