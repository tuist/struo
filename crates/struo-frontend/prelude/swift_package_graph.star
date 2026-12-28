def _swiftpm_xcode_requirement(requirement):
    kind = requirement.get("kind")
    if kind == "exactVersion":
        return {"exact": requirement["version"]}
    if kind in ["branch", "revision"]:
        return {kind: requirement[kind]}
    if kind == "versionRange":
        return {"range": [requirement["minimumVersion"], requirement["maximumVersion"]]}
    if kind in ["upToNextMajorVersion", "upToNextMinorVersion"]:
        lower = requirement["minimumVersion"]
        version = _swiftpm_parse_version(lower)
        if version == None:
            fail("invalid Xcode Swift package minimum version `" + lower + "`")
        major, minor, _ = version["core"]
        upper = [major + 1, 0, 0] if kind == "upToNextMajorVersion" else [major, minor + 1, 0]
        return {"range": [lower, ".".join([str(part) for part in upper])]}
    fail("unsupported Xcode Swift package requirement `" + str(kind) + "`")

def swift_package_xcode_roots(objects, project, project_path = ""):
    references = _xcode_spm_package_refs(objects)
    roots = []
    for reference in project.get("packageReferences") or []:
        package = references.get(reference)
        if package == None:
            fail("Xcode project contains an invalid Swift package reference `" + reference + "`")
        if package["kind"] == "local":
            requirement = {"unversioned": _xcode_join(project_path, package["path"])}
        else:
            requirement = dict(_swiftpm_xcode_requirement(package["requirement"]), location = package["url"])
        roots.append({"identity": package["identity"].lower(), "requirement": requirement})
    return sorted(roots, key = _json_encode)

def swift_package_selected_target_name(identity, name, target_prefix = "SwiftPackage"):
    return _xcode_swift_package_target_id(identity, name, target_prefix) + "_" + content_sha256(_json_encode([identity, name]))[:16]

def _swiftpm_dependency_inventory(ctx, pin):
    if pin.get("root"):
        return _dependency_inventory_record(ctx, "swiftpm.v1")
    source = pin.get("registry_endpoint") or pin.get("location") or pin.get("path") or ""
    origin = _dependency_inventory_url(source) if "://" in source else source
    return _dependency_inventory_record(ctx, "swiftpm.v1", "swift", pin["identity"], pin.get("version") or "",
        source = (pin.get("kind") or "source") + ":" + origin if origin else "",
        revision = pin.get("revision") or "")

def _swiftpm_selected_package_infos(selection, sources, target_prefix):
    if selection.get("status") != "resolved":
        fail("Swift package lowering requires a settled selection")
    packages = []
    for pin in selection["pins"]:
        source = sources.get(_swiftpm_source_key(pin))
        if source == None or (not source["path"] and not source.get("local")) or source["path"].startswith("/"):
            fail("Swift package lowering requires an output-relative source for `" + pin["identity"] + "`")
        names = {target["name"]: (_xcode_swift_package_target_id(pin["package_name"], target["name"], target_prefix) if pin.get("root") else swift_package_selected_target_name(pin["identity"], target["name"], target_prefix)) for target in pin["manifest"].get("targets") or [] if target.get("name")}
        packages.append({"identity": pin["identity"], "path": source["path"], "info": pin["manifest"], "pin": pin, "target_names": names})
    return packages

# Keep whole candidate files so comments and multiline imports parse unchanged.
_swiftpm_testing_filter = {"*.swift": ["XCTest", "Testing"]}

def _swiftpm_source_view(ctx, source):
    producer = source["producer"]
    if producer.startswith("./"):
        package = ctx["label"]["package"]
        producer = (package + "/" if package else "") + producer[2:]
    files = {}
    contents = {}
    root = source["path"].rstrip("/")
    for tree in ctx["inputs"].get(producer) or []:
        if tree.get("kind") not in ["file", "tree"]:
            fail("Swift package source inventory requires an explicit file or tree kind")
        for entry in tree["entries"]:
            output = tree["output"]
            path = output if tree["kind"] == "file" else output.rstrip("/") + "/" + entry
            if path.startswith(root + "/"):
                files[path] = True
                if entry in tree["files"]:
                    contents[path] = tree["files"][entry]
    if not files:
        fail("Swift package source producer `" + producer + "` has no files beneath `" + root + "`")
    return {"files": sorted(files), "contents": contents}

def swift_package_lower_selected_graph(ctx):
    args = ctx["args"]
    selection = args["selection"]
    target_prefix = args.get("target_prefix") or "SwiftPackage"
    packages = _swiftpm_selected_package_infos(selection, args["sources"], target_prefix)
    identity = args["identity"]
    found = False
    for package in packages:
        if package["identity"] == identity:
            source = args["sources"][_swiftpm_source_key(package["pin"])]
            package.update(_swiftpm_source_view(ctx, source))
            package["info"] = _xcode_swift_package_with_conventional_paths(package["path"], package["info"], package["files"])
            package["info"] = _xcode_swift_package_with_implicit_resources(package["path"], "", package["info"], files = package["files"])
            found = True
    if not found:
        fail("Swift package `" + identity + "` is not in the settled selection")
    attrs = args.get("attrs") or {}
    graph = _xcode_local_swift_package_specs(
        {"label": ctx["label"], "attr": attrs}, packages,
        attrs.get("platform") or "macos", attrs.get("minimum_os") or "13.0", attrs.get("sdk_variant") or "simulator",
        configuration = attrs.get("configuration") or "Debug",
        target_prefix = target_prefix,
        lower_identities = [identity], resolved_traits = selection["traits"],
        module_aliases = _swiftpm_module_alias_plan(packages, selection["traits"], attrs.get("platform") or "macos"),
        host_module_aliases = _swiftpm_module_alias_plan(packages, selection["traits"], "macos"),
    )
    for spec in graph["specs"]:
        if spec["kind"] in ["apple_library", "apple_test_bundle", "apple_application", "swift_macro"]:
            for key in ["explicit_modules", "dependency_check", "xcode_developer_dir"]:
                if key in attrs:
                    spec["attrs"][key] = attrs[key]
    return {"targets": _swiftpm_literal_sources(graph["specs"])}

def _swiftpm_literal_sources(specs):
    # Lowered package targets list the files they found; a directory or file
    # named with glob characters must not be read as a pattern.
    for spec in specs:
        if spec.get("srcs"):
            spec["srcs"] = [_glob_literal(source) for source in spec["srcs"]]
    return specs
