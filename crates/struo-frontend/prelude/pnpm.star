def _pnpm_workspace_closure(edges, member):
    pending = list(edges[member])
    seen = {}
    for index in range(_JS_FOREVER):
        if index >= len(pending):
            break
        path = pending[index]
        if path not in seen:
            seen[path] = True
            pending.extend(edges[path])
    return sorted(seen.keys())

def _pnpm_existing_dependency_owner(ctx):
    manifest = _js_owner_path(ctx, "struo.toml")
    if not host_file_exists(manifest):
        return ""
    owners = [target for target in toml_decode(host_file_read(manifest)).get("target", []) if target.get("kind") == "javascript_dependencies"]
    if len(owners) > 1:
        _diagnostic_fail("pnpm.dependency_owner", "deps", "There is more than one JavaScript dependency resolver in this workspace.", ["Keep one javascript_dependencies target for the pnpm lockfile"])
    if not owners:
        return ""
    attrs = owners[0].get("attrs", {})
    if attrs.get("lockfile", "pnpm-lock.yaml").removeprefix("./") not in ["", "pnpm-lock.yaml"] or attrs.get("resolution", "frozen") != "frozen":
        _diagnostic_fail("pnpm.dependency_owner", "deps", "The authored JavaScript dependency resolver does not use the frozen pnpm lockfile.", ["Set its lockfile to pnpm-lock.yaml and its resolution to frozen"])
    return owners[0]["name"]

def _pnpm_workspace_resolver(ctx):
    for marker in ["turbo.json", "turbo.jsonc", "nx.json"]:
        if host_file_exists(_js_owner_path(ctx, marker)):
            return {"roots": [], "attrs": {"_default_build": False}}
    files = dict(ctx["files"])
    for path in _PNPM_INPUTS:
        absolute = _js_owner_path(ctx, path)
        if path not in files and host_file_exists(absolute):
            files[path] = host_file_read(absolute)
    if "package.json" not in files or "pnpm-workspace.yaml" not in files:
        return {"roots": [], "attrs": {"_default_build": False}}
    ctx = dict(ctx, files = files)
    root = _js_read_manifest(ctx, "")
    if "react-native-builder-bob" in root:
        return {"roots": [], "attrs": {"_default_build": False}}
    config = yaml_decode(files.get("pnpm-workspace.yaml", "{}")) or {}
    patterns = _js_workspace_patterns(ctx, root, "pnpm")
    members = _js_expand_member_globs(ctx, patterns)
    manifests = {member: _js_read_manifest(ctx, member) for member in members}
    manifests[""] = root
    by_name = {}
    for member, manifest in manifests.items():
        name = manifest.get("name")
        if name:
            by_name.setdefault(name, []).append(member)

    targets = []
    locked = "pnpm-lock.yaml" in files
    lock = yaml_decode(files["pnpm-lock.yaml"]) or {} if locked else {}
    importers = _js_pnpm_importers(lock) if str(lock.get("lockfileVersion") or "").split(".")[0] == "9" else {}
    edges = {}
    for member, manifest in manifests.items():
        links = []
        for alias, spec in _js_declared(manifest).items():
            importer = importers.get(member, {})
            ref = importer.get("deps", {}).get(alias, "")
            if importer.get("locked_specifiers", {}).get(alias) == spec and ref.startswith("link:"):
                path = ref.removeprefix("link:")
                if path in manifests:
                    links.append(path)
                continue
            if not spec.startswith("workspace:"):
                continue
            value = spec.removeprefix("workspace:")
            if value.startswith("./") or value.startswith("../"):
                linked = _js_normalize(_js_join(member, value))
                if linked in manifests:
                    links.append(linked)
                continue
            name = _js_split_name(value)[0] if "@" in value[1:] else alias
            candidates = by_name.get(name, [])
            if len(candidates) == 1:
                links.append(candidates[0])
        edges[member] = _unique(links)

    existing_dependency_owner = _pnpm_existing_dependency_owner(ctx) if locked else ""
    dependency_owner = existing_dependency_owner or ctx["label"]["name"] + ".dependencies"
    selected = members + ([""] if config.get("includeWorkspaceRoot") or not patterns or patterns == ["."] else [])
    output_map = ctx["attrs"].get("build_outputs", {})
    build_deps = ctx["attrs"].get("build_deps", {})
    test_builds = ctx["attrs"].get("test_builds", {})
    names = {}
    for member in selected:
        manifest = manifests[member]
        name = manifest.get("name") or member or "root"
        stem = name.replace("@", "_at_").replace("/", "_slash_")
        for script in ["build", "test"]:
            command = (manifest.get("scripts") or {}).get(script)
            if type(command) == "string" and command:
                names[(member, script)] = stem + "__" + script
    if len(_unique(names.values())) != len(names):
        _diagnostic_fail("pnpm.ambiguous_task", "build_outputs", "Workspace scripts produce duplicate target IDs.", ["Give workspace packages distinct names"])
    if locked and names and not existing_dependency_owner:
        targets.append({"name": dependency_owner, "kind": "javascript_dependencies", "attrs": {"lockfile": "pnpm-lock.yaml", "_default_build": False, "_optional_resolution": True}})

    built = []
    tested = []
    excludes = ["**/node_modules/**", "**/.git/**", "**/.struo/**", "**/.env*", "**/.npmrc", "**/.netrc"]
    owned_outputs = []
    for package, outputs in output_map.items():
        candidates = by_name.get(package, [])
        if len(candidates) != 1 or (candidates[0], "build") not in names:
            _diagnostic_fail("pnpm.output_owner", "build_outputs", "No unique build script owns outputs for package `" + package + "`.", ["Key build_outputs by the name of a discovered package that declares build"])
        member = candidates[0]
        for output in outputs:
            parts = output.split("/")
            if any([part in ["", ".", "..", "node_modules", ".git", ".struo", "package.json", "pnpm-workspace.yaml", "pnpm-lock.yaml"] for part in parts]) or any([ch in output for ch in ["\\", ":", "*", "?", "[", "]", "\n", "\t"]]):
                _diagnostic_fail("pnpm.output_path", "build_outputs", "Invalid literal build product path `" + output + "`.", ["Name a file or directory under its package, outside package metadata and dependencies"])
            if (member and not output.startswith(member + "/")) or any([path != member and path and (output == path or output.startswith(path + "/") or path.startswith(output + "/")) for path in manifests if not member or path.startswith(member + "/")]):
                _diagnostic_fail("pnpm.output_path", "build_outputs", "Build product `" + output + "` is outside its package or overlaps another package.", ["Declare a product owned only by package `" + package + "`"])
            if any([output == path or output.startswith(path + "/") or path.startswith(output + "/") for path in owned_outputs]):
                _diagnostic_fail("pnpm.output_overlap", "build_outputs", "Overlapping build product `" + output + "`.", ["Declare disjoint files or directories"])
            owned_outputs.append(output)
            excludes.extend([output, output + "/**"])
    root_reachable = _pnpm_workspace_closure(edges, "")
    for (member, script), name in names.items():
        reachable = _pnpm_workspace_closure(edges, member)
        if member in reachable:
            _diagnostic_fail("pnpm.workspace_cycle", "resolver_inputs", "A workspace dependency cycle reaches `" + name + "`.", ["Break the cycle between workspace packages"])
        if member and member not in root_reachable:
            reachable = _unique(reachable + root_reachable)
        upstream = [names[(path, script)] for path in reachable if (path, script) in names]
        extra_deps = test_builds if script == "test" else build_deps
        upstream.extend(extra_deps.get(manifests[member].get("name"), []))
        sources = [member] + reachable + root_reachable
        source_dirs = [_js_join(path, "**/*") for path in sources if path]
        if not member:
            source_dirs.append("**/*")
        attrs = {
            "script": script,
            "package_dir": member or ".",
            "outputs": output_map.get(manifests[member].get("name"), []) if script == "build" else [],
            "export_products": script == "build",
            "srcs_exclude": excludes,
            "ignore_source_symlinks": True,
            "_default_build": False,
        }
        targets.append({
            "name": name,
            "kind": "pnpm_build" if script == "build" else "pnpm_test",
            "deps": (["./" + _js_member_target(member)] if locked else []) + ["./" + task for task in _unique(upstream)],
            "srcs": _unique(source_dirs + ["package.json", "pnpm-workspace.yaml", "pnpm-lock.yaml"] + ctx["attrs"].get("data", [])),
            "attrs": attrs,
        })
        (built if script == "build" else tested).append(name)
    fallbacks = [{"name": _js_member_target(member), "kind": "javascript_node_modules", "attrs": {"_unavailable_owner": dependency_owner}} for member in _unique([member for member, _ in names.keys()])] if locked else []
    return {"targets": targets, "fallback_targets": fallbacks, "roots": built, "attrs": {"_default_build": bool(built), "_default_test_roots": tested}}

def _pnpm_workspace_impl(ctx):
    return {"label_id": ctx["label"]["id"], "target_kind": "pnpm_workspace"}

def _pnpm_task_impl(ctx, is_test):
    capability = ctx["capability"]
    if is_test and capability not in ["build", "test"]:
        return _javascript_suite_info(ctx, "pnpm", glob(ctx["srcs"], exclude = _javascript_attr(ctx, "srcs_exclude", []), ignore_symlinks = True))
    if capability not in ["build", "test"] and not is_test:
        return {"label_id": ctx["label"]["id"], "target_kind": "pnpm_build"}
    if not is_test and not _javascript_attr(ctx, "outputs", []):
        _diagnostic_fail("pnpm.build_outputs", "outputs", "No graph-owned outputs declared for `" + ctx["label"]["id"] + "`.", ["Declare the package's output paths in `pnpm_workspace` `build_outputs` in struo.toml"])
    if not any([dep.get("javascript_dependency_set") for dep in ctx["deps"]]):
        _diagnostic_fail("pnpm.lockfile_required", "deps", "A pnpm lockfile is required to run `" + ctx["label"]["id"] + "` against graph-owned dependencies.", ["Generate pnpm-lock.yaml with `pnpm install --lockfile-only`"])
    if any([dep["javascript_tools"]["name"] != "pnpm" for dep in ctx["deps"] if dep.get("javascript_dependency_set")]):
        _diagnostic_fail("pnpm.dependency_owner", "deps", "This script needs a graph-owned pnpm dependency layout.", ["Set the JavaScript dependency resolver's lockfile to pnpm-lock.yaml"])
    return _javascript_build_impl(ctx, suite = "pnpm" if is_test else "", target_kind = "pnpm_test" if is_test else "pnpm_build", pnpm_manifest = _js_read_manifest(ctx, ""))

def _pnpm_build_impl(ctx):
    return _pnpm_task_impl(ctx, False)

def _pnpm_test_impl(ctx):
    return _pnpm_task_impl(ctx, True)

_PNPM_EXAMPLES = [example("pnpm-workspace", name = "Locked pnpm workspace scripts", use_when = "Discover and cache package scripts in a pnpm workspace without another task runner.")]
_PNPM_INPUTS = ["package.json", "pnpm-workspace.yaml", "pnpm-lock.yaml"]
_PNPM_SCRIPT_ATTRS = _javascript_build_attrs() + [attr("_default_build", "bool", default = "false", docs = "The workspace owns default build selection.", configurable = False)]
_PNPM_SCRIPT_DEPS = [dep("deps", ["javascript_dependency_set", "javascript_build", "struo_test_info"], "Graph-owned dependency layout and upstream workspace scripts.")]

pnpm_workspace = target_kind(
    docs = "Discovers build and test scripts in a plain pnpm workspace and runs them against graph-owned dependencies.",
    attrs = [
        attr("build_outputs", "map<string, list<string>>", default = "{}", docs = "Workspace-relative build products keyed by package name.", configurable = False),
        attr("build_deps", "map<string, list<string>>", default = "{}", docs = "Additional prerequisites for builds, keyed by package name with generated build target IDs as values.", configurable = False),
        attr("test_builds", "map<string, list<string>>", default = "{}", docs = "Additional prerequisites for tests, keyed by package name with generated build target IDs as values.", configurable = False),
        attr("data", "list<string>", default = "[]", docs = "Extra workspace-relative inputs shared by generated scripts.", configurable = False),
        attr("resolver_inputs", "list<string>", default = _json_encode(_PNPM_INPUTS), docs = "Inputs for workspace and lockfile discovery.", configurable = False),
        attr("_default_build", "bool", default = "false", docs = "Whether native discovery found build scripts.", configurable = False),
        attr("_default_test_roots", "list<string>", default = "[]", docs = "Test scripts discovered in workspace members.", configurable = False),
    ],
    deps = [dep("deps", ["javascript_build"], "Discovered build scripts.")],
    capabilities = [capability("build", [])],
    examples = _PNPM_EXAMPLES,
    resolver = _pnpm_workspace_resolver,
    impl = _pnpm_workspace_impl,
)

pnpm_build = target_kind(
    docs = "Runs a pnpm package build script and caches its declared products.",
    attrs = _PNPM_SCRIPT_ATTRS,
    deps = _PNPM_SCRIPT_DEPS,
    providers = ["javascript_build"],
    capabilities = [capability("build", ["default", "products"])],
    tools = [_JAVASCRIPT_TOOL],
    examples = _PNPM_EXAMPLES,
    impl = _pnpm_build_impl,
)

pnpm_test = target_kind(
    docs = "Runs a pnpm package test script as one graph-owned, cacheable suite.",
    attrs = _PNPM_SCRIPT_ATTRS,
    deps = _PNPM_SCRIPT_DEPS,
    providers = ["struo_test_info"],
    capabilities = [capability("build", []), capability("test", ["default", "test_results", "logs"])],
    tools = [_JAVASCRIPT_TOOL],
    examples = _PNPM_EXAMPLES,
    impl = _pnpm_test_impl,
)

pnpm = native_project(
    target_kind = "pnpm_workspace",
    docs = "Discovers package build and test scripts from pnpm-workspace.yaml.",
    target_name = "pnpm",
    markers = ["pnpm-workspace.yaml"],
    inputs = ["pnpm-lock.yaml"],
    manifests = _PNPM_INPUTS + ["**/package.json", "**/binding.gyp"],
    exclude = _native_project_generated_dirs() + ["node_modules", "bower_components"],
    claimed_by = ["react_native_workspace", "turbo_workspace", "nx_workspace"],
    package_claimed_by = ["javascript_dependencies", "react_native_workspace", "react_native_dependencies", "turbo_workspace", "nx_workspace"],
    on_match = "descend",
)
