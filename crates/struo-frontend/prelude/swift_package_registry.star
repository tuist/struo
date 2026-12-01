def _swiftpm_registry_identity(identity):
    parts = identity.lower().split(".")
    if len(parts) != 2:
        fail("invalid Swift registry package identity `" + identity + "`")
    for part, maximum, punctuation in [(parts[0], 39, "-"), (parts[1], 100, "-_")]:
        if not part or len(part) > maximum or part[0] in punctuation or part[-1] in punctuation:
            fail("invalid Swift registry package identity `" + identity + "`")
        previous = False
        for character in part.elems():
            if character not in "abcdefghijklmnopqrstuvwxyz0123456789" + punctuation or (previous and character in punctuation):
                fail("invalid Swift registry package identity `" + identity + "`")
            previous = character in punctuation
    return parts

def _swiftpm_registry_configuration(configurations):
    result = {"registries": {}, "authentication": {}}
    for config in configurations:
        if type(config) != "dict" or config.get("version") != 1 or type(config.get("registries")) != "dict":
            fail("unsupported Swift registry configuration; expected native registries.json version 1")
        for scope, registry in config["registries"].items():
            if scope != "[default]":
                _swiftpm_registry_identity(scope + ".package")
            if type(registry) != "dict" or type(registry.get("url")) != "string":
                fail("invalid Swift registry URL configuration")
            result["registries"][scope.lower()] = registry
        result["authentication"].update(config.get("authentication") or {})
        for key in ["security", "replaceScmWithRegistry"]:
            if config.get(key) != None:
                result[key] = config[key]
    return result

def _swiftpm_registry_paths(path, environment, home, library):
    xdg = environment.get("XDG_CONFIG_HOME")
    if xdg != None and (not xdg.startswith("/") or any([part in ["", ".", ".."] for part in xdg[1:].split("/")])):
        fail("native Swift package XDG_CONFIG_HOME must be an absolute path")
    dot = (xdg.rstrip("/") + "/swiftpm") if xdg != None else home.rstrip("/") + "/.swiftpm"
    shared = library.rstrip("/") + "/org.swift.swiftpm" if library != None else dot
    modern = shared + "/configuration"
    legacy = shared if shared != dot else dot + "/config"
    local = path.rstrip("/") + "/.swiftpm/configuration"
    local_legacy = path.rstrip("/") + "/.swiftpm/config"
    mirror = environment.get("SWIFTPM_MIRROR_CONFIG", local + "/mirrors.json")
    if not mirror.startswith("/"):
        fail("native Swift package SWIFTPM_MIRROR_CONFIG must be an absolute path")
    candidates = [modern + "/registries.json", local + "/registries.json"]
    security = shared + "/security"
    directories = [legacy, security + "/fingerprints", security + "/signing-entities", security + "/trusted-root-certs"]
    return (modern, legacy, local, local_legacy, mirror, candidates, security, {
        "files": [candidates[0], modern + "/mirrors.json"],
        "directories": directories,
    })

def _swiftpm_registry_configuration_at(path, context):
    environment = context["environment"]
    path = path.rstrip("/")
    root = workspace_root()
    workspace = "/" + "/".join([part for part in root.split("/") if part not in ["", "."]]) if root.startswith("/") else ""
    workspace = workspace.rstrip("/")
    if workspace and (path == workspace or path.startswith(workspace + "/")):
        # Resolve the workspace anchor, not the package or configuration suffix.
        # The confined probe still rejects aliases below that anchor.
        path = host_path_canonicalize(root).rstrip("/") + path[len(workspace):]
    local = path + "/.swiftpm/configuration"
    local_legacy = path + "/.swiftpm/config"
    common_files = [local + "/registries.json", environment.get("SWIFTPM_MIRROR_CONFIG", local + "/mirrors.json"), local_legacy]
    fallback = _swiftpm_registry_paths(path, environment, "\x00home", None)[-1]
    if "XDG_CONFIG_HOME" in environment:
        xdg = environment["XDG_CONFIG_HOME"].rstrip("/")
        fallback = {kind: ["\x00xdg" + entry[len(xdg):] if entry.startswith(xdg + "/") else entry for entry in entries] for kind, entries in fallback.items()}
    observation = _swiftpm_native_observation(context["swift"], environment, {
        "operation": "registry",
        "common_files": common_files,
        "library": _swiftpm_registry_paths(path, environment, "\x00home", "\x00library")[-1],
        "fallback": fallback,
    })
    locations = observation["locations"]
    _swiftpm_validate_locations(locations)
    if locations.get("xdg_config_home") != None:
        environment = dict(environment, XDG_CONFIG_HOME = locations["xdg_config_home"])
    modern, legacy, local, local_legacy, mirror, candidates, security, plan = _swiftpm_registry_paths(path, environment, locations["home"], locations["library"])
    captured = _swiftpm_guard_configuration(observation, plan["files"] + common_files, plan["directories"])
    guards = context["guards"] + captured["guards"]
    legacy_entries = (captured["directories"][legacy] or {}).get("entries") or []
    if any([entry["kind"] == "NSFileTypeSymbolicLink" for entry in legacy_entries]):
        fail("native configuration aliases are unsupported in the legacy migration directory")
    legacy_files = [legacy + "/" + entry["name"] for entry in legacy_entries if entry["kind"] == "NSFileTypeRegular" and not entry["name"].endswith(".lock")]
    fingerprints = (captured["directories"][security + "/fingerprints"] or {}).get("entries") or []
    fingerprint_files = [security + "/fingerprints/" + entry["name"] for entry in fingerprints if entry["name"].endswith(".json")]
    extra = _swiftpm_capture_configuration(context, files = legacy_files + fingerprint_files)
    guards.extend(extra["guards"])
    files = dict(captured["files"], **extra["files"])
    for filename in ["mirrors.json", "registries.json"]:
        destination = modern + "/" + filename
        previous = files.get(legacy + "/" + filename)
        if files.get(destination) == None and previous != None and previous["contents"]:
            files[destination] = previous
    if mirror == local + "/mirrors.json" and files[mirror] == None and files[local_legacy] != None and files[local_legacy]["contents"]:
        files[mirror] = files[local_legacy]
    for candidate in _unique([modern + "/mirrors.json", mirror]):
        if files[candidate] != None:
            configuration = json_decode(files[candidate]["contents"])
            mirrors = configuration.get("object", configuration)
            mirrors = mirrors.get("mirrors", []) if type(mirrors) == "dict" else mirrors
            if mirrors:
                fail("native Swift package mirrors require graph-owned mapping; native manifest rewriting is not permitted")
    result = _swiftpm_registry_configuration([json_decode(files[candidate]["contents"]) for candidate in candidates if files[candidate] != None])
    result["fingerprints"] = {_basename(candidate): files[candidate]["contents"] for candidate in fingerprint_files if files[candidate] != None}
    result["signing_entities"] = [entry["name"] for entry in (captured["directories"][security + "/signing-entities"] or {}).get("entries") or []]
    result["guards"] = guards
    result["native_locations"] = locations
    result["publication_authority"] = False
    return result

def _swiftpm_registry_endpoint(config, identity):
    scope, name = _swiftpm_registry_identity(identity)
    registry = config["registries"].get(scope) or config["registries"].get("[default]")
    if registry == None:
        fail("no Swift registry configured for `" + identity + "`; configure its scope in native .swiftpm/configuration/registries.json")
    url = registry["url"].rstrip("/")
    if not (url.startswith("https://") or url.startswith("http://")) or any([character in url for character in ["?", "#", "@", "\\"]]) or any([ord(character) <= 32 or ord(character) >= 127 for character in url.elems()]):
        fail("Swift registry URL must be an absolute HTTP(S) URL without credentials, queries, fragments or non-ASCII bytes")
    authority = url.split("://", 1)[1].split("/")[0].lower()
    if not authority:
        fail("Swift registry URL has no host")
    if config["authentication"].get(authority):
        fail("Swift registry authentication requires explicit execution-time credential wiring; native credential discovery and keychain authority are not permitted")
    if config.get("replaceScmWithRegistry"):
        fail("native replaceScmWithRegistry requires graph-owned identity lookup, which is not yet supported")
    return url + "/" + scope + "/" + name

def _swiftpm_registry_signing(config, identity, endpoint):
    scope, _ = _swiftpm_registry_identity(identity)
    authority = endpoint.split("://", 1)[1].split("/")[0].lower()
    host = authority[1:authority.find("]")] if authority.startswith("[") else authority.split(":")[0]
    security = config.get("security") or {}
    security = dict(security)
    for group in ["scopeOverrides", "packageOverrides"]:
        overrides = {}
        for key, value in (security.get(group) or {}).items():
            _swiftpm_registry_identity(key + ".package" if group == "scopeOverrides" else key)
            normalized = key.lower()
            if normalized in overrides and overrides[normalized] != value:
                fail("conflicting case-insensitive Swift registry security overrides")
            overrides[normalized] = value
        security[group] = overrides
    result = {"onUnsigned": "warn"}
    for override in [security.get("default") or {}, (security.get("registryOverrides") or {}).get(host) or {}]:
        result.update({key: value for key, value in (override.get("signing") or {}).items() if value != None})
    for override in [(security.get("scopeOverrides") or {}).get(scope) or {}, (security.get("packageOverrides") or {}).get(identity.lower()) or {}]:
        result.update({key: value for key, value in (override.get("signing") or {}).items() if key in ["trustedRootCertificatesPath", "includeDefaultTrustedRootCertificates"] and value != None})
    return result

def _swiftpm_registry_versions(content, endpoint):
    document = json_decode(content)
    releases = document.get("releases") if type(document) == "dict" else None
    if type(releases) != "dict" or any([type(release) != "dict" for release in releases.values()]):
        fail("invalid Swift registry release list")
    candidates = [{"kind": "registry", "location": "", "registry_endpoint": endpoint, "version": version} for version, release in releases.items() if release.get("problem") == None and _swiftpm_parse_version(version) != None]
    return sorted(candidates, key = _swiftpm_solver_candidate_key, reverse = True)

def _swiftpm_registry_response(response, content_type):
    if response.get("version") != 1 or response.get("status") != "found":
        fail("Swift registry metadata observation is not a found response")
    headers = response.get("headers") or {}
    types = headers.get("content-type") or []
    versions = headers.get("content-version") or []
    if not types or types[0].split(";", 1)[0] != content_type:
        fail("invalid Swift registry response content-type")
    if versions != ["1"] and (versions or content_type != "application/zip"):
        fail("unsupported Swift registry response content-version")
    return headers

def _swiftpm_registry_next(headers, endpoint):
    matches = []
    for header in headers.get("link") or []:
        for link in header.split(","):
            fields = [field.strip() for field in link.split(";")]
            if 'rel="next"' not in fields[1:]:
                continue
            if not fields[0].startswith("<") or not fields[0].endswith(">"):
                fail("invalid Swift registry pagination link")
            url = fields[0][1:-1]
            if not url.startswith(endpoint + "?") or any([character in url for character in ["#", "\\", "@"]]):
                fail("Swift registry pagination must retain its package endpoint")
            matches.append(url)
    if len(matches) > 1:
        fail("ambiguous Swift registry pagination links")
    return matches[0] if matches else None

def _swiftpm_registry_release(pin, content, policy, config = {}):
    document = json_decode(content)
    if type(document) != "dict" or (document.get("id") or "").lower() != pin["identity"]:
        fail("Swift registry release identity does not match the selected package")
    if document.get("version") != pin["version"]:
        fail("Swift registry release version does not match the selected version")
    archives = [resource for resource in document.get("resources") or [] if resource.get("name") == "source-archive"]
    if len(archives) != 1 or archives[0].get("type") != "application/zip":
        fail("Swift registry release requires one source-archive ZIP resource")
    archive = archives[0]
    checksum = archive.get("checksum") or ""
    if type(checksum) != "string" or len(checksum) != 64 or any([character not in "0123456789abcdefABCDEF" for character in checksum.elems()]):
        fail("Swift registry source archive requires a SHA-256 checksum")
    fingerprint = (config.get("fingerprints") or {}).get(pin["identity"] + ".json")
    if fingerprint != None:
        stored = json_decode(fingerprint)
        schema = stored.get("version", 1)
        if schema not in [None, 1, 2] or type(stored.get("versionFingerprints")) != "dict":
            fail("unsupported native Swift package fingerprint storage")
        previous = (stored["versionFingerprints"].get(pin["version"]) or {}).get("registry") or {}
        if schema == 2:
            previous = previous.get("sourceCode") or {}
            if previous and previous.get("contentType") != {"sourceCode": {}}:
                fail("invalid native Swift package source archive fingerprint content type")
        if previous and (previous.get("fingerprint") or "").lower() != checksum.lower():
            fail("Swift registry source archive checksum conflicts with its native fingerprint")
    if archive.get("signing") != None:
        fail("Swift registry signature verification is not yet supported; signed archives cannot bypass verification")
    if pin["identity"] + ".json" in (config.get("signing_entities") or []):
        fail("Swift registry native signer history requires signature continuity verification, which is not yet supported")
    if policy.get("onUnsigned") != "warn":
        fail("Swift registry unsigned archive is forbidden or requires an interactive trust decision")
    analysis_warning("Swift registry package `" + pin["identity"] + "@" + pin["version"] + "` is unsigned")
    return dict(pin, checksum = checksum.lower())

def _swiftpm_registry_source(ctx, producer):
    source = _swiftpm_metadata_source(ctx, producer)
    owner = producer[2:] if producer.startswith("./") else producer
    if producer.startswith("./") and ctx["label"]["package"]:
        owner = ctx["label"]["package"] + "/" + owner
    entries = ctx["inputs"][owner][0]["entries"]
    roots = {entry.split("/")[0]: True for entry in entries}
    if len(roots) != 1:
        fail("Swift registry archive must contain one top-level package directory")
    root = list(roots)[0]
    if root + "/Package.swift" not in entries:
        fail("Swift registry archive package directory has no Package.swift")
    return dict(source, path = source["path"] + "/" + root)
