def _swiftpm_versioned_manifests(files):
    # A versioned manifest counts next to a package manifest, for a Swift
    # version of at most three numeric components.
    manifests = []
    for path in sorted(files):
        directory, _, name = path.rpartition("/")
        if not name.startswith("Package@swift-") or not name.endswith(".swift"):
            continue
        version = name[len("Package@swift-"):-len(".swift")].split(".")
        if len(version) <= 3 and all([part.isdigit() for part in version]) and (directory + "/" if directory else "") + "Package.swift" in files:
            manifests.append(path)
    return manifests

def _swift_package_workspace_resolver(ctx):
    attrs = ctx["attrs"]
    manifest = _swiftpm_manifest_file(attrs)
    if not ctx["files"].get(manifest):
        fail(ctx["label"]["id"] + ": Swift package manifest `" + manifest + "` is missing; include it in resolver_inputs, or srcs when resolver_inputs is omitted")
    platform = (attrs.get("platform") or "macos") if _apple_execution_os() == "linux" else "macos"
    compiler = _resolve_swiftc(platform, attrs.get("sdk_variant") or "simulator", attrs.get("xcode_developer_dir") or "")
    swift = _swiftpm_swift_executable(attrs.get("swift") or "swift", attrs.get("xcode_developer_dir") or "", compiler["swiftc_path"])
    native_context = _swiftpm_native_context(swift, compiler["env"])
    absolute = _xcode_normalize_path(_swiftpm_absolute_package_path(ctx, attrs.get("package_path") or "."))
    path = _xcode_normalize_path(_xcode_workspace_input_path(absolute))
    prefix = "SwiftPackageGraph_" + content_sha256(ctx["label"]["id"])[:16]
    producer = prefix + "_Manifest"
    lock = ctx["files"].get(_swiftpm_package_file(attrs, "Package.resolved"))
    environment = native_context["environment"]
    lookups = ""
    suffix = "/" + _XCTOOLCHAIN_BIN_REL + "/swift"
    if lock and host_os() == "macos" and not compiler.get("toolchain") and swift.endswith(suffix) and swift + "c" == compiler["swiftc_path"]:
        developer = swift[:-len(suffix)]
        python = developer + "/usr/bin/python3"
        if developer.endswith(".app/Contents/Developer") and environment["SDKROOT"].startswith(developer + "/") and host_which_optional(python):
            environment = dict(environment, DEVELOPER_DIR = developer)
            lookups = host_command(
                [python, "-I", "-S", "-c", _SWIFTPM_XCRUN_LOOKUPS],
                env = dict(environment, xcrun_db = private_path("xcrun_db")),
                read_only_workspace = True, check = False,
            )
    state = {
        "attrs": attrs,
        "path": path,
        "absolute_path": absolute,
        "catalog": prefix,
        "manifest_producer": "./" + producer,
        "selection_name": prefix + "_Selection",
        "swift": swift,
        "toolchain_identity": compiler["identity"],
        "current_tools_version": _swiftpm_compiler_tools_version(compiler),
        "environment": environment,
        "xcrun_lookups": lookups,
        "previous_lock": lock,
        "registry_configuration": _swiftpm_registry_configuration_at(absolute, native_context),
    }
    return {
        "targets": [{"name": producer, "kind": "swift_package_metadata", "attrs": {
            "operation": "manifest", "source": absolute, "source_inputs": sorted([_package_relative(ctx, path) for path in ctx["files"]]),
            "swift": swift, "toolchain_identity": compiler["identity"], "environment": environment, "_xcrun_lookups": lookups,
        }}],
        "roots": ["./" + prefix],
        "owner_srcs": _swiftpm_versioned_manifests(ctx["files"]),
        "attrs": {"_default_test_roots": [prefix]},
        "deferred": [defer_graph(
            key = prefix + "_Start", after = ["./" + producer], implementation = "swift_package_workspace_start",
            promises = {prefix: "swift_package_catalog"}, args = state,
            selectors = {prefix + "_": "./" + prefix},
            read = {"./" + producer: ["manifest.json"]},
        )],
    }

def swift_package_workspace_start(ctx):
    state = dict(ctx["args"])
    info = json_decode(_swiftpm_metadata_contents(ctx, state["manifest_producer"], "manifest.json"))
    native_identity = _basename(state["path"]) or info["name"]
    identity = _basename(state["absolute_path"]).lower()
    candidate = {"path": state["absolute_path"], "root": True, "package_name": native_identity}
    packages = _swiftpm_resolution_accept({identity: [candidate]}, {"kind": "manifest", "identity": identity, "pin": candidate}, _json_encode(info), state["current_tools_version"])
    state.update({
        "roots": [{"identity": identity, "requirement": {"unversioned": candidate["path"]}}],
        "packages": packages,
        "root_identity": identity,
        "tools_version": info["toolsVersion"]["_version"],
        "sources": {_swiftpm_source_key(candidate): {"path": state["path"], "local": True}},
        "pins": _swiftpm_resolved_pins(json_decode(state["previous_lock"])) if state["previous_lock"] != None else [],
        "trust_identity": state["attrs"].get("dependency_trust_identity") or "anonymous-v1",
        "refresh_identity": state["attrs"].get("dependency_refresh_identity") or "initial",
        "cache_only": state["attrs"].get("dependency_cache_only") or False,
        "producers": ctx["after"],
    })
    return {"deferred": [
        defer_graph(key = state["catalog"] + "_Resolve", after = [], implementation = "swift_package_resolution_round", promises = {state["selection_name"]: "swift_package_metadata"}, args = state),
        defer_graph(key = state["catalog"] + "_SelectionReady", after = ["./" + state["selection_name"]], implementation = "swift_package_workspace_selected", promises = {state["catalog"]: "swift_package_catalog"}, args = state, read = {"./" + state["selection_name"]: ["selection.json"]}),
    ]}

def swift_package_workspace_selected(ctx):
    state = dict(ctx["args"])
    state["selection"] = _swiftpm_metadata_contents(ctx, "./" + state["selection_name"], "selection.json")
    selection = json_decode(state["selection"])
    producers = sorted({source["producer"]: True for source in selection["sources"].values() if not source.get("local")})
    return {"deferred": [defer_graph(
        key = state["catalog"] + "_Lower", after = producers,
        implementation = "swift_package_workspace_lower", promises = {state["catalog"]: "swift_package_catalog"},
        read_if_contains = _swiftpm_testing_filter,
        follow_directory_links = True,
        args = state, read = {producer: ["**/*.swift", "*.swift", "**/*.modulemap", "*.modulemap", "**/.xccurrentversion", "**/*.xcdatamodel/contents", "**/Contents.json"] for producer in producers},
    )]}

def _swiftpm_snippet_parse_as_library(source, tools_version):
    if _xcode_version_key(tools_version) < _xcode_version_key("5.5"):
        return False
    multiline_comment = False
    text = host_file_read(_xcode_abs(source), optional = True, capture_errors = True)["value"]
    for raw in (text or "").splitlines():
        line = raw.strip()
        if line.startswith("//"):
            continue
        if line.startswith("/*"):
            multiline_comment = True
        if line.endswith("*/"):
            multiline_comment = False
        if not multiline_comment and line.startswith("@main"):
            return True
    return False

def swift_package_workspace_lower(ctx):
    state = ctx["args"]
    selection = json_decode(state["selection"])
    attrs = state["attrs"]
    packages = _swiftpm_selected_package_infos(selection, selection["sources"], state["catalog"])
    root = None
    for package in packages:
        source = selection["sources"][_swiftpm_source_key(package["pin"])]
        if source.get("local"):
            package["files"] = walk_workspace_files(package["path"])
        else:
            package.update(_swiftpm_source_view(ctx, source))
        package["info"] = _xcode_swift_package_with_conventional_paths(package["path"], package["info"], package["files"])
        package["info"] = _xcode_swift_package_with_implicit_resources(package["path"], "", package["info"], files = package["files"])
        if package["identity"] == state["root_identity"]:
            root = package
    graph = _xcode_local_swift_package_specs(
        {"label": ctx["label"], "attr": attrs}, packages,
        attrs.get("platform") or "macos", attrs.get("minimum_os") or "13.0", attrs.get("sdk_variant") or "simulator",
        target_prefix = state["catalog"],
        root_identities = [state["root_identity"]],
        resolved_traits = selection["traits"],
        module_aliases = _swiftpm_module_alias_plan(packages, selection["traits"], attrs.get("platform") or "macos"),
        host_module_aliases = _swiftpm_module_alias_plan(packages, selection["traits"], "macos"),
    )
    emitted = {spec["name"]: spec for spec in graph["specs"]}
    tools = []
    products = []
    product_names = {product["name"]: True for product in root["info"]["products"]}
    manifest = root["pin"]["manifest"]
    for target in root["info"]["targets"]:
        if target.get("type") != "executable":
            continue
        name = root["target_names"][target["name"]]
        spec = emitted.get(name) or {}
        if spec.get("kind") != "apple_application" or not _filter_swift_sources(spec["srcs"]):
            continue
        tools.append("./" + name)
        if target["name"] in product_names:
            continue
        if target["name"] == manifest["name"] + "PackageTests" and any([
            _swiftpm_test_has_module(root, test, emitted)
            for test in manifest["targets"] if test.get("type") == "test"
        ]):
            continue
        products.append(name)
    for product in root["info"]["products"]:
        if "plugin" in (product.get("type") or {}):
            continue
        targets = graph["products"].get(root["identity"] + "\x1f" + product["name"]) or []
        products.extend(targets if type(targets) == "list" else [targets])
    snippet_prefix = _xcode_join(root["path"], "Snippets") + "/"
    exported_targets = {root["target_names"][name]: True for product in root["info"]["products"] for name in product["targets"]}
    snippet_deps = []
    for spec in graph["specs"]:
        if spec["name"] not in exported_targets or spec["kind"] != "apple_library":
            continue
        resources = spec["attrs"]["resources"]
        basenames = [_basename(source).lower().split(".") for source in spec["srcs"] if not _xcode_path_is_within(source, resources)]
        if not any([len(parts) == 2 and parts[0] == "main" for parts in basenames]):
            snippet_deps.append("./" + spec["name"])
    snippet_names = {target["name"]: True for target in root["info"]["targets"]}
    platform = attrs.get("platform") or "macos"
    snippet_defines = ["SWIFT_PACKAGE", "DEBUG"] + selection["traits"][root["identity"].lower()]
    for source in root["files"]:
        if not source.startswith(snippet_prefix) or not source.endswith(".swift") or not host_file_exists(_xcode_abs(source)):
            continue
        name = _basename(source)[:-6]
        if name in snippet_names:
            fail("Swift package snippet `" + source + "` conflicts with another target named `" + name + "`")
        snippet_names[name] = True
        target = state["catalog"] + "_Snippet_" + _xcode_sanitized_target_name(name) + "_" + content_sha256(name)[:16]
        graph["specs"].append({
            "name": target,
            "kind": "apple_executable",
            "deps": snippet_deps,
            "srcs": [_xcode_target_input_path(ctx, source)],
            "attrs": {
                "product_name": name,
                "platform": platform,
                "minimum_os": _xcode_swift_package_minimum_os(root, platform, attrs.get("minimum_os") or "13.0"),
                "sdk_variant": attrs.get("sdk_variant") or "simulator",
                "defines": snippet_defines,
                "swift_flags": ["-swift-version", _xcode_swift_package_language_mode(root)],
                "swift_parse_as_library": _swiftpm_snippet_parse_as_library(source, state["tools_version"]),
            },
        })
        if name not in product_names:
            products.append(target)
    tests = [root["target_names"][target["name"]] for target in root["info"]["targets"] if target.get("type") == "test"]
    for spec in graph["specs"]:
        if spec["kind"] in ["apple_library", "apple_framework", "apple_application", "apple_executable", "apple_test_bundle", "swift_macro"]:
            for key in ["explicit_modules", "dependency_check", "xcode_developer_dir"]:
                if key in attrs:
                    spec["attrs"][key] = attrs[key]
        if spec["name"] in tests and tools:
            spec["dependencies"] = {"test_tools": tools}
    if attrs.get("coverage_per_test"):
        _apple_coverage_native_specs(graph["specs"])
    return {"targets": _swiftpm_literal_sources(graph["specs"]) + [{"name": state["catalog"], "kind": "swift_package_catalog", "deps": ["./" + name for name in _unique(products)], "attrs": {"_default_test_roots": tests}}]}

def _swiftpm_test_has_module(package, target, emitted):
    if (emitted.get(package["target_names"][target["name"]]) or {}).get("kind") == "apple_test_bundle":
        return True
    # Native SwiftPM also constructs modules from resources or headers without compile sources.
    path, files = package["path"], package["files"]
    target_path = _xcode_swift_package_target_path(target)
    target_root = _xcode_join(path, target_path)
    excluded = target.get("exclude") or []
    tools = _xcode_version_key((package["pin"]["manifest"].get("toolsVersion") or {}).get("_version") or "5.3")
    resources = target.get("resources") or []
    # Since 6.0 SwiftPM adds declarations the directory scan did not handle, including sibling resources.
    if tools >= _xcode_version_key("6.0") and any([resource.get("path") for resource in resources]):
        return True
    declared = [_xcode_join(target_root, resource["path"]) for resource in resources if resource.get("path")]
    for file in _xcode_package_files(target_root, files) + [
        _xcode_join(target_root, resource["path"]) for resource in resources
        if resource.get("path") and "copy" in (resource.get("rule") or {}) and
        _xcode_package_is_directory(_xcode_join(target_root, resource["path"]), files)
    ]:
        if not _xcode_path_is_within(file, [target_root]):
            continue
        parts = file[len(target_root):].split("/")
        if any([part.startswith(".") or part.endswith((".xcodeproj", ".playground", ".xcworkspace")) for part in parts]):
            continue
        if _xcode_swift_package_target_path_is_excluded(path, target_path, excluded, file):
            continue
        if _xcode_path_is_within(file, declared):
            return True
        basename = parts[-1].split(".")
        if len(basename) > 1 and basename[-1] in ["h", "hh", "hpp", "h++", "hp", "hxx", "H", "ipp", "def"]:
            return True
        if tools >= _xcode_version_key("5.3") and len(parts) > 1 and parts[-2].endswith(".lproj"):
            return True
    return False

def _swiftpm_catalog_impl(ctx):
    return {"swift_package_catalog": True, "targets": ctx["deps"]}

swift_package_catalog = target_kind(
    docs = "Settled Swift package products and first-party test discovery. Compilation is provided by its concrete Apple dependencies.",
    attrs = [attr("_default_test_roots", "list<string>", default = "[]", configurable = False)],
    deps = [dep("deps", ["apple_application", "apple_executable", "apple_linkable", "apple_test_bundle", "native_linkable"])],
    providers = ["swift_package_catalog"], verbs = [verb("build", ["default"])],
    examples = [example("swift-package-workspace-native-project", name = "Swift package product catalog", use_when = "Discover products and tests from a native Swift manifest.", platforms = ["macos"], entrypoint = "swift_package_workspace")],
    impl = _swiftpm_catalog_impl,
)
