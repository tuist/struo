def _apple_execution_toolchain():
    execution = execution_context()
    if not execution or (execution.get("executor") or execution.get("provider")) == "local":
        return None
    toolchain = (execution.get("properties") or {}).get("apple")
    # Committed Xcode facts describe the worker's own Xcode, which the
    # toolchain guard checks where each action runs.
    if toolchain == None and _apple_xcode_facts() != None:
        return None
    if type(toolchain) != "dict" or toolchain.get("schema_version") != 1:
        fail("Remote Apple builds require infrastructure.execution.properties.apple with schema_version = 1 and an image-bound Linux toolchain description")
    if not execution.get("environment") or toolchain.get("environment") != execution["environment"]:
        fail("Apple execution toolchain environment must match the selected execution environment; select the matching provider or update its toolchain description")
    if toolchain.get("os") != "linux":
        fail("The Apple execution toolchain description currently supports Linux workers only")
    if toolchain.get("arch") not in ["arm64", "x86_64"]:
        fail("Apple execution toolchain arch must be arm64 or x86_64")
    if "bin" in toolchain or "workspace_sdk" not in toolchain:
        _apple_worker_path(toolchain.get("bin"), "bin")
    if "workspace_sdk" in toolchain:
        bundle = _apple_bundle_path(toolchain["workspace_sdk"], "workspace_sdk")
        if any([key in toolchain for key in ["developer_dir", "tools", "sdks"]]):
            fail("workspace_sdk replaces developer_dir, tools and sdks; configure only one SDK source")
        root = execution_path(bundle)
        tools = root + "/toolset/bin"
        return dict(toolchain, developer_dir = root + "/Developer", tools = tools, bin = toolchain.get("bin", tools))
    for name in ["developer_dir", "tools"]:
        _apple_worker_path(toolchain.get(name), name)
    if type(toolchain.get("sdks")) != "dict":
        fail("Apple execution toolchain sdks must describe the supported SDKs")
    return toolchain

def _apple_bundle_path(path, name):
    if type(path) != "string" or "\x00" in path or "\\" in path or ":" in path or any([part in ["", ".", "..", ".git", ".struo"] for part in path.split("/")]):
        fail(name + " must be a relative path inside the SDK workspace without traversal")
    return path

def _apple_sdk_inputs():
    worker = _apple_execution_toolchain()
    return [worker["workspace_sdk"]] if worker and "workspace_sdk" in worker else []

def _apple_worker_path(path, name):
    if type(path) != "string" or not path.startswith("/") or ".." in path.split("/") or "\x00" in path:
        fail("Apple execution toolchain " + name + " must be an absolute worker path without parent traversal")
    return path

def _apple_execution_os():
    toolchain = _apple_execution_toolchain()
    if toolchain:
        return toolchain["os"]
    facts = _apple_xcode_facts()
    return facts["platform"].split("-")[0] if facts else host_os()

def _apple_execution_arch():
    toolchain = _apple_execution_toolchain()
    if toolchain:
        return toolchain["arch"]
    facts = _apple_xcode_facts()
    return facts["platform"].split("-")[1] if facts else host_arch()

# The committed facts of the workspace's `xcode` toolchain instance, or None
# when it declares none and Apple targets probe the host instead. Every path
# in them is root-relative, and the helpers below spell a location as
# placeholder text that only the toolchain guard resolves where an action
# runs, so string building works on it but host reads reject it. The variant
# does not depend on the host, so a Linux and a Mac client load one graph.
def _apple_xcode_facts():
    record = toolchain_facts("xcode", schema = "struo.xcode.facts.v1")
    if record == None:
        return None
    variants = record["variants"]
    platform = "macos-arm64" if "macos-arm64" in variants else sorted(variants.keys())[0]
    variant = variants[platform]
    return {
        "instance": record["instance"],
        "platform": platform,
        "record": variant["record"],
        "components": {name: component["record"] for name, component in (variant.get("components") or {}).items()},
        # Content digests of the installation and of each SDK, for identities
        # that must change with the bytes rather than with the record body.
        "evidence": dict(
            {name: component["evidence"]["digest"] for name, component in (variant.get("components") or {}).items()},
            _installation = variant["evidence"]["digest"],
        ),
    }

# Whether `value` is toolchain placeholder text, which names a path that
# exists only where an action runs.
def _apple_is_toolchain_text(value):
    return "{{struo.toolchain:" in value

def _apple_facts_text(facts, root, path = ""):
    return toolchain_text(toolchain_path(facts["instance"], root, path))

# The SDK component that `sdk_name`, such as `iphonesimulator` or
# `macosx15.0`, selects, as `(name, record)`.
def _apple_facts_sdk(facts, sdk_name):
    name = sdk_name.lower()
    for _ in range(len(name)):
        if name and (name[-1].isdigit() or name[-1] == "."):
            name = name[:-1]
    component = facts["components"].get(name)
    if component == None:
        _diagnostic_fail(
            "toolchain_component_missing",
            "toolchain",
            "the facts of toolchain instance `%s` have no `%s` SDK; its components are: %s" % (facts["instance"], name, ", ".join(sorted(facts["components"].keys())) or "none"),
            "add `%s` to `components` in `toolchain(name = \"%s\")` and run `struo edit refresh-toolchain-facts %s` on a Mac with that Xcode" % (name, facts["instance"], facts["instance"]),
        )
    return (name, component)

def _apple_facts_sdk_path(facts, sdk_name):
    name, sdk = _apple_facts_sdk(facts, sdk_name)
    return _apple_facts_text(facts, name, sdk["sdk"])

# The default toolchain's `usr/bin`, which holds the compilers and linker.
def _apple_facts_toolchain_bin(facts):
    return _apple_facts_text(facts, "developer_dir", facts["record"]["default_toolchain"] + "/usr/bin")

# A tool in the default toolchain, or with `developer = True` in the
# developer directory's own `usr/bin`.
def _apple_facts_tool(facts, name, developer = False):
    if developer:
        return _apple_facts_text(facts, "developer_dir", "usr/bin/" + name)
    return _apple_facts_toolchain_bin(facts) + "/" + name

# What an action needs from the instance: the SDK components it reads.
# Without `components`, it may read any SDK the instance lists, as resource
# compilers that find their platform through `DEVELOPER_DIR` do.
def _apple_facts_use(facts, components = None):
    return {
        "instance": facts["instance"],
        "platform": facts["platform"],
        "components": sorted(facts["components"].keys()) if components == None else components,
    }

def _apple_facts_compiler_env(facts, sdk_path):
    return {
        "SWIFT_DETERMINISTIC_HASHING": "1",
        "PATH": _apple_facts_toolchain_bin(facts) + ":/usr/bin:/bin",
        "SDKROOT": sdk_path,
    }

# `run_action(requires_toolchain = ...)` for an action that runs `tools`,
# resolved tool dicts that may name the instance they use, or None.
def _apple_requires(*tools):
    uses = [tool["toolchain"] for tool in tools if tool and tool.get("toolchain")]
    if not uses:
        return None
    components = []
    for use in uses:
        for component in use["components"]:
            if component not in components:
                components.append(component)
    return [toolchain_requirement(uses[0]["instance"], uses[0]["platform"], sorted(components))]

# The requirement of an action whose `argv` or `env` carry placeholder text
# from expanded build settings, such as a script phase's environment. It may
# read any SDK the instance lists.
def _apple_requires_text(argv, env):
    values = list(argv) + list(env.values())
    if not [value for value in values if type(value) == "string" and _apple_is_toolchain_text(value)]:
        return None
    facts = _apple_xcode_facts()
    return _apple_requires({"toolchain": _apple_facts_use(facts)}) if facts else None

def _apple_worker_identity():
    return "struo.apple.execution.v1\x00" + content_sha256(_json_encode(execution_context()))

def _apple_worker_sdk(platform, sdk_variant, developer_dir):
    toolchain = _apple_execution_toolchain()
    name = _apple_sdk_name(platform, sdk_variant)
    if developer_dir and developer_dir != toolchain["developer_dir"]:
        fail("xcode_developer_dir must match the selected Apple worker developer_dir; omit the coordinator Xcode override for remote builds")
    if "workspace_sdk" in toolchain:
        bundle = toolchain["workspace_sdk"]
        root = workspace_root() + "/" + bundle
        metadata = root + "/swift-sdk.json"
        if not host_path_is_within(root, workspace_root()) or not host_path_is_within(metadata, root):
            fail("workspace_sdk and swift-sdk.json must stay inside the workspace bundle")
        triple = _apple_triple(platform, "", sdk_variant, _apple_default_arch(platform, sdk_variant), False)
        target = _apple_sdk_target(metadata, triple)
        paths = {}
        for key, field in [("sdk_path", "sdkRootPath"), ("resource_dir", "swiftResourcesPath")]:
            path = _apple_bundle_path(target.get(field), field)
            if not host_path_is_within(root + "/" + path, root):
                fail(field + " must stay inside workspace_sdk")
            paths[key] = execution_path(bundle + "/" + path)
        return dict(paths, sdk_name = name, tools = toolchain["tools"], developer_dir = toolchain["developer_dir"], identity = _apple_worker_identity())
    sdk = toolchain["sdks"].get(name)
    if type(sdk) != "dict":
        fail("Apple execution toolchain does not provide " + name + "; configure that SDK in infrastructure.execution.properties.apple.sdks")
    for key in ["sdk_path", "resource_dir"]:
        _apple_worker_path(sdk.get(key), "sdks." + name + "." + key)
    for key in ["plugins", "plugin_server"]:
        if sdk.get(key):
            _apple_worker_path(sdk[key], "sdks." + name + "." + key)
    if bool(sdk.get("plugins")) != bool(sdk.get("plugin_server")):
        fail("Apple worker SDK plugins and plugin_server must be configured together")
    return dict(sdk, sdk_name = name, tools = toolchain["tools"], developer_dir = toolchain["developer_dir"], identity = _apple_worker_identity())

def _apple_worker_program(name):
    toolchain = _apple_execution_toolchain()
    path = (toolchain.get("programs") or {}).get(name)
    if not path and "workspace_sdk" in toolchain and name == "rcodesign":
        return toolchain["tools"] + "/" + name
    if not path:
        fail("Apple execution toolchain requires programs." + name + "; install the Linux-compatible tool in the selected image and describe its absolute path")
    return _apple_worker_path(path, "programs." + name)
