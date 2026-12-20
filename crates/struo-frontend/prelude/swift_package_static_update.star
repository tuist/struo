def _swiftpm_static_update_resolver(ctx):
    source = ctx["files"].get("Package.swift")
    if source == None:
        fail("static Swift lock updates require Package.swift in srcs")
    info = _swiftpm_static_manifest(source)
    package = ctx["label"]["package"]
    prefix = package + "/" if package else ""
    names = host_read_dir(workspace_root() + "/" + package)
    if host_symlink_target(workspace_root() + "/" + prefix + "Package.swift"):
        fail("static Swift lock updates require a regular root Package.swift")
    if any([name.lower().startswith("package@swift-") or name.lower() == ".swiftpm" for name in names]):
        fail("static Swift lock updates do not support alternate manifests or workspace SwiftPM configuration")
    if host_env("SWIFTPM_MIRROR_CONFIG"):
        fail("static Swift lock proposals require isolated native configuration; SWIFTPM_MIRROR_CONFIG is unsupported")
    home = host_env("HOME")
    xdg = host_env("XDG_CONFIG_HOME")
    shared = ([home.rstrip("/") + "/.swiftpm/configuration", home.rstrip("/") + "/Library/org.swift.swiftpm/configuration"] if home else []) + ([xdg.rstrip("/") + "/swiftpm/configuration"] if xdg else [])
    for directory in shared:
        if host_read_dir(directory):
            fail("static Swift lock proposals require isolated native configuration; shared configuration is unsupported")
    previous = ctx["files"].get("Package.resolved")
    if previous == None and "Package.resolved" in names:
        fail("include Package.resolved in srcs before proposing a static Swift lock update")
    preimages = ctx.get("configuration_preimages")
    if preimages == None or prefix + "struo.toml" not in preimages:
        fail("static Swift lock updates require captured configuration provenance")
    reads = [{"path": prefix + "Package.swift", "expected": {"kind": "sha256", "digest": content_digest(source, "sha256")}}]
    for path, digest in sorted(preimages.items()):
        reads.append({"path": path, "expected": {"kind": "sha256", "digest": digest} if digest != None else {"kind": "absent"}})
    identity = "struo-static-root"
    pin = {"path": workspace_root() + "/" + package, "root": True, "manifest": info}
    state = {
        "static_declarations": True,
        "roots": [{"identity": identity, "requirement": {"unversioned": pin["path"]}}],
        "packages": {identity: [pin]},
        "sources": {},
        "selection_name": ctx["label"]["name"] + "-proposal",
        "tools_version": info["toolsVersion"]["_version"],
        "current_tools_version": "6.4.0",
        "previous_lock": previous,
        "origin_hash": content_digest(source, "sha256"),
        "pins": _swiftpm_resolved_pins(json_decode(previous)) if previous != None else [],
        "trust_identity": "static-swift-declarations-v1",
        "refresh_identity": ctx["attr"].get("dependency_refresh_identity") or "initial",
        "cache_only": ctx["attr"].get("dependency_cache_only") or False,
        "publication": {
            "reads": reads,
            "directories": [{"path": package, "entries": sorted([name for name in names if name != ".struo"]), "exclude": [".struo"]}],
            "destination": prefix + "Package.resolved",
            "expected": {"kind": "sha256", "digest": content_digest(previous, "sha256")} if previous != None else {"kind": "absent"},
        },
    }
    return {"roots": ["./" + state["selection_name"]], "deferred": [defer_graph(
        key = state["selection_name"] + "-start", after = [], implementation = "swift_package_resolution_round",
        promises = {state["selection_name"]: "swift_package_metadata"}, args = state,
    )]}

def _swiftpm_static_update_impl(ctx):
    requirements = declare_output("publication-requirements.json")
    copy_path(ctx["deps"][0]["metadata_root"] + "/publication-requirements.json", requirements)
    if ctx["deps"][0]["has_lock"]:
        copy_path(ctx["deps"][0]["metadata_root"] + "/Package.resolved", declare_output("Package.resolved"))
    return {"artifact_root": ctx["build_dir"], "default_output": requirements}

swift_package_lock_update = target_kind(
    docs = "Propose a native Package.resolved from a bounded static Package.swift grammar, without executing Swift. Every selected source manifest must use the same grammar. Source publication is blocked pending external native-configuration preconditions; publication-requirements.json is not an apply-authorized transaction.",
    attrs = [
        attr("dependency_refresh_identity", "string", default = "initial", configurable = False),
        attr("dependency_cache_only", "bool", default = "false", configurable = False),
    ],
    deps = [dep("deps", ["swift_package_metadata"])],
    providers = ["artifact"], verbs = [verb("build", ["default"])],
    examples = [example("swift-package-static-lock-update", name = "Static Swift native lock candidate", use_when = "Inspect a native lock candidate without executing declarations or authorizing publication.")],
    resolver = _swiftpm_static_update_resolver,
    impl = _swiftpm_static_update_impl,
)
