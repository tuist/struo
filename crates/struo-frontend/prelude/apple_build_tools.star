def _xcode_swift_package_configuration(configuration):
    name = configuration.lower()
    return "debug" if "debug" in name or "development" in name else "release"

def _swiftpm_identity_spelling(location):
    identity = _basename(location)
    return identity[:-4] if _ends_with(identity, ".git") else identity

def _apple_build_tool_commands(manifest):
    commands = []
    command = None
    in_commands = False
    for line in manifest.split("\n"):
        if line == "commands:":
            in_commands = True
        elif in_commands and line and not line.startswith(" "):
            break
        elif in_commands and line.startswith("  ") and not line.startswith("   "):
            command = {"name": json_decode(line.strip()[:-1])}
            commands.append(command)
        elif command != None and line.startswith("    ") and not line.startswith("     "):
            key, separator, value = line.strip().partition(":")
            value = value.strip()
            if key in ["inputs", "outputs", "args", "description", "working-directory"]:
                command[key] = json_decode(value)
            elif key == "tool":
                command[key] = value
            elif key == "env":
                command["env"] = {}
        elif command != None and line.startswith("      ") and "env" in command:
            key, separator, value = line.strip().partition(": ")
            command["env"][json_decode(key)] = json_decode(value)
    return commands

def _apple_build_tool_local_path(path):
    if path == workspace_root():
        return "."
    root = workspace_root() + "/"
    if not path.startswith(root) or ".." in path.split("/"):
        fail("Build-tool path must stay inside the workspace: " + path)
    return path[len(root):]

def _apple_build_tool_output_root(commands, requested):
    if requested.endswith("/tools/") and not any([path.startswith(requested) for command in commands for path in (command.get("inputs") or []) + (command.get("outputs") or []) + (command.get("args") or [])]):
        return requested[:-len("tools/")] + "destination/"
    return requested

def apple_build_tool_plan(ctx):
    args = ctx["args"]
    commands = _apple_build_tool_commands(host_file_read(workspace_root() + "/" + args["manifest"]))
    output_root = _apple_build_tool_output_root(commands, workspace_root() + "/" + args["output_root"] + "/")
    pending = {}
    producers = {}
    for command in commands:
        outputs = command.get("outputs") or []
        argv = command.get("args") or []
        signature = (command.get("description") or "") + "-" + content_sha256("|".join(argv))
        if command.get("tool") != "shell" or not outputs:
            continue
        if not any([path.startswith(output_root) or path.startswith("<" + _apple_swift_module_name(args["target_name"]) + "-") for path in outputs]):
            continue
        target_root = workspace_root() + "/" + _parent_dir(args["output_root"]) + "/"
        role_paths = [path for path in argv + (command.get("inputs") or []) if path.startswith(target_root)]
        if role_paths and not any([path.startswith(output_root) for path in role_paths]):
            continue
        if command["name"] != signature:
            fail("Unsupported SwiftPM build-tool command format for " + command["name"] + "; select an Apple Swift 6.3.3 toolchain")
        pending[command["name"]] = command
        for path in outputs:
            producers[path] = command["name"]
    ordered = []
    for _ in range(len(pending)):
        ready = [command for command in pending.values() if not any([producers.get(path) in pending for path in command.get("inputs") or []])]
        if not ready:
            if pending:
                fail("Build-tool commands contain a dependency cycle: " + ", ".join(pending.keys()))
            break
        for command in ready:
            ordered.append(command)
            pending.pop(command["name"])
    for index in range(len(ordered)):
        command = ordered[index]
        outputs = command.get("outputs") or []
        local_outputs = [_apple_build_tool_local_path(path) for path in outputs if not path.startswith("<")]
        inputs = [_apple_build_tool_local_path(path) for path in command.get("inputs") or [] if path.startswith(workspace_root() + "/")]
        run_action(
            argv = command["args"],
            inputs = inputs,
            outputs = local_outputs,
            create_dirs = _unique([_parent_dir(path) for path in local_outputs]),
            cwd = _apple_build_tool_local_path(command.get("working-directory") or args["package_path"]),
            env = command.get("env") or {},
            cacheable = False,
            inherit_parent_env = True,
            sandbox = "off",
            depends_on_prior_actions = False,
            identifier = "build_tool_" + str(index),
            display_name = command.get("description") or "Run package build tool",
        )

# The plugin host frames one request for a compiled package plugin and writes
# the plugin's framed replies as a JSON array. `run_action` has no standard
# input, and the framing is binary, so a small host program owns both.
_APPLE_PLUGIN_HOST_SOURCE = r"""import Foundation

// Runs one package plugin invocation: frames the request for the plugin's
// standard input, then writes the plugin's framed replies as a JSON array.
func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data(("error: " + message + "\n").utf8))
    exit(2)
}

let arguments = CommandLine.arguments
guard arguments.count == 4 else { fail("usage: plugin-host <plugin> <request.json> <replies.json>") }
let replies = URL(fileURLWithPath: arguments[3])
let framedRequest = replies.appendingPathExtension("request")
let framedReplies = replies.appendingPathExtension("framed")

func frame(_ payload: Data) -> Data {
    var count = UInt64(payload.count).littleEndian
    return withUnsafeBytes(of: &count) { Data($0) } + payload
}

do {
    let request = try Data(contentsOf: URL(fileURLWithPath: arguments[2]))
    try frame(request).write(to: framedRequest)
    _ = FileManager.default.createFile(atPath: framedReplies.path, contents: nil)
    let process = Process()
    process.executableURL = URL(fileURLWithPath: arguments[1])
    process.standardInput = try FileHandle(forReadingFrom: framedRequest)
    process.standardOutput = try FileHandle(forWritingTo: framedReplies)
    try process.run()
    process.waitUntilExit()

    let output = try Data(contentsOf: framedReplies)
    var messages: [Data] = []
    var failed = process.terminationReason != .exit || process.terminationStatus != 0
    var offset = output.startIndex
    while output.endIndex - offset >= 8 {
        let count = output[offset..<offset + 8].reversed().reduce(UInt64(0)) { $0 << 8 | UInt64($1) }
        offset += 8
        guard count <= UInt64(output.endIndex - offset) else { fail("plugin sent a truncated message") }
        let payload = output[offset..<offset + Int(count)]
        offset += Int(count)
        messages.append(payload)
        if let message = try JSONSerialization.jsonObject(with: payload) as? [String: Any],
           let diagnostic = message["emitDiagnostic"] as? [String: Any] {
            let severity = diagnostic["severity"] as? String ?? "error"
            var location = ""
            if let file = diagnostic["file"] as? String {
                location = file + ":" + ((diagnostic["line"] as? Int).map { "\($0): " } ?? " ")
            }
            FileHandle.standardError.write(Data("\(location)\(severity): \(diagnostic["message"] as? String ?? "")\n".utf8))
            failed = failed || severity == "error"
        }
    }
    var json = Data("[".utf8)
    for (index, message) in messages.enumerated() {
        if index > 0 { json.append(Data(",".utf8)) }
        json.append(message)
    }
    json.append(Data("]".utf8))
    try json.write(to: replies)
    try? FileManager.default.removeItem(at: framedRequest)
    try? FileManager.default.removeItem(at: framedReplies)
    if failed {
        if process.terminationReason != .exit { fail("plugin stopped on signal \(process.terminationStatus)") }
        exit(process.terminationStatus == 0 ? 1 : process.terminationStatus)
    }
} catch {
    fail("\(error)")
}
"""

def _apple_plugin_dependency(ctx, reference):
    wanted = _resolve_dep_ref(reference, ctx["label"]["package"])
    for dependency in ctx.get("deps") or []:
        if dependency.get("label_id") == wanted:
            return dependency
    return None

def _apple_plugin_version_part(text):
    digits = ""
    for character in text.elems():
        if not character.isdigit():
            break
        digits += character
    return int(digits) if digits else 0

def _apple_plugin_language_version(tools_version):
    major = tools_version[0]
    if major >= 5:
        return str(major)
    return "4.2" if tools_version[:2] == [4, 2] else "4"

def _apple_plugin_vended_tools(label, bundle):
    root = workspace_root() + "/"
    if not host_file_exists(root + bundle + "/info.json"):
        # A downloaded archive extracts to a directory that contains the bundle.
        candidates = [path for path in host_command([host_which("find"), "-L", root + bundle, "-mindepth", "1", "-maxdepth", "1", "-type", "d", "-name", "*.artifactbundle"]).split("\n") if path]
        if len(candidates) != 1:
            fail(label + ": expected one `.artifactbundle` with info.json in `" + bundle + "`, found " + str(len(candidates)))
        bundle = candidates[0][len(root):]
    host = _apple_artifact_bundle_triple(_apple_triple("macos", "", "simulator", host_arch(), False))
    tools = {}
    artifacts = json_decode(host_file_read(root + bundle + "/info.json")).get("artifacts") or {}
    for name in sorted(artifacts.keys()):
        if (artifacts[name].get("type") or "") != "executable":
            continue
        for variant in artifacts[name].get("variants") or []:
            triples = [triple for triple in variant.get("supportedTriples") or [] if _apple_artifact_bundle_triple(triple) == host]
            # A variant for another host must not replace one that runs here.
            if triples or name not in tools:
                tools[name] = {"path": bundle + "/" + variant["path"], "triples": (tools.get(name) or {}).get("triples", []) + triples}
    return tools

def _apple_package_plugin_impl(ctx):
    if _apple_execution_toolchain():
        fail(ctx["label"]["id"] + ": SwiftPM build-tool plugins are not yet supported with the Linux execution toolchain; provide generated sources instead")
    attrs = ctx["attr"]
    label = ctx["label"]["id"]
    name = attrs["plugin_name"]
    sources = _filter_swift_sources(glob(ctx["srcs"]))
    if not sources:
        fail(label + ": build-tool plugin `" + name + "` has no Swift sources")
    swiftc = _resolve_swiftc("macos", "simulator", attrs.get("xcode_developer_dir") or "")
    api = _parent_dir(_parent_dir(swiftc["swiftc_path"])) + "/lib/swift/pm/PluginAPI"
    tools_version = [_apple_plugin_version_part(part) for part in ((attrs.get("tools_version") or "5.9.0") + ".0.0").split(".")[:3]]
    module = _apple_swift_module_name(name)
    executable = declare_output(module)
    run_action(
        argv = list(swiftc["argv"]) + [
            "-L", api, "-lPackagePlugin", "-Xlinker", "-rpath", "-Xlinker", api, "-I", api,
            "-swift-version", _apple_plugin_language_version(tools_version),
            "-package-description-version", ".".join([str(part) for part in tools_version]),
            "-parse-as-library", "-module-name", module, "-o", executable,
        ] + sources,
        inputs = sources,
        outputs = [executable],
        env = swiftc["env"], requires_toolchain = _apple_requires(swiftc),
        toolchain_identity = swiftc["identity"],
        identifier = "compile_package_plugin",
        display_name = "Compile package plugin · " + name,
    )
    host_source = declare_output("PluginHost.swift")
    host = declare_output("plugin-host")
    write_path(host_source, _APPLE_PLUGIN_HOST_SOURCE)
    run_action(
        argv = list(swiftc["argv"]) + ["-O", "-module-name", "StruoPluginHost", "-o", host, host_source],
        inputs = [host_source],
        outputs = [host],
        env = swiftc["env"], requires_toolchain = _apple_requires(swiftc),
        toolchain_identity = swiftc["identity"],
        identifier = "compile_package_plugin_host",
        display_name = "Compile package plugin host · " + name,
    )
    tools = {}
    for tool in json_decode(attrs.get("tools") or "[]"):
        if tool.get("bundle"):
            tools.update(_apple_plugin_vended_tools(label, tool["bundle"]))
            continue
        for reference in tool.get("deps") or []:
            dependency = _apple_plugin_dependency(ctx, reference) or {}
            path = dependency.get("app_executable") or dependency.get("executable_path")
            if path:
                tools[tool["name"]] = {"path": path, "triples": None}
                break
    return {
        "label_id": label,
        "plugin_name": name,
        "plugin_executable": executable,
        "plugin_host": host,
        "plugin_tools": tools,
        # A toolchain from committed facts has no path at analysis time, and the
        # plugin request is a written file, so the plugin finds its tools there
        # only through the host PATH.
        "plugin_search_directories": [] if swiftc.get("toolchain") else [_parent_dir(swiftc["swiftc_path"])],
    }

def _apple_plugin_wire_path(state, path):
    # The wire format names each path by its parent's index and one component.
    # Both spellings of the parent key are written because the format renamed
    # it, and a plugin library ignores the one it does not know.
    current = None
    prefix = ""
    for part in path.split("/"):
        if not part:
            continue
        prefix += "/" + part
        known = state["ids"].get(prefix)
        if known == None:
            known = len(state["paths"])
            state["paths"].append({"baseURLId": current, "basePathId": current, "subpath": part})
            state["ids"][prefix] = known
        current = known
    if current == None:
        fail("Swift package plugins cannot be given the file system root as a path")
    return current

def _apple_plugin_wire_origin(state, package):
    origin = package["origin"]
    if origin[0] == "local":
        return {"local": {"path": _apple_plugin_wire_path(state, _apple_host_path(package["path"]))}}
    if origin[0] == "repository":
        return {"repository": {"url": origin[1], "displayVersion": origin[2] or "no version", "scmRevision": origin[3] or "no revision"}}
    if origin[0] == "registry":
        return {"registry": {"identity": origin[1], "displayVersion": origin[2] or "no version"}}
    return {"root": {}}

def _apple_plugin_wire_target_info(state, target):
    kind = target["type"]
    if kind == "system":
        return {"systemLibraryInfo": {"pkgConfig": target.get("pkg_config"), "compilerFlags": [], "linkerFlags": []}}
    if kind == "binary":
        artifact = target.get("artifact") or ""
        return {"binaryArtifactInfo": {
            "kind": {"xcframework": {}} if artifact.endswith(".xcframework") else {"artifactsArchive": {}},
            "origin": {"remote": {"url": target["url"]}} if target.get("url") else {"local": {}},
            "artifactId": _apple_plugin_wire_path(state, _apple_host_path(artifact or target["path"])),
        }}
    files = []
    for path, role in target.get("files") or []:
        absolute = _apple_host_path(path)
        files.append({"basePathId": _apple_plugin_wire_path(state, _parent_dir(absolute)), "name": _basename(absolute), "type": role})
    source_kind = {"executable": "executable", "test": "test", "macro": "macro"}.get(kind, "generic")
    if target.get("clang"):
        return {"clangSourceModuleInfo": {
            "moduleName": target["module"], "kind": source_kind, "sourceFiles": files,
            "preprocessorDefinitions": [], "headerSearchPaths": [],
            "publicHeadersDirId": _apple_plugin_wire_path(state, _apple_host_path(target["public_headers"])),
            "linkedLibraries": [], "linkedFrameworks": [],
        }}
    return {"swiftSourceModuleInfo": {
        "moduleName": target["module"], "kind": source_kind, "sourceFiles": files,
        "compilationConditions": [], "linkedLibraries": [], "linkedFrameworks": [],
    }}

def _apple_plugin_wire_message(plan, target_name, work_directory, tools, search_directories):
    # The request Swift Package Manager sends a build-tool plugin: the package
    # graph around one target, with every entity named by its list index.
    state = {"ids": {}, "paths": []}
    packages = plan["packages"]
    package_ids = {}
    target_ids = {}
    product_ids = {}
    for package in packages:
        identity = package["identity"].lower()
        package_ids[identity] = len(package_ids)
        for target in package["targets"]:
            target_ids[(identity, target["name"])] = len(target_ids)
        for product in package["products"]:
            product_ids[(identity, product["name"])] = len(product_ids)
    wire_targets = []
    wire_products = []
    wire_packages = []
    for package in packages:
        identity = package["identity"].lower()
        for target in package["targets"]:
            dependencies = []
            for dependency in target.get("dependencies") or []:
                if dependency[0] == "target":
                    known = target_ids.get((identity, dependency[1]))
                    if known != None:
                        dependencies.append({"target": {"targetId": known}})
                    continue
                owners = [dependency[2].lower()] if dependency[2] else [identity] + [other for other in package_ids if other != identity]
                for owner in owners:
                    known = product_ids.get((owner, dependency[1]))
                    if known != None:
                        dependencies.append({"product": {"productId": known}})
                        break
            wire_targets.append({
                "name": target["name"],
                "directoryId": _apple_plugin_wire_path(state, _apple_host_path(target["path"])),
                "dependencies": dependencies,
                "info": _apple_plugin_wire_target_info(state, target),
            })
        for product in package["products"]:
            members = [target_ids[(identity, name)] for name in product["targets"] if (identity, name) in target_ids]
            info = {"library": {"kind": {product.get("linkage") or "automatic": {}}}}
            if product["type"] == "executable":
                info = {"executable": {"mainTargetId": target_ids[(identity, product["main"])]}}
            wire_products.append({"name": product["name"], "targetIds": members, "info": info})
        version = package["tools_version"]
        wire_packages.append({
            "identity": package["identity"] or _basename(workspace_root().rstrip("/")).lower(),
            "displayName": package["name"],
            "directoryId": _apple_plugin_wire_path(state, _apple_host_path(package["path"])),
            "origin": _apple_plugin_wire_origin(state, package),
            "toolsVersion": {"major": version[0], "minor": version[1], "patch": version[2]},
            "dependencies": [{"packageId": package_ids[dependency.lower()]} for dependency in package["dependencies"] if dependency.lower() in package_ids],
            "productIds": [product_ids[(identity, product["name"])] for product in package["products"]],
            "targetIds": [target_ids[(identity, target["name"])] for target in package["targets"]],
        })
    root = plan["package"].lower()
    if (root, target_name) not in target_ids:
        fail("Swift package target `" + target_name + "` is not in the plan of package `" + plan["package"] + "`")
    return {"createBuildToolCommands": {
        "context": {
            "paths": state["paths"],
            "targets": wire_targets,
            "products": wire_products,
            "packages": wire_packages,
            "xcodeTargets": [],
            "xcodeProjects": [],
            "pluginWorkDirId": _apple_plugin_wire_path(state, work_directory),
            "toolSearchDirIds": [_apple_plugin_wire_path(state, directory) for directory in search_directories],
            "accessibleTools": {name: {"path": _apple_plugin_wire_path(state, _apple_host_path(tool["path"])), "triples": tool.get("triples")} for name, tool in tools.items()},
        },
        "rootPackageId": package_ids[root],
        "targetId": target_ids[(root, target_name)],
        "pluginGeneratedSources": [],
        "pluginGeneratedResources": [],
    }}

def _apple_plugin_reply_path(value):
    # Newer plugin libraries send file URLs where older ones sent paths.
    if value.startswith("file://"):
        value = percent_decode(value[len("file://"):])
    return value.rstrip("/") if len(value) > 1 else value

def _apple_plugin_reply_commands(messages):
    commands = []
    for message in messages:
        for kind in ["definePrebuildCommand", "defineBuildCommand"]:
            body = message.get(kind)
            if body == None:
                continue
            configuration = body["configuration"]
            commands.append({
                "prebuild": kind == "definePrebuildCommand",
                "name": configuration.get("displayName") or "",
                "argv": [_apple_plugin_reply_path(configuration["executable"])] + configuration["arguments"],
                "env": configuration.get("environment") or {},
                "cwd": _apple_plugin_reply_path(configuration.get("workingDirectory") or ""),
                "inputs": [_apple_plugin_reply_path(path) for path in body.get("inputFiles") or []],
                "outputs": [_apple_plugin_reply_path(path) for path in body.get("outputFiles") or []],
                "directory": _apple_plugin_reply_path(body.get("outputFilesDirectory") or ""),
            })
    return commands

def _apple_plugin_ordered_build_commands(commands):
    producers = {}
    for index in range(len(commands)):
        for path in commands[index]["outputs"]:
            producers[path] = index
    pending = {index: commands[index] for index in range(len(commands))}
    ordered = []
    for _ in range(len(commands)):
        ready = [index for index, command in pending.items() if not any([producers.get(path) in pending and producers.get(path) != index for path in command["inputs"]])]
        if not ready:
            fail("Build-tool commands contain a dependency cycle: " + ", ".join([command["name"] for command in pending.values()]))
        for index in ready:
            ordered.append(pending.pop(index))
        if not pending:
            break
    return ordered

def apple_build_tool_commands(ctx):
    args = ctx["args"]
    root = workspace_root() + "/"
    prebuild = []
    build = []
    for reply in args["replies"]:
        for command in _apple_plugin_reply_commands(json_decode(host_file_read(root + reply))):
            if command["prebuild"]:
                prebuild.append(command)
            elif command["outputs"] or args["run_output_free"]:
                build.append(command)
    commands = prebuild + _apple_plugin_ordered_build_commands(build)
    for index in range(len(commands)):
        command = commands[index]
        outputs = [_apple_build_tool_local_path(path) for path in command["outputs"]]
        # Tools and inputs outside the workspace, such as the toolchain's, are
        # not tracked files.
        inputs = [_apple_build_tool_local_path(path) for path in command["argv"][:1] + command["inputs"] if path.startswith(root)]
        run_action(
            argv = command["argv"],
            inputs = [] if command["prebuild"] else _unique(inputs),
            outputs = outputs,
            create_dirs = _unique([_parent_dir(path) for path in outputs] + ([_apple_build_tool_local_path(command["directory"])] if command["prebuild"] else [])),
            cwd = _apple_build_tool_local_path(command["cwd"] or args["package_path"]),
            env = command["env"], requires_toolchain = _apple_requires(command),
            cacheable = False,
            inherit_parent_env = True,
            sandbox = "off",
            depends_on_prior_actions = False,
            identifier = ("prebuild_tool_" if command["prebuild"] else "build_tool_") + str(index),
            display_name = command["name"] or "Run package build tool",
        )

def _apple_build_tool_planned_impl(ctx, attrs, plan):
    label = ctx["label"]["id"]
    target_name = attrs["target_name"]
    if plan.get("missing"):
        fail(label + ": Swift package target `" + target_name + "` uses build-tool plugin `" + plan["missing"][0] + "`, which is not a plugin target of its package or a plugin product of a package it depends on")
    package_path = [package["path"] for package in plan["packages"] if package["identity"] == plan["package"]][0]
    package_path = _apple_host_path(package_path).rstrip("/")
    root = declare_output("plugins")
    replies = []
    for plugin in plan["plugins"]:
        provider = _apple_plugin_dependency(ctx, plugin["label"]) or {}
        if not provider.get("plugin_executable"):
            fail(label + ": dependency `" + plugin["label"] + "` does not compile build-tool plugin `" + plugin["name"] + "`")
        work = root + "/" + plugin["name"]
        request = declare_output("requests/" + plugin["name"] + ".json")
        reply = declare_output("replies/" + plugin["name"] + ".json")
        search = _unique(provider["plugin_search_directories"] + [directory for directory in (host_env("PATH") or "").split(":") if directory.startswith("/")])
        write_path(request, _json_encode(_apple_plugin_wire_message(plan, target_name, workspace_root() + "/" + work, provider["plugin_tools"], search)))
        run_action(
            argv = [workspace_root() + "/" + path for path in [provider["plugin_host"], provider["plugin_executable"], request, reply]],
            inputs = [provider["plugin_host"], provider["plugin_executable"], request],
            outputs = [reply],
            create_dirs = [work, _parent_dir(reply)],
            cwd = _apple_build_tool_local_path(package_path),
            cacheable = False,
            inherit_parent_env = True,
            sandbox = "off",
            identifier = "plan_build_tools_" + plugin["name"],
            display_name = "Plan package build tools · " + target_name + " · " + plugin["name"],
        )
        replies.append(reply)
    expand_actions(
        implementation = "apple_build_tool_commands",
        inputs = replies,
        outputs = [],
        args = {"replies": replies, "package_path": package_path, "run_output_free": bool(plan.get("run_output_free"))},
    )
    return {
        "label_id": label,
        "generated_files_root": root,
        "generated_target_name": target_name,
        "generated_build_role": attrs.get("build_role") or "destination",
        "generated_clang_flags": attrs.get("per_language_clang_flags") or {},
        "build_tool_replies": replies,
    }

def _apple_plugin_generated_paths(dependency):
    # Declared build command outputs, and whatever a prebuild command left at
    # the top of its output directory.
    paths = []
    for reply in dependency.get("build_tool_replies") or []:
        for command in _apple_plugin_reply_commands(json_decode(host_file_read(workspace_root() + "/" + reply))):
            if command["prebuild"]:
                paths.extend([command["directory"] + "/" + name for name in sorted(host_read_dir(command["directory"]))])
            else:
                paths.extend(command["outputs"])
    return paths

def _apple_build_tools_impl(ctx):
    if _apple_execution_toolchain():
        fail(ctx["label"]["id"] + ": SwiftPM build-tool plugins are not yet supported with the Linux execution toolchain; provide generated sources instead")
    attrs = ctx["attr"]
    if attrs.get("plugin_plan"):
        return _apple_build_tool_planned_impl(ctx, attrs, json_decode(attrs["plugin_plan"]))
    package_path = workspace_root() if attrs["package_path"] == "." else _apple_host_path(attrs["package_path"])
    platform = attrs.get("platform") or "macos"
    sdk_variant = attrs.get("sdk_variant") or "simulator"
    build_role = attrs.get("build_role") or "destination"
    swiftc = _resolve_swiftc(platform, sdk_variant, attrs.get("xcode_developer_dir") or "")
    swift = _parent_dir(swiftc["swiftc_path"]) + "/swift"
    scratch = declare_output("planning")
    roots = declare_output("Packages.xcworkspace/contents.xcworkspacedata")
    package_identity = _basename(package_path).lower()
    if package_identity.endswith(".git"):
        package_identity = package_identity[:-4]
    plugin_outputs = scratch + "/plugins/outputs"
    output_root = plugin_outputs + "/" + package_identity + "/" + attrs["target_name"] + "/" + build_role
    configuration = _xcode_swift_package_configuration(attrs.get("configuration") or "Debug")
    manifest = scratch + "/" + configuration + ".yaml"
    write_path(roots, '<Workspace version="1.0"><FileRef location="absolute:' + _xml_escape(package_path) + '"/></Workspace>')
    pins = []
    mirrors = []
    mirror_checkouts = {}
    case_variants = {}
    for identity, encoded in (attrs.get("dependencies") or {}).items():
        dependency = json_decode(encoded)
        path = _apple_host_path(dependency["path"])
        pin = dependency["pin"]
        state = {key: value for key, value in pin["state"].items() if value}
        if pin["kind"] == "registry":
            pins.append({"identity": identity, "kind": "registry", "location": "", "state": state})
            scope, separator, name = identity.partition(".")
            source = _apple_build_tool_local_path(path)
            destination = scratch + "/registry/downloads/" + scope + "/" + name + "/" + state["version"]
            copy_path(source, destination, kind = "tree", inputs = [source])
        else:
            checkout_identity = _basename(path).lower()
            if checkout_identity.endswith(".git"):
                checkout_identity = checkout_identity[:-4]
            if checkout_identity != identity:
                fail("Build-tool dependency checkout must retain its package identity: " + identity + " at " + path)
            names = {location: _swiftpm_identity_spelling(location.rstrip("/")) for location in dependency["locations"]}
            root = ""
            revision = state.get("revision")
            if revision and any([name.lower() == identity and name != _swiftpm_identity_spelling(path) for name in names.values()]):
                key = content_sha256(_json_encode([path, revision]))
                root = workspace_root() + "/.struo/swift-package-mirrors/" + key + "/"
                mirror_checkouts[root + identity] = {"url": path, "revision": revision, "path": root + identity}
            for location, name in names.items():
                mirror = root + (name if name.lower() == identity else identity) if root else path
                if root and mirror != root + identity:
                    case_variants[mirror] = {"url": path, "revision": revision, "path": mirror}
                mirrors.append({"original": location, "mirror": mirror})
            pins.append({"identity": identity, "kind": "localSourceControl", "location": root + identity if root else path, "state": state})
    if mirror_checkouts:
        cache_root = host_env("XDG_CACHE_HOME") or host_env("HOME") + "/.cache"
        cache_root += "/struo/repositories"
        # SwiftPM collapses case variants of one location, but not different parents.
        # Validate the canonical spelling before the variants. On a case-insensitive disk
        # all variants then validate the same checkout without modifying it.
        host_git_checkouts(mirror_checkouts.values(), cache_root = cache_root)
        if case_variants:
            host_git_checkouts(case_variants.values(), cache_root = cache_root)
    resolved = declare_output("Packages.xcworkspace/xcshareddata/swiftpm/Package.resolved")
    mirror_config = declare_output("Packages.xcworkspace/xcshareddata/swiftpm/configuration/mirrors.json")
    write_path(resolved, _json_encode({"version": 2, "pins": pins}))
    write_path(mirror_config, _json_encode({"version": 1, "object": mirrors}))
    inputs = [roots, resolved, mirror_config]
    registry_config = package_path + "/.swiftpm/configuration/registries.json"
    if host_file_exists(registry_config):
        output = declare_output("Packages.xcworkspace/xcshareddata/swiftpm/configuration/registries.json")
        write_path(output, host_file_read(registry_config))
        inputs.append(output)
    argv = [
        swift, "build", "--package-path", package_path,
        "--scratch-path", workspace_root() + "/" + scratch,
        "--multiroot-data-file", workspace_root() + "/" + _parent_dir(roots),
        "--build-system", "native", "-c", configuration,
        "--triple", _apple_triple(platform, attrs.get("minimum_os") or "13.0", sdk_variant, _apple_default_arch(platform, sdk_variant), False),
        "--sdk", swiftc["sdk_path"],
        "--disable-sandbox", "--disable-build-manifest-caching", "--disable-automatic-resolution",
        "--print-manifest-job-graph", "-j", "1",
        "--target", attrs["target_name"],
    ]
    if attrs.get("declares_traits"):
        argv.append("--disable-default-traits")
        if attrs.get("traits"):
            argv.extend(["--traits", ",".join(attrs["traits"])])
    env = dict(swiftc["env"])
    env["SWIFTPM_MIRROR_CONFIG"] = workspace_root() + "/" + mirror_config
    run_action(
        argv = argv,
        inputs = inputs,
        outputs = [manifest],
        clean_paths = [plugin_outputs],
        create_dirs = [scratch],
        cwd = _apple_build_tool_local_path(package_path),
        env = env,
        cacheable = False,
        inherit_parent_env = True,
        sandbox = "off",
        identifier = "plan_build_tools",
        display_name = "Plan package build tools · " + attrs["target_name"],
    )
    expand_actions(
        implementation = "apple_build_tool_plan",
        inputs = [manifest],
        outputs = [],
        args = {"manifest": manifest, "output_root": output_root, "package_path": package_path, "target_name": attrs["target_name"]},
    )
    return {
        "label_id": ctx["label"]["id"],
        "generated_files_root": output_root,
        "generated_target_name": attrs["target_name"],
        "generated_build_role": build_role,
        "generated_clang_flags": attrs.get("per_language_clang_flags") or {},
        "build_tool_manifest": manifest,
    }

_APPLE_GENERATED_HEADER_EXTENSIONS = [".h", ".hh", ".hpp", ".hxx", ".inc", ".inl", ".ipp", ".tpp", ".def", ".modulemap"]

def _apple_build_tool_files(ctx):
    files = {"sources": [], "headers": [], "resources": [], "structured_resources": []}
    for dependency in ctx.get("deps") or []:
        for path in _apple_plugin_generated_paths(dependency):
            local = _apple_build_tool_local_path(path)
            if _filter_swift_sources([path]) or _filter_objc_sources([path]) or _filter_c_sources([path]) or _filter_cxx_sources([path]) or _filter_assembly_sources([path]):
                files["sources"].append(local)
            elif _filter_by_extensions([path], _APPLE_GENERATED_HEADER_EXTENSIONS):
                files["headers"].append(local)
            elif host_path_exists(path) and not host_file_exists(path):
                files["structured_resources"].append(local)
            else:
                files["resources"].append(local)
        root = dependency.get("generated_files_root")
        target = dependency.get("generated_target_name")
        manifest = dependency.get("build_tool_manifest")
        if not root or not target or not manifest:
            continue
        commands = _apple_build_tool_commands(host_file_read(workspace_root() + "/" + manifest))
        absolute_root = _apple_build_tool_output_root(commands, workspace_root() + "/" + root + "/")
        build_dir = "/" + target + ("-tool" if absolute_root.endswith("/tools/") else "") + ".build/"
        for command in commands:
            inputs = [path for path in command.get("inputs") or [] if path.startswith(absolute_root)]
            outputs = command.get("outputs") or []
            if command.get("tool") == "copy-tool":
                for path in inputs:
                    kind = "structured_resources" if path.endswith("/") else "resources"
                    files[kind].append(_apple_build_tool_local_path(path.rstrip("/")))
            elif command.get("tool") == "clang" or (command.get("tool") == "shell" and any([build_dir in path for path in outputs])):
                files["sources"].extend([_apple_build_tool_local_path(path) for path in inputs if _filter_swift_sources([path]) or _filter_objc_sources([path]) or _filter_c_sources([path]) or _filter_cxx_sources([path]) or _filter_assembly_sources([path])])
            elif command.get("tool") == "shell":
                files["headers"].extend([_apple_build_tool_local_path(path) for path in outputs if path.startswith(absolute_root) and _filter_by_extensions([path], _APPLE_GENERATED_HEADER_EXTENSIONS)])
    return {kind: _unique(paths) for kind, paths in files.items()}

def _apple_build_tool_attrs(ctx, attrs):
    files = _apple_build_tool_files(ctx)
    attrs = dict(attrs)
    for kind in ["resources", "structured_resources"]:
        attrs[kind] = (attrs.get(kind) or []) + files[kind]
    attrs["resources"] = attrs["resources"] + files["structured_resources"]
    attrs["private_headers"] = (attrs.get("private_headers") or []) + files["headers"]
    attrs["private_header_dirs"] = _unique((attrs.get("private_header_dirs") or []) + [_parent_dir(path) for path in files["headers"]])
    source_flags = {_package_relative(ctx, path): flags for path, flags in (attrs.get("per_source_clang_flags") or {}).items()}
    for dependency in ctx.get("deps") or []:
        root = dependency.get("generated_files_root")
        if not root:
            continue
        for source in files["sources"]:
            if source.startswith(_parent_dir(root) + "/") and (_filter_c_sources([source]) or _filter_cxx_sources([source]) or _filter_objc_sources([source])):
                language = "cxx" if source.endswith(".mm") or _filter_cxx_sources([source]) else "c"
                flags = (dependency.get("generated_clang_flags") or {}).get(language)
                if flags:
                    source_flags[source] = flags
    attrs["per_source_clang_flags"] = source_flags
    if _filter_cxx_sources(files["sources"]) or any([path.endswith(".mm") for path in files["sources"]]):
        attrs["linkopts"] = _apple_unique_linkopts((attrs.get("linkopts") or []) + ["-lc++"])
    return attrs
