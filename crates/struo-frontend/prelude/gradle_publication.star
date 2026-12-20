def _gradle_lock_proposal(ctx, result):
    attrs = ctx["attr"]
    if not attrs.get("lock_proposal"):
        return result
    lockfile = attrs.get("lockfile") or "gradle.lockfile"
    if (attrs.get("lock_mode") or "locked") != "update":
        _diagnostic_fail("gradle_lock_proposal_invalid", "lock_proposal", "Lock proposals require explicit update mode", "Choose update mode and declare any existing native lockfile in srcs")
    preimages = ctx.get("configuration_preimages")
    if preimages == None:
        _diagnostic_fail("gradle_lock_preimages_missing", "lock_proposal", "Lock publication requires original configuration preimages", "Load the owner through the graph loader")
    prefix = ctx["label"]["package"] + "/" if ctx["label"]["package"] else ""
    reads = {path: {"kind": "sha256", "digest": digest} if digest != None else {"kind": "absent"} for path, digest in preimages.items()}
    for path, source in ctx["files"].items():
        reads[prefix + path] = {"kind": "sha256", "digest": content_digest(source, "sha256")}
    if lockfile not in ctx["files"]:
        reads[prefix + lockfile] = {"kind": "absent"}
    configurations = attrs.get("configurations") or sorted(attrs.get("requirements") or {})
    removed = attrs.get("remove_configurations") or []
    if any([name in configurations for name in removed]):
        _diagnostic_fail("gradle_lock_proposal_invalid", "remove_configurations", "A configuration cannot be selected and removed in the same proposal", "Remove only obsolete configurations")
    previous = ctx["files"].get(lockfile)
    existing = _gradle_lock_previous_configurations(previous) if previous != None else {}
    for name in removed:
        if name not in existing:
            _diagnostic_fail("gradle_configuration_missing", "remove_configurations", "No prior lock configuration `" + name + "`", "Choose an existing lock configuration: " + ", ".join(sorted(existing)))
    owner = ctx["label"]["name"]
    publication = {"destination": prefix + lockfile, "reads": [{"path": path, "expected": reads[path]} for path in sorted(reads)], "remove_configurations": removed}
    if attrs.get("verification_additions"):
        path = attrs.get("verification_metadata") or "gradle/verification-metadata.xml"
        original = ctx["files"].get(path)
        reads[prefix + path] = {"kind": "sha256", "digest": content_digest(original, "sha256")} if original != None else {"kind": "absent"}
        publication["reads"] = [{"path": path, "expected": reads[path]} for path in sorted(reads)]
        publication["verification_update"] = {"destination": prefix + path, "source": gradle_verification_metadata_encode(original, attrs["verification_additions"])}
        if original != None:
            publication["verification_update"]["previous"] = original
    if lockfile in ctx["files"]:
        publication["previous"] = ctx["files"][lockfile]
    result["targets"].append({
        "name": owner + ".lock-update",
        "kind": "gradle_lock_update",
        "deps": ["./" + owner + ".configuration." + configuration for configuration in configurations],
        "attrs": publication,
    })
    return result

def _gradle_lock_update_impl(ctx):
    attrs = ctx["attr"]
    updates = {dep["gradle_configuration"]: dep["gradle_selected_coordinates"] for dep in ctx["deps"]}
    updates.update({name: None for name in attrs.get("remove_configurations") or []})
    previous = attrs.get("previous")
    source = gradle_lockfile_encode(previous, updates)
    expected = {"kind": "absent"} if previous == None else {"kind": "sha256", "digest": content_digest(previous, "sha256")}
    if source == None:
        change = {"kind": "delete"}
    else:
        write_path(declare_output("gradle.lockfile"), source)
        change = {"kind": "output", "path": "gradle.lockfile", "digest": content_digest(source, "blake3")}
    proposal = {"reads": attrs["reads"], "directories": [], "updates": [{"destination": attrs["destination"], "expected": expected, "change": change}]}
    verification = attrs.get("verification_update") or {}
    if verification:
        source = verification["source"]
        write_path(declare_output("verification-metadata.xml"), source)
        previous = verification.get("previous")
        proposal["updates"].append({"destination": verification["destination"], "expected": {"kind": "absent"} if previous == None else {"kind": "sha256", "digest": content_digest(previous, "sha256")}, "change": {"kind": "output", "path": "verification-metadata.xml", "digest": content_digest(source, "blake3")}})
    write_path(declare_output("proposal.json"), _json_encode(proposal))
    return {}

gradle_lock_update = target_kind(
    docs = "Explicit native Gradle lock proposal from settled configurations. Builds only stage outputs; apply with struo edit sources.",
    attrs = [
        attr("destination", "string", required = True, configurable = False),
        attr("previous", "string", configurable = False),
        attr("remove_configurations", "list<string>", default = "[]", configurable = False),
        attr("verification_update", "map<string,any>", default = "{}", configurable = False),
        attr("reads", "list<any>", required = True, configurable = False),
    ],
    deps = [dep("deps", ["gradle_classpath"])],
    verbs = [verb("build", ["default"])],
    examples = [example("gradle-lock-update-minimal", name = "Propose a native lock for a platform", use_when = "Stage a guarded native Gradle lockfile from declared, checksum-verified module metadata.")],
    impl = _gradle_lock_update_impl,
)
