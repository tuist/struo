def _gradle_metadata_response_impl(ctx):
    attrs = ctx["attr"]
    fetch_response(
        url = attrs["url"],
        destination = declare_output("response"),
        trust_identity = attrs["trust_identity"],
        refresh_identity = attrs["refresh_identity"],
        max_bytes = 4194304,
        allow_not_found = True,
        cache_only = attrs.get("cache_only", False),
        display_name = "Read Maven metadata",
    )
    return {}

def gradle_acquisition_continue(ctx):
    state = ctx["args"]
    selection = state["selection"]
    for producer, records in ctx["inputs"].items():
        request = state["requests"][producer]
        if len(records) != 1 or records[0]["kind"] != "tree":
            _diagnostic_fail("gradle_repository_response_failed", "repositories", "Metadata producer must publish one response tree", "Repair the metadata producer")
        record = records[0]
        response = json_decode(record["files"]["response.json"])
        if response.get("version") != 1 or response.get("status") not in ["found", "not_found"]:
            _diagnostic_fail("gradle_repository_response_failed", "repositories", "Unsupported metadata response", "Use the versioned metadata response capability")
        value = {"status": response["status"]}
        if value["status"] == "found":
            path = record["output"] + "/body"
            source = record["files"]["body"]
            extension = ".module" if request["kind"] == "module" else ".pom"
            if request["kind"] == "pom":
                value["redirect"] = _gradle_pom_redirect(_gradle_pom_xml(source))
            # Redirect hints and module-only origin probes are not consumed models; model selection verifies them before use.
            if request["kind"] == "pom" and not value.get("redirect"):
                verified = _gradle_verify_metadata(selection, request["coordinate"], extension, source)
                if verified.get("error"):
                    _diagnostic_fail(verified["code"], "verification_metadata", verified["error"], "Repair native verification trust before retrying")
            if request["kind"] == "module":
                metadata = json_decode(source)
                component = metadata.get("component") or {}
                if metadata.get("formatVersion") not in ["1.0", "1.1"] or ":".join([component.get("group", ""), component.get("module", ""), component.get("version", "")]) != request["coordinate"]:
                    _diagnostic_fail("gradle_metadata_invalid", "repositories", "Acquired module metadata has an unsupported format or component identity", "Repair the repository metadata")
            value["path"] = path
            selection["files"][path] = source
        state["responses"][request["url"]] = value
    return _gradle_acquisition_round(state)

def _gradle_acquisition_round(state):
    selection = state["selection"]
    attrs = selection["attr"]
    for _ in range(1024):
        resolved = _gradle_selection_resolver(selection)
        if not resolved.get("pending"):
            result = _gradle_aar_targets(selection, resolved)
            return {"targets": result["targets"], "deferred": result["deferred"]}
        targets = {}
        requests = {}
        after = []
        read = {}
        for pending in resolved["pending"]:
            coordinate = pending["coordinate"]
            plan = gradle_repository_descriptor(coordinate, attrs.get("repositories", _GRADLE_DEFAULT_REPOSITORIES), state["responses"], descriptor = pending["descriptor"])
            if plan.get("missing"):
                _diagnostic_fail("gradle_metadata_missing", "repositories", "No native " + pending["descriptor"] + " descriptor for `" + coordinate + "` in eligible repositories", "Publish the exact descriptor or correct the repository policy")
            if plan.get("selected"):
                chosen = plan["selected"]
                field = "module_metadata" if chosen["kind"] == "module" else "pom_metadata"
                attrs.setdefault(field, {})[coordinate] = chosen["path"]
                selection["_gradle_repository_origins"][coordinate] = chosen["artifact_base"]
                continue
            request = dict(plan["request"])
            request["coordinate"] = coordinate
            name = selection["label"]["name"] + ".metadata-" + content_sha256(_json_encode([state["configuration"], request["url"]]))
            producer = (selection["label"]["package"] + "/" if selection["label"]["package"] else "") + name
            requests[producer] = request
            if name in targets:
                continue
            targets[name] = {"name": name, "kind": "gradle_metadata_response", "attrs": {"url": request["url"], "trust_identity": state["trust"], "refresh_identity": attrs["metadata_refresh"], "cache_only": attrs.get("metadata_cache_only", False)}}
            after.append("./" + name)
            read["./" + name] = ["body", "response.json"]
        if not after:
            continue
        state["round"] += 1
        state["requests"] = requests
        promise = selection["label"]["name"] + ".configuration." + state["configuration"]
        return {
            "targets": [targets[name] for name in sorted(targets)],
            "deferred": [defer_graph(
                key = promise + ".round-" + str(state["round"]),
                after = after,
                implementation = "gradle_acquisition_continue",
                promises = {promise: "gradle_classpath"},
                args = state,
                read = read,
                selectors = {promise + ".module-": "./" + promise},
            )],
        }
    _diagnostic_fail("gradle_resolution_limit", "requirements", "Metadata acquisition did not settle within its round budget", "Reduce the selected closure")

def _gradle_acquisition_resolver(ctx):
    attrs = ctx["attr"]
    if not attrs.get("metadata_refresh"):
        _diagnostic_fail("gradle_metadata_refresh_required", "metadata_refresh", "Repository discovery requires an explicit immutable observation generation", "Choose a refresh identity and change it only for an authorized metadata refresh")
    if attrs.get("module_metadata") or attrs.get("pom_metadata"):
        _diagnostic_fail("gradle_metadata_mode_invalid", "metadata_mode", "Repository mode derives metadata and its origin through graph actions", "Remove module_metadata and pom_metadata or use declared mode")
    for repository in attrs.get("repositories", _GRADLE_DEFAULT_REPOSITORIES):
        if "artifact" in _gradle_repository_policy(repository)["metadata_sources"]:
            _diagnostic_fail("gradle_repository_policy_unsupported", "repositories", "Artifact-derived metadata acquisition is not supported", "Use POM or Gradle module metadata sources")
    verification_path = attrs.get("verification_metadata") or "gradle/verification-metadata.xml"
    verification = _gradle_selection_verification(ctx)
    configurations = attrs.get("configurations") or sorted(attrs["requirements"])
    targets = []
    deferred = []
    for configuration in configurations:
        selection = {"label": ctx["label"], "attr": dict(attrs), "files": dict(ctx["files"]), "_gradle_acquiring": True, "_gradle_verification": verification, "_gradle_repository_origins": {}}
        selection["_gradle_declaration_inputs"] = ctx.get("_gradle_declaration_inputs", [])
        selection["_gradle_java_compilation"] = ctx.get("_gradle_java_compilation", False)
        selection["attr"]["configurations"] = [configuration]
        selection["attr"]["module_metadata"] = {}
        selection["attr"]["pom_metadata"] = {}
        result = _gradle_acquisition_round({"selection": selection, "configuration": configuration, "round": 0, "responses": {}, "trust": "gradle-verification-v1:" + content_sha256(ctx["files"].get(verification_path, ""))})
        targets.extend(result.get("targets") or [])
        deferred.extend(result.get("deferred") or [])
    return {"targets": targets, "deferred": deferred, "roots": [ctx["label"]["name"] + ".configuration." + configuration for configuration in configurations]}

gradle_metadata_response = target_kind(
    docs = "One bounded, source-keyed Maven metadata observation used by deferred Gradle dependency resolution.",
    attrs = [
        attr("url", "string", required = True, configurable = False),
        attr("trust_identity", "string", required = True, configurable = False),
        attr("refresh_identity", "string", required = True, configurable = False),
        attr("cache_only", "bool", default = "False", configurable = False),
    ],
    providers = ["gradle_metadata_response"],
    capabilities = [capability("build", ["default"])],
    examples = [example("gradle-metadata-minimal", name = "Acquire a Maven POM observation", use_when = "Inspect the bounded response used by deferred Maven metadata selection.")],
    impl = _gradle_metadata_response_impl,
)
