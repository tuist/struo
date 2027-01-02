def _xcode_package_linked_modules(native):
    specs = None
    provided = {}
    for edge in native["package_edges"]:
        linked = edge.pop("linked_xcframeworks", [])
        source_imports = edge.pop("source_imports", [])
        candidates = {module: True for module in source_imports if module in edge["imports"]}
        if not candidates:
            continue
        if specs == None:
            specs = {spec["name"]: spec for spec in native["targets"]}
        consumer = specs[edge["name"]]
        matched = {}
        for name in linked:
            if "./" + name not in consumer["deps"] or specs[name]["kind"] != "apple_xcframework_import":
                continue
            if name not in provided:
                provided[name] = _xcode_xcframework_provided_modules(specs[name], require_link_input = True)
            for module in provided[name]:
                if module in candidates:
                    matched[module] = True
        if matched:
            edge["provided_modules"] = sorted(matched)

def _xcode_package_workspace_seed(ctx, entry_path, projects, native):
    roots = []
    for project in projects:
        objects = project["objects"]
        root = project["root_project"]
        for edge in swift_package_xcode_roots(objects, root, project["project_dir"]):
            if "unversioned" in edge["requirement"]:
                edge["requirement"]["unversioned"] = _swiftpm_local_package_path(_xcode_abs(edge["requirement"]["unversioned"]))
            roots.append(edge)
    wanted = sorted({product["name"]: True for edge in native["package_edges"] for product in edge["products"] if not product.get("package_identity")})
    if not roots and not wanted:
        return {key: native[key] for key in ["targets", "roots", "attrs"]}
    _xcode_package_linked_modules(native)
    attrs = ctx["attr"]
    compiler = _resolve_swiftc("macos", attrs.get("sdk_variant") or "simulator", attrs.get("xcode_developer_dir") or "")
    swift = _swiftpm_swift_executable(attrs.get("swift") or "swift", attrs.get("xcode_developer_dir") or "", compiler["swiftc_path"])
    native_context = _swiftpm_native_context(swift, compiler["env"])
    current_tools = _swiftpm_compiler_tools_version(compiler)
    bundle = _parent_dir(entry_path) if entry_path.endswith("/project.pbxproj") or entry_path.endswith("/project.xcproj") else entry_path
    lock_path = _xcode_workspace_resolved_path(entry_path) if _xcode_is_workspace(entry_path) else bundle + "/project.xcworkspace/xcshareddata/swiftpm/Package.resolved"
    previous = host_file_read(_xcode_abs(lock_path)) if host_file_exists(_xcode_abs(lock_path)) else None
    catalog = "XcodePackageGraph_" + content_sha256(ctx["label"]["id"])[:16]
    state = {
        "attrs": attrs, "native": native, "catalog": catalog,
        "selection_name": catalog + "_Selection", "roots": sorted(roots, key = _json_encode),
        "swift": swift, "toolchain_identity": compiler["identity"], "environment": native_context["environment"],
        "tools_version": current_tools, "current_tools_version": current_tools,
        "previous_lock": previous, "pins": _swiftpm_resolved_pins(json_decode(previous)) if previous != None else [],
        "trust_identity": attrs.get("dependency_trust_identity") or "anonymous-v1",
        "refresh_identity": attrs.get("dependency_refresh_identity") or "initial",
        "cache_only": attrs.get("dependency_cache_only") or False,
        "registry_configuration": _swiftpm_registry_configuration_at(workspace_root(), native_context),
    }
    pending = {edge["name"]: True for edge in native["package_edges"] if edge["products"] or edge["imports"]}
    early = [spec for spec in native["targets"] if spec["name"] not in pending and not attrs.get("coverage_per_test")]
    early_names = {spec["name"]: True for spec in early}
    state["early_names"] = early_names
    promises = {spec["name"]: spec["kind"] for spec in native["targets"] if spec["name"] not in early_names}
    promises[catalog] = "xcode_package_catalog"
    state["promises"] = promises
    state["build_deps"] = {catalog: ["./" + name for name in native["roots"]]}
    discoveries = []
    targets = list(early)
    wrappers = {}
    for project in projects if wanted else []:
        for ref, path in project["file_paths"].items():
            node = project["objects"][ref]
            if (node.get("explicitFileType") or node.get("lastKnownFileType")) != "wrapper":
                continue
            absolute = _xcode_normalize_path(_xcode_abs(path))
            if host_file_exists(absolute + "/Package.swift"):
                wrappers[absolute] = True
    candidates = {}
    if wrappers:
        # Xcode makes package folders visible to all projects in the workspace.
        for scope in native["package_scopes"].values():
            scope["local_paths"] = sorted({_swiftpm_local_package_path(path): True for path in scope["local_paths"] + wrappers.keys()})
            for path in scope["local_paths"]:
                if host_file_exists(path + "/Package.swift"):
                    candidates[path] = True
        root = host_path_canonicalize(workspace_root()).rstrip("/")
        for path in candidates:
            for source in [path, path + "/Package.swift"]:
                resolved = host_path_canonicalize(source)
                if resolved != root and not resolved.startswith(root + "/"):
                    _diagnostic_fail(
                        "swift_package_path_outside_workspace", "srcs",
                        "Xcode package path `" + resolved + "` is outside the workspace root `" + root + "`",
                        _xcode_common_parent_repair(root, resolved if source == path else _parent_dir(resolved)),
                    )
    for manifest in glob(["**/Package.swift"]) if wanted else []:
        if _xcode_is_excluded_source_path(manifest) or _xcode_is_dependency_tree_path(manifest):
            continue
        candidates[_xcode_abs(_parent_dir(manifest))] = True
    for absolute in sorted(candidates):
        path = _xcode_workspace_input_path(absolute)
        name = catalog + "_Discover_" + content_sha256(path)[:16]
        discoveries.append({"producer": "./" + name, "absolute": absolute, "path": path, "identity": _basename(absolute).lower()})
        targets.append({"name": name, "kind": "swift_package_metadata", "attrs": {
            "operation": "manifest", "discovery": True, "source": absolute, "source_inputs": walk_workspace_files(path),
            "swift": swift, "toolchain_identity": compiler["identity"], "environment": native_context["environment"],
        }})
    state["discoveries"] = discoveries
    state["wanted"] = wanted
    deferred = [defer_graph(
        key = catalog + "_Discover", after = [item["producer"] for item in discoveries], implementation = "xcode_package_workspace_discovered", promises = promises, build_deps = state["build_deps"], args = state,
        selectors = {catalog + "_": "./" + catalog},
        read = {item["producer"]: ["manifest.json"] for item in discoveries},
    )] if discoveries else _xcode_package_workspace_requests(state)
    return {"targets": targets, "roots": ["./" + catalog], "attrs": native["attrs"], "deferred": deferred}

def _xcode_package_workspace_requests(state):
    return [
        defer_graph(key = state["catalog"] + "_Resolve", after = [], implementation = "swift_package_resolution_round", promises = {state["selection_name"]: "swift_package_metadata"}, args = state),
        defer_graph(key = state["catalog"] + "_SelectionReady", after = ["./" + state["selection_name"]], implementation = "xcode_package_workspace_selected", promises = state["promises"], build_deps = state["build_deps"], selectors = {state["catalog"] + "_": "./" + state["catalog"]}, args = state, read = {"./" + state["selection_name"]: ["selection.json"]}),
    ]

def xcode_package_workspace_discovered(ctx):
    state = dict(ctx["args"])
    packages = {}
    sources = {}
    products = {}
    explicit_paths = {}
    discovered = {}
    for item in state["discoveries"]:
        content = _swiftpm_metadata_contents(ctx, item["producer"], "manifest.json")
        if not content.strip():
            analysis_warning("skipping unreadable optional Swift package manifest `" + item["path"] + "/Package.swift`")
            continue
        pin = {"path": item["absolute"]}
        identity = item["identity"]
        candidates = _swiftpm_resolution_accept({identity: [pin]}, {"kind": "manifest", "identity": identity, "pin": pin}, content, state["current_tools_version"])
        discovered[item["absolute"]] = candidates[identity][0]
        info = json_decode(content)
        for dependency in info["dependencies"]:
            for local in dependency.get("fileSystem") or []:
                explicit_paths[_xcode_normalize_path(local["path"])] = True
        for product in info["products"]:
            if product["name"] in state["wanted"]:
                products.setdefault(product["name"], []).append(item)
    for edge in state["native"]["package_edges"]:
        scope = state["native"].get("package_scopes", {}).get(edge.get("scope"), {})
        referenced = {_xcode_normalize_path(path): True for path in scope.get("local_paths", [])}
        for product in edge["products"]:
            name = product["name"]
            if product.get("package_identity") or name not in products:
                continue
            matches = products[name]
            preferred = [item for item in matches if referenced.get(_xcode_normalize_path(item["absolute"]))]
            if not preferred:
                preferred = [item for item in matches if explicit_paths.get(_xcode_normalize_path(item["absolute"]))]
            matches = preferred or matches
            if len(matches) != 1:
                fail("Swift package product `" + name + "` is ambiguous between " + ", ".join(["`" + item["path"] + "`" for item in matches]) + "; set the product's package reference explicitly")
            item = matches[0]
            pin = discovered[item["absolute"]]
            if pin not in packages.get(item["identity"], []):
                packages.setdefault(item["identity"], []).append(pin)
                sources[_swiftpm_source_key(pin)] = {"path": item["path"], "local": True}
                state["roots"].append({"identity": item["identity"], "requirement": {"unversioned": item["absolute"]}})
            product["package_identity"] = item["identity"]
    state.update({"packages": packages, "sources": sources, "producers": ctx["after"]})
    return {"deferred": _xcode_package_workspace_requests(state)}

def xcode_package_workspace_selected(ctx):
    state = dict(ctx["args"])
    state["selection"] = _swiftpm_metadata_contents(ctx, "./" + state["selection_name"], "selection.json")
    selection = json_decode(state["selection"])
    producers = sorted({source["producer"]: True for source in selection["sources"].values() if not source.get("local")})
    return {"deferred": [defer_graph(
        key = state["catalog"] + "_Lower", after = producers,
        implementation = "xcode_package_workspace_lower", promises = state["promises"], build_deps = state["build_deps"], args = state,
        selectors = {state["catalog"] + "_": "./" + state["catalog"]},
        read_if_contains = _swiftpm_testing_filter,
        follow_directory_links = True,
        read = {producer: ["**/*.swift", "*.swift", "**/*.modulemap", "*.modulemap", "**/.xccurrentversion", "**/*.xcdatamodel/contents", "**/Contents.json"] for producer in producers},
    )]}

def _xcode_selected_product_refs(graph, products):
    refs = []
    for product in products:
        identity = product.get("package_identity") or ""
        deps = graph["products"].get(identity + "\x1f" + product["name"]) if identity else graph["products"].get(product["name"])
        if not deps:
            fail("Xcode package product `" + product["name"] + "` is missing or ambiguous in the settled dependency selection")
        refs.extend(["./" + name for name in (deps if type(deps) == "list" else [deps])])
    return _unique(refs)

def xcode_package_workspace_lower(ctx):
    state = ctx["args"]
    selection = json_decode(state["selection"])
    attrs = state["attrs"]
    specs = state["native"]["targets"]
    native = {spec["name"]: spec for spec in specs}
    wrappers = {"./" + edge["name"]: edge["products"] for edge in state["native"]["package_edges"] if native[edge["name"]]["attrs"].get("_xcode_package_wrapper")}
    for scope, settings in state["native"]["package_scopes"].items():
        prefix = state["catalog"] + "_" + scope
        packages = _swiftpm_selected_package_infos(selection, selection["sources"], prefix)
        for package in packages:
            source = selection["sources"][_swiftpm_source_key(package["pin"])]
            if source.get("local"):
                package["files"] = walk_workspace_files(package["path"])
            else:
                package.update(_swiftpm_source_view(ctx, source))
            package["info"] = _xcode_swift_package_with_conventional_paths(package["path"], package["info"], package["files"])
            package["info"] = _xcode_swift_package_with_implicit_resources(package["path"], "", package["info"], files = package["files"])
        graph = _xcode_local_swift_package_specs(
            {"label": ctx["label"], "attr": attrs}, packages,
            settings["platform"], settings["minimum_os"], attrs.get("sdk_variant") or "simulator",
            configuration = attrs.get("configuration") or "Debug", target_prefix = prefix,
            use_declared_minimum_os = True,
            resolved_traits = selection["traits"],
            module_aliases = _swiftpm_module_alias_plan(packages, selection["traits"], settings["platform"]),
            host_module_aliases = _swiftpm_module_alias_plan(packages, selection["traits"], "macos"),
        )
        package_by_ref = {"./" + spec["name"]: spec for spec in graph["specs"]}
        for edge in state["native"]["package_edges"]:
            if edge["scope"] != scope:
                continue
            spec = native[edge["name"]]
            product_refs = _xcode_selected_product_refs(graph, edge["products"])
            spec["deps"] = _unique(spec["deps"] + product_refs)
            if spec["attrs"].get("_xcode_package_wrapper"):
                spec["attrs"]["exported_deps"] = product_refs
            declared_modules = {}
            if spec["kind"] == "apple_framework":
                for ref in product_refs:
                    module = _apple_swift_module_name((package_by_ref.get(ref) or {}).get("attrs", {}).get("module_name") or "")
                    if module and module in (edge.get("public_imports") or []):
                        declared_modules[module] = True
                        fallback = (edge.get("public_name_fallbacks") or {}).get(module)
                        spec["deps"] = [dep for dep in spec["deps"] if dep != fallback]
                        spec["attrs"]["exported_deps"] = _unique((spec["attrs"].get("exported_deps") or []) + [ref])
            provided_modules = edge.get("provided_modules") or []
            # Resolve in the client's scope: two projects use different IDs for
            # the same package. The framework already links its exported closure.
            pending = _xcode_selected_product_refs(graph, [product for dep in spec["deps"] for product in wrappers.get(dep, [])])
            wrapped = {ref: True for ref in pending}
            for index in range(len(package_by_ref)):
                if index == len(pending):
                    break
                for ref in package_by_ref[pending[index]]["attrs"].get("exported_deps") or []:
                    if ref in package_by_ref and ref not in wrapped:
                        wrapped[ref] = True
                        pending.append(ref)
            for module in edge["imports"]:
                if module in declared_modules:
                    continue
                deps = graph["modules"].get(module) or graph["products"].get(module) or []
                refs = ["./" + name for name in (deps if type(deps) == "list" else [deps]) if "./" + name not in wrapped]
                # Keep imports as settlement demand. Only the inferred source
                # dependency can be displaced by the selected linked slice.
                if module in provided_modules:
                    inferred_refs = []
                    for ref in refs:
                        package_spec = package_by_ref.get(ref) or {}
                        if package_spec.get("kind") not in ["apple_library", "apple_framework"] or _apple_swift_module_name(package_spec["attrs"].get("module_name") or "") != module:
                            inferred_refs.append(ref)
                    refs = inferred_refs
                spec["deps"] = _unique(spec["deps"] + refs)
                if spec["kind"] == "apple_framework" and module in (edge.get("public_imports") or []):
                    spec["attrs"]["exported_deps"] = _unique((spec["attrs"].get("exported_deps") or []) + refs)
            if spec["kind"] == "apple_library":
                spec["attrs"]["exported_deps"] = list(spec["deps"])
            if attrs.get("dependency_check") == "error" and spec["kind"] != "apple_resource_bundle":
                spec["attrs"]["_declared_deps"] = list(spec["deps"])
        for spec in graph["specs"]:
            if spec["kind"] in ["apple_library", "apple_framework", "apple_application", "apple_executable", "apple_test_bundle", "swift_macro"]:
                for key in ["explicit_modules", "dependency_check", "xcode_developer_dir"]:
                    if key in attrs:
                        spec["attrs"][key] = attrs[key]
        specs.extend(_swiftpm_literal_sources(graph["specs"]))
    if attrs.get("coverage_per_test"):
        _apple_coverage_native_specs(specs)
    return {"targets": [spec for spec in specs if spec["name"] not in state["early_names"]] + [{"name": state["catalog"], "kind": "xcode_package_catalog", "deps": ["./" + name for name in state["native"]["roots"]], "attrs": state["native"]["attrs"]}]}

def _xcode_package_catalog_impl(ctx):
    return {"xcode_workspace": True, "targets": ctx["deps"]}

xcode_package_catalog = target_kind(
    docs = "Settled Xcode native products whose package dependencies were selected by Struo.",
    attrs = [attr("_default_test_roots", "list<string>", default = "[]", configurable = False)],
    deps = [dep("deps", ["apple_application", "apple_executable", "apple_linkable", "apple_test_bundle", "native_linkable"])],
    providers = ["xcode_workspace"], verbs = [verb("build", ["default"])],
    examples = [example("xcode-package-catalog", name = "Settled Xcode product catalog", use_when = "Build a concrete Apple library through the settled Xcode catalog.", platforms = ["macos"])],
    impl = _xcode_package_catalog_impl,
)
