# Only trusted tool lookups populate the seed. A manifest can modify its own
# copy, so never use the database left behind by a previous evaluation.
_SWIFTPM_XCRUN_LOOKUPS = """
import base64, os, subprocess, sys
for args in (['--sdk', 'macosx', '--show-sdk-path'], ['--sdk', 'macosx', '--show-sdk-platform-path'],
             ['--find', 'vtool'], ['--sdk', 'macosx', '--find', 'xctest'], ['--find', 'metal'], ['--find', 'git']):
    subprocess.run(['/usr/bin/xcrun', *args], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    with open(os.environ['xcrun_db'], 'rb') as f:
        seed = f.read(16385)
    if len(seed) <= 16384:
        sys.stdout.buffer.write(base64.b64encode(seed))
except OSError:
    pass
"""

_SWIFTPM_XCRUN_EXEC = """
import base64, os, sys
try:
    seed = base64.b64decode(sys.argv[1], validate=True)
    with open(os.environ['xcrun_db'], 'xb') as f:
        f.write(seed)
except (ValueError, OSError):
    del os.environ['xcrun_db']
os.execv(sys.argv[2], sys.argv[2:])
"""

def _swiftpm_metadata_impl(ctx):
    attrs = ctx["attr"]
    operation = attrs["operation"]
    if operation == "git_refs":
        output = declare_output("advertisement")
        fetch_response(
            url = _swiftpm_git_advertisement_url(attrs["location"]),
            destination = output,
            trust_identity = attrs["trust_identity"],
            refresh_identity = attrs["refresh_identity"],
            max_bytes = 8 * 1024 * 1024,
            cache_only = attrs.get("cache_only", False),
            identifier = "swiftpm-git-refs",
        )
    elif operation == "source":
        output = declare_output("source")
        git_acquire(url = _swiftpm_git_acquisition_url(attrs["location"]), revision = attrs["revision"], destination = output, submodules = "recursive", cache_only = attrs.get("cache_only", False), identifier = "swiftpm-source")
    elif operation in ["registry_metadata", "registry_archive"]:
        output = declare_output("response")
        fetch_response(
            url = attrs["location"], destination = output,
            trust_identity = attrs["trust_identity"], refresh_identity = attrs["refresh_identity"],
            max_bytes = 512 * 1024 * 1024 if operation == "registry_archive" else 8 * 1024 * 1024,
            cache_only = attrs.get("cache_only", False),
            integrity = {"sha256": attrs["checksum"]} if operation == "registry_archive" else None,
            request_headers = {"accept": "application/vnd.swift.registry.v1+" + ("zip" if operation == "registry_archive" else "json")},
            response_headers = ["content-type", "content-version", "link"],
            identifier = "swiftpm-" + operation,
        )
    elif operation == "registry_extract":
        output = declare_output("source")
        extract_archive(source = attrs["source"], destination = output, format = "zip", identifier = "swiftpm-registry-source")
    elif operation == "source_snapshot":
        root = ctx["label"]["package"] if attrs["source"] == "." else _package_relative(ctx, attrs["source"]).rstrip("/")
        prefix = root + "/" if root and root != "." else ""
        sources = sorted({_package_relative(ctx, path): True for path in attrs.get("source_inputs") or []})
        if not sources or len(sources) > 100000:
            fail("Swift plugin source snapshot requires a bounded explicit file inventory")
        entries = []
        checked = {}
        for source in sources:
            if source.startswith("/") or any([part in ["", ".", ".."] for part in source.split("/")]) or not source.startswith(prefix):
                fail("Swift plugin source snapshot input must stay below its selected root: " + source)
            relative = source[len(prefix):]
            if not relative or any([part in [".git", ".struo", ".build"] for part in relative.split("/")]) or _basename(relative) == "Package.resolved":
                fail("Swift plugin source snapshot cannot include runtime state or native locks: " + source)
            parts = source.split("/")
            for index in range(1, len(parts) + 1):
                ancestor = "/".join(parts[:index])
                if ancestor not in checked:
                    if host_symlink_target(workspace_root() + "/" + ancestor):
                        fail("Swift plugin source snapshot cannot follow symlinks: " + ancestor)
                    checked[ancestor] = True
            mode = host_file_mode(workspace_root() + "/" + source)
            if mode not in [420, 493]:
                fail("Swift plugin source snapshot requires portable 0644 or 0755 file permissions: " + source)
            entries.append(_artifact_entry(source, relative, mode = mode))
        if prefix + "Package.swift" not in sources:
            fail("Swift plugin source snapshot requires the selected Package.swift")
        archive = declare_output("source.tar")
        output = declare_output("source")
        write_archive(entries, archive, format = "tar", inputs = sources, identifier = "swiftpm-source-inventory")
        extract_archive(source = archive, destination = output, format = "tar", identifier = "swiftpm-source-snapshot")
    elif operation in ["tools", "manifest"]:
        source = attrs["source"]
        output = declare_output("tools-version.txt" if operation == "tools" else "manifest.json")
        native_context = _swiftpm_native_context(attrs["swift"], attrs.get("environment") or {})
        native_source = _xcode_normalize_path(source if source.startswith("/") else workspace_root() + "/" + source)
        configuration = _swiftpm_registry_configuration_at(native_source, native_context)
        identity = attrs["toolchain_identity"]
        revision = attrs.get("revision", "")
        pinned = len(revision) in [40, 64] and all([c in "0123456789abcdef" for c in revision.lower().elems()])
        reuse = bool(identity and pinned and not attrs.get("source_inputs") and not attrs.get("discovery"))
        if reuse:
            path = native_source + "/Package.swift"
            reuse = not host_symlink_target(path) and not any([name.lower().startswith("package@swift-") for name in host_read_dir(native_source)])
            if reuse and operation == "manifest":
                manifest = host_file_read(path, optional = True, capture_errors = True, max_bytes = 65536)
                reuse = _swiftpm_literal_manifest(manifest["value"] or "")
        if reuse:
            identity += "\x00" + content_sha256(_json_encode(["swiftpm-metadata-v1", revision, host_os(), host_arch(), configuration]))
        environment = dict(native_context["environment"], SWIFTPM_MODULECACHE_OVERRIDE = private_path("module-cache"), CLANG_MODULE_CACHE_PATH = private_path("module-cache"))
        argv = [attrs["swift"], "package", "--package-path", native_source, "--disable-automatic-resolution", "--disable-sandbox", "--disable-scm-to-registry-transformation", "--disable-keychain", "--netrc", "--netrc-file", private_empty_file(), "--manifest-cache", "none", "tools-version" if operation == "tools" else "dump-package"]
        if operation == "manifest" and attrs.get("_xcrun_lookups"):
            environment["xcrun_db"] = private_path("xcrun_db")
            python = environment["DEVELOPER_DIR"] + "/usr/bin/python3"
            argv = [python, "-I", "-S", "-c", _SWIFTPM_XCRUN_EXEC, attrs["_xcrun_lookups"]] + argv
        run_action(
            # The enclosing Struo sandbox applies to both compilation and evaluation; macOS refuses nested sandbox_apply.
            argv = argv,
            inputs = attrs.get("source_inputs") or [source],
            outputs = [output],
            stdout = output,
            env = environment,
            toolchain_identity = identity,
            requires_toolchain = _apple_requires_text(argv, environment),
            sandbox = "read-only-workspace",
            cacheable = reuse,
            network = "deny",
            success_exit_codes = [0, 1] if attrs.get("discovery") else [0],
            identifier = "swiftpm-" + operation,
            **({"timeout_ms": 60000} if attrs.get("speculative") else {})
        )
    else:
        selection = json_decode(attrs["selection"])
        output = declare_output("selection.json")
        write_path(output, _json_encode(selection))
        lock = selection["lock"]
        if lock["state"] == "file":
            write_path(declare_output("Package.resolved"), lock["contents"])
        if selection.get("publication"):
            publication = selection["publication"]
            write_path(declare_output("publication-requirements.json"), _json_encode({
                "status": "blocked",
                "reason": "External native configuration and environment require apply-time read-only preconditions",
                "workspace_guards": publication,
                "proposed_lock": {"state": lock["state"], "digest": content_digest(lock["contents"], "blake3")} if lock["state"] == "file" else {"state": "absent"},
            }) + "\n")
    return {"label_id": ctx["label"]["id"], "metadata": output, "metadata_root": ctx["build_dir"], "has_lock": operation == "selection" and selection["lock"]["state"] == "file"}

swift_package_metadata = target_kind(
    docs = "Swift package resolver metadata action. Lists Git references without selecting versions, snapshots explicit source files, evaluates a manifest from explicit sources, or writes an immutable settled selection and native lock proposal. Does not publish source-file updates.",
    attrs = [
        attr("operation", "string", required = True, allowed_values = ["git_refs", "source", "registry_metadata", "registry_archive", "registry_extract", "source_snapshot", "tools", "manifest", "selection"], configurable = False),
        attr("_xcrun_lookups", "string", default = "", configurable = False),
        attr("location", "string", default = "", configurable = False),
        attr("revision", "string", default = "", configurable = False),
        attr("checksum", "string", default = "", configurable = False),
        attr("trust_identity", "string", default = "", configurable = False),
        attr("refresh_identity", "string", default = "", configurable = False),
        attr("cache_only", "bool", default = "false", configurable = False),
        attr("source", "string", default = "", configurable = False),
        attr("source_inputs", "list<string>", default = "[]", configurable = False),
        attr("discovery", "bool", default = "false", docs = "Permit an unreadable optional discovery manifest to produce no package metadata. Referenced manifests remain required.", configurable = False),
        attr("speculative", "bool", default = "false", docs = "Limit an optional manifest evaluation to one minute before serial resolution retries required work.", configurable = False),
        attr("swift", "string", default = "swift", configurable = False),
        attr("toolchain_identity", "string", default = "", configurable = False),
        attr("environment", "map<string,string>", default = "{}", configurable = False),
        attr("selection", "string", default = "{}", configurable = False),
    ],
    deps = [dep("deps", ["swift_package_metadata"], "Metadata and explicit source producers retained for availability and invalidation.")],
    providers = ["swift_package_metadata"],
    verbs = [verb("build", ["default"])],
    examples = [example("swift-package-metadata-selection", name = "Settled Swift package selection", use_when = "Materialize an immutable selection without changing a source lockfile.")],
    impl = _swiftpm_metadata_impl,
)

def _swiftpm_metadata_contents(ctx, producer, filename):
    if producer.startswith("./"):
        package = ctx["label"]["package"]
        producer = (package + "/" if package else "") + producer[2:]
    matches = [tree["files"][filename] for tree in ctx["inputs"].get(producer) or [] if filename in tree["files"]]
    if len(matches) != 1:
        fail("Swift package metadata producer `" + producer + "` must provide exactly one `" + filename + "`")
    return matches[0]

def _swiftpm_metadata_source(ctx, producer):
    relative = producer
    if producer.startswith("./"):
        package = ctx["label"]["package"]
        producer = (package + "/" if package else "") + producer[2:]
    trees = ctx["inputs"].get(producer) or []
    if len(trees) != 1 or trees[0].get("kind") != "tree":
        fail("Swift package acquisition must provide exactly one source tree")
    return {"producer": relative, "path": trees[0]["output"]}

def _swiftpm_metadata_location(request):
    locations = sorted({edge["requirement"]["location"]: True for edge in request["requirements"] if edge["requirement"].get("location")})
    if not locations or len({_swiftpm_canonical_location(location): True for location in locations}) != 1:
        fail("Swift package metadata acquisition requires a single source location")
    return locations[0]

def _swiftpm_source_key(pin):
    identity = {key: value for key, value in pin.items() if key not in ["identity", "manifest", "dependencies"]}
    if identity.get("path"):
        identity["path"] = _xcode_normalize_path(identity["path"]) or "."
    return content_sha256(_json_encode(identity))

def _swiftpm_selection_path(path):
    if not path.startswith("/"):
        return path
    relative = _xcode_workspace_relative(_xcode_normalize_path(path))
    return path if relative.startswith("/") else relative or "."

def _swiftpm_portable_selection(solution, sources):
    selected = {pin["identity"]: True for pin in solution["pins"]}
    selected_sources = {}
    pins = []
    for pin in solution["pins"]:
        source = sources.get(_swiftpm_source_key(pin))
        if pin.get("path"):
            pin = dict(pin, path = _swiftpm_selection_path(pin["path"]))
        manifest = pin.get("manifest")
        if manifest:
            kind = manifest.get("packageKind") or {}
            for field in ["root", "fileSystem"]:
                if kind.get(field):
                    manifest = dict(manifest, packageKind = dict(kind, **{field: [_swiftpm_selection_path(path) for path in kind[field]]}))
            if manifest.get("dependencies"):
                dependencies = []
                for dependency in manifest["dependencies"]:
                    if dependency.get("fileSystem"):
                        dependency = dict(dependency, fileSystem = [dict(entry, path = _swiftpm_selection_path(entry["path"])) for entry in dependency["fileSystem"]])
                    elif dependency.get("sourceControl"):
                        entries = []
                        for entry in dependency["sourceControl"]:
                            location = entry.get("location") or {}
                            if location.get("local") and entry["identity"].lower() not in selected:
                                entry = dict(entry, location = dict(location, local = [_swiftpm_selection_path(path) for path in location["local"]]))
                            entries.append(entry)
                        dependency = dict(dependency, sourceControl = entries)
                    dependencies.append(dependency)
                manifest = dict(manifest, dependencies = dependencies)
            pin = dict(pin, manifest = manifest)
        if source != None:
            selected_sources[_swiftpm_source_key(pin)] = source
        pins.append(pin)
    return dict(solution, pins = pins, sources = selected_sources)

def _swiftpm_resolution_accept(packages, request, content, tools_version):
    packages = dict(packages)
    identity = request["identity"]
    if request["kind"] == "versions":
        requirements = [edge["requirement"] for edge in request["requirements"]]
        packages[identity] = _swiftpm_git_candidates(content, _swiftpm_metadata_location(request), tools_version, requirements)
    elif request["kind"] in ["tools", "manifest"]:
        pin = request["pin"]
        manifest = json_decode(content) if request["kind"] == "manifest" else {"toolsVersion": {"_version": content.strip()}}
        if request["kind"] == "manifest":
            if type(manifest) != "dict" or type(manifest.get("name")) != "string" or not manifest["name"]:
                fail("invalid Swift package manifest identity")
            for field in ["dependencies", "products", "targets"]:
                if type(manifest.get(field)) != "list" or any([type(item) != "dict" for item in manifest[field]]):
                    fail("invalid Swift package manifest `" + field + "` collection")
            for dependency in manifest["dependencies"]:
                kinds = [kind for kind in ["sourceControl", "fileSystem", "registry"] if kind in dependency]
                if len(kinds) != 1 or len(dependency) != 1:
                    fail("invalid Swift package manifest dependency variant")
                kind = kinds[0]
                entries = dependency[kind]
                if type(entries) != "list" or len(entries) != 1 or type(entries[0]) != "dict":
                    fail("invalid Swift package manifest dependency entry")
                entry = entries[0]
                if type(entry.get("identity")) != "string" or not entry["identity"]:
                    fail("invalid Swift package manifest dependency identity")
                if kind == "fileSystem":
                    if type(entry.get("path")) != "string" or not entry["path"]:
                        fail("invalid Swift package manifest dependency path")
                    continue
                if kind == "sourceControl" and not _swiftpm_manifest_location(entry):
                    fail("invalid Swift package manifest dependency location")
                requirement = entry.get("requirement")
                if type(requirement) != "dict" or len(requirement) != 1:
                    fail("invalid Swift package manifest dependency requirement")
                for constraint, values in requirement.items():
                    if constraint not in ["exact", "range", "branch", "revision"] or type(values) != "list" or len(values) != 1:
                        fail("invalid Swift package manifest dependency constraint")
                    if constraint == "range" and type(values[0]) != "dict":
                        fail("invalid Swift package manifest dependency range")
                    bounds = [values[0].get("lowerBound"), values[0].get("upperBound")] if constraint == "range" else [values[0]]
                    if any([type(value) != "string" or not value for value in bounds]) or (constraint in ["exact", "range"] and any([_swiftpm_parse_version(value) == None for value in bounds])):
                        fail("invalid Swift package manifest dependency constraint value")
        if "toolsVersion" in manifest and (type(manifest["toolsVersion"]) != "dict" or type(manifest["toolsVersion"].get("_version")) != "string"):
            fail("invalid Swift package manifest tools version")
        candidates = packages[identity]
        if not any([candidate == pin for candidate in candidates]):
            fail("Swift package manifest metadata does not match a requested candidate")
        declared = (manifest.get("toolsVersion") or {}).get("_version")
        required_tools = _swiftpm_parse_version(declared) if declared else None
        current_tools = _swiftpm_parse_version(tools_version)
        if "toolsVersion" in manifest and (required_tools == None or current_tools == None):
            fail("invalid Swift package manifest tools version")
        accepted = dict(pin, available = False) if required_tools != None and required_tools["core"] > current_tools["core"] else (dict(pin, manifest = manifest) if request["kind"] == "manifest" else pin)
        packages[identity] = [accepted if candidate == pin else candidate for candidate in candidates]
    else:
        fail("unknown Swift package metadata request `" + request["kind"] + "`")
    return packages

def swift_package_resolution_fallback(ctx):
    state = dict(ctx["args"], responses = [], serial = True)
    return swift_package_resolution_round(dict(ctx, args = state))

def swift_package_resolution_round(ctx):
    state = dict(ctx["args"])
    packages = dict(state.get("packages") or {})
    sources = dict(state.get("sources") or {})
    archives = dict(state.get("archives") or {})
    pages = dict(state.get("registry_pages") or {})
    pending = []
    checked_tools = dict(state.get("checked_tools") or {})
    unvisited = {}
    manifest_producers = dict(state.get("manifest_producers") or {})
    producers = sorted({producer: True for producer in (state.get("producers") or []) + ctx["after"]})
    for response in state.get("responses") or []:
        request = response["request"]
        if request["kind"] == "source":
            sources[_swiftpm_source_key(request["pin"])] = _swiftpm_registry_source(ctx, response["producer"]) if request["pin"].get("kind") == "registry" else _swiftpm_metadata_source(ctx, response["producer"])
            if state.get("static_declarations"):
                producer = response["producer"]
                if producer.startswith("./"):
                    producer = (ctx["label"]["package"] + "/" if ctx["label"]["package"] else "") + producer[2:]
                entries = ctx["inputs"][producer][0]["entries"]
                if any([entry.lower().startswith("package@swift-") or entry.lower() == ".swiftpm" or entry.lower().startswith(".swiftpm/") for entry in entries]):
                    fail("static Swift lock updates do not support alternate manifests or package configuration")
                source = sources[_swiftpm_source_key(request["pin"])]["path"]
                if host_symlink_target(workspace_root() + "/" + source + "/Package.swift"):
                    fail("static Swift lock updates require a regular selected Package.swift")
                manifest = _swiftpm_metadata_contents(ctx, response["producer"], "Package.swift")
                info = _swiftpm_static_manifest(manifest)
                packages = _swiftpm_resolution_accept(packages, dict(request, kind = "manifest"), _json_encode(info), state["current_tools_version"])
            continue
        if request["kind"] in ["registry_versions", "registry_release", "registry_archive"]:
            status = json_decode(_swiftpm_metadata_contents(ctx, response["producer"], "response.json"))
            headers = _swiftpm_registry_response(status, "application/zip" if request["kind"] == "registry_archive" else "application/json")
            if request["kind"] == "registry_archive":
                owner = response["producer"]
                if owner.startswith("./"):
                    owner = (ctx["label"]["package"] + "/" if ctx["label"]["package"] else "") + owner[2:]
                tree = ctx["inputs"][owner][0]
                archives[_swiftpm_source_key(request["pin"])] = {"producer": response["producer"], "path": tree["output"] + "/body"}
                continue
            content = _swiftpm_metadata_contents(ctx, response["producer"], "body")
            identity = request["identity"]
            if request["kind"] == "registry_release":
                policy = _swiftpm_registry_signing(state["registry_configuration"], identity, request["pin"]["registry_endpoint"])
                selected = _swiftpm_registry_release(dict(request["pin"], identity = identity), content, policy, state["registry_configuration"])
                selected.pop("identity")
                packages[identity] = [selected if pin == request["pin"] else pin for pin in packages[identity]]
            else:
                candidates = pages.get(identity, []) + _swiftpm_registry_versions(content, request["endpoint"])
                next_page = _swiftpm_registry_next(headers, request["endpoint"])
                seen = request.get("seen") or [request["endpoint"]]
                if next_page:
                    if next_page in seen or len(seen) >= 256:
                        fail("Swift registry pagination cycle or page limit")
                    pages[identity] = candidates
                    pending.append(dict(request, url = next_page, seen = seen + [next_page]))
                else:
                    versions = {}
                    for pin in candidates:
                        if pin["version"] in versions:
                            fail("Swift registry pagination repeats a release version")
                        versions[pin["version"]] = pin
                    packages[identity] = [versions[version] for version in sorted(versions)]
            continue
        filename = {"versions": "body", "tools": "tools-version.txt", "manifest": "manifest.json"}[request["kind"]]
        content = _swiftpm_metadata_contents(ctx, response["producer"], filename)
        if request["kind"] == "versions":
            status = json_decode(_swiftpm_metadata_contents(ctx, response["producer"], "response.json"))
            if status != {"version": 1, "status": "found"}:
                fail("Swift package Git advertisement observation is not a found response")
            content = _swiftpm_git_observed_refs(content)
            if state.get("static_declarations") and any(["@swift-" in line.split("\t")[-1] for line in content.split("\n")]):
                fail("static Swift lock proposals do not support toolchain-specific Git tags")
        packages = _swiftpm_resolution_accept(packages, request, content, state.get("current_tools_version") or state["tools_version"])
        if request["kind"] == "tools":
            checked_tools[_swiftpm_source_key(request["pin"])] = True
        elif request["kind"] == "manifest" and len(state["responses"]) > 1:
            unvisited[request["identity"]] = request["pin"]
    solution = {"status": "metadata", "requests": pending} if pending else _swiftpm_resolve_versions(
        state["roots"], packages, pins = state.get("pins") or [],
        batch_locked = None if state.get("serial") else ("all" if state.get("root_identity") else "exact"),
        unvisited = unvisited,
    )
    if solution["status"] == "resolved":
        lock_pins = [dict(pin, package_name = pin["manifest"]["name"]) for pin in solution["pins"]] if state.get("static_declarations") else solution["pins"]
        lock = _swiftpm_lock_update(lock_pins, previous = state.get("previous_lock"), tools_version = state["tools_version"], origin_hash = state.get("origin_hash"), mirrors = state.get("mirrors") or {})
        selection = _swiftpm_portable_selection(solution, sources)
        return {"targets": [{
            "name": state["selection_name"],
            "kind": "swift_package_metadata",
            "deps": producers,
            "attrs": {"operation": "selection", "selection": _json_encode(dict(selection, lock = lock, **({"publication": state["publication"]} if state.get("publication") else {})))},
        }]}
    if solution["status"] != "metadata":
        fail("Swift package resolution " + solution["status"] + ": " + _json_encode(solution))
    # Carry only manifests a serial solve has visited. Unused probes can exhaust
    # the argument budget before the solver reaches their replacement versions.
    for response in state.get("responses") or []:
        request = response["request"]
        identity = request["identity"]
        if identity in unvisited:
            key = _swiftpm_source_key(request["pin"])
            manifest_producers[key] = response["producer"]
            packages[identity] = [
                request["pin"] if "manifest" in candidate and _swiftpm_source_key(candidate) == key else candidate
                for candidate in packages[identity]
            ]
    targets = []
    responses = []
    read = {}
    for request in solution["requests"]:
        attrs = {}
        deps = []
        registry = request["kind"] == "registry_versions" or (request["kind"] == "versions" and any([edge["requirement"].get("kind") == "registry" for edge in _swiftpm_solver_requirements(request["requirements"])]))
        if registry:
            endpoint = request.get("endpoint") or _swiftpm_registry_endpoint(state.get("registry_configuration") or {"registries": {}, "authentication": {}}, request["identity"])
            request = dict(request, kind = "registry_versions", endpoint = endpoint, url = request.get("url") or endpoint)
            attrs = {"operation": "registry_metadata", "location": request["url"]}
            filenames = ["body", "response.json"]
        elif request["kind"] == "versions":
            local = sorted({_xcode_normalize_path(edge["requirement"]["unversioned"]) or ".": True for edge in _swiftpm_solver_requirements(request["requirements"]) if "unversioned" in edge["requirement"]})
            if local:
                candidates = []
                for path in local:
                    relative = "" if path == workspace_root().rstrip("/") else _xcode_normalize_path(_xcode_workspace_relative(path))
                    if relative.startswith("/") or relative == ".." or relative.startswith("../"):
                        _diagnostic_fail("swift_package_path_outside_workspace", "srcs", "Swift package `" + request["identity"] + "` has a local dependency outside the workspace root", _xcode_common_parent_repair(workspace_root().rstrip("/"), path))
                    candidate = {"path": path}
                    candidates.append(candidate)
                    sources[_swiftpm_source_key(candidate)] = {"path": relative, "local": True}
                packages[request["identity"]] = candidates
                continue
            attrs = {"operation": "git_refs", "location": _swiftpm_metadata_location(request), "trust_identity": state["trust_identity"], "refresh_identity": state["refresh_identity"], "cache_only": state.get("cache_only", False)}
            filenames = ["body", "response.json"]
        else:
            source_key = _swiftpm_source_key(request["pin"])
            source = sources.get(source_key)
            if source_key in manifest_producers:
                producer = manifest_producers.pop(source_key)
                responses.append({"producer": producer, "request": request})
                read[producer] = ["manifest.json"]
                continue
            pin = request["pin"]
            if pin.get("kind") == "registry" and not pin.get("checksum"):
                request = dict(request, kind = "registry_release")
                attrs = {"operation": "registry_metadata", "location": pin["registry_endpoint"] + "/" + pin["version"]}
                filenames = ["body", "response.json"]
            elif source == None and pin.get("kind") == "registry":
                archive = archives.get(source_key)
                if archive:
                    attrs = {"operation": "registry_extract", "source": archive["path"]}
                    deps = [archive["producer"]]
                    request = dict(request, kind = "source")
                    filenames = []
                else:
                    request = dict(request, kind = "registry_archive")
                    attrs = {"operation": "registry_archive", "location": pin["registry_endpoint"] + "/" + pin["version"] + ".zip", "checksum": pin["checksum"]}
                    filenames = ["response.json"]
            elif source == None:
                pin = request["pin"]
                if pin.get("kind") not in ["localSourceControl", "remoteSourceControl"] or not pin.get("revision"):
                    fail("Swift package automatic acquisition requires an immutable source-control pin")
                attrs = {"operation": "source", "location": pin["location"], "revision": pin["revision"], "cache_only": state.get("cache_only", False)}
                request = dict(request, kind = "source")
                filenames = ["Package.swift"] if state.get("static_declarations") else []
            else:
                operation = "manifest" if checked_tools.get(source_key) else "tools"
                if operation == "tools":
                    request = dict(request, kind = "tools")
                attrs = {"operation": operation, "source": source["path"] or ".", "swift": state["swift"], "toolchain_identity": state["toolchain_identity"], "environment": state.get("environment") or {}}
                if operation == "manifest" and solution.get("speculative"):
                    attrs["speculative"] = True
                if source.get("local"):
                    attrs["source_inputs"] = walk_workspace_files(source["path"])
                else:
                    deps = [source["producer"]]
                    # The compiler identity does not cover a custom Swift evaluator.
                    if pin.get("kind") == "remoteSourceControl" and (state.get("attrs", {}).get("swift") or "swift") == "swift":
                        attrs["revision"] = pin["revision"]
                if operation == "manifest" and state.get("xcrun_lookups"):
                    attrs["_xcrun_lookups"] = state["xcrun_lookups"]
                filenames = ["manifest.json" if operation == "manifest" else "tools-version.txt"]
        if attrs["operation"] in ["registry_metadata", "registry_archive"]:
            attrs.update({"trust_identity": content_sha256(_json_encode([state["trust_identity"], state["registry_configuration"]])), "refresh_identity": state["refresh_identity"] if request["kind"] == "registry_versions" else "immutable-version-v1", "cache_only": state.get("cache_only", False)})
        identity_attrs = {key: value for key, value in attrs.items() if key != "cache_only"}
        identity = identity_attrs if attrs["operation"] == "source" else {"selection": state["selection_name"], "request": request, "attrs": identity_attrs, "deps": deps}
        name = "SwiftPackageMetadata_" + content_sha256(_json_encode(identity))
        targets.append({"name": name, "kind": "swift_package_metadata", "deps": deps, "attrs": attrs})
        responses.append({"producer": "./" + name, "request": request})
        read["./" + name] = filenames
    if manifest_producers or "manifest_producers" in state:
        state["manifest_producers"] = manifest_producers
    state.update({"packages": packages, "sources": sources, "archives": archives, "registry_pages": pages, "checked_tools": checked_tools, "responses": responses, "producers": producers, "round": state.get("round", 0) + 1})
    continuation = {
        "key": state["selection_name"] + "_round_" + str(state["round"]),
        "after": [response["producer"] for response in responses],
        "implementation": "swift_package_resolution_round",
        "promises": {state["selection_name"]: "swift_package_metadata"},
        "args": state,
        "read": read,
    }
    if solution.get("speculative"):
        continuation["fallback"] = "swift_package_resolution_fallback"
    return {"targets": targets, "deferred": [continuation]}
