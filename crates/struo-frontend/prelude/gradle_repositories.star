def _gradle_repository_uri(value, package, path):
    if type(value) == "dict" and value.get("_gradle_value") == "uri":
        return value["value"]
    if type(value) != "string" or not value or "\x00" in value:
        _gradle_dsl_fail(path, "Repository URLs require nonempty evaluated strings")
    if value.startswith("https://"):
        return value
    relative = _gradle_settings_directory(value, path)
    root = workspace_root().replace("\\", "/")
    if root.startswith("//"):
        _gradle_dsl_fail(path, "UNC repository roots are not implemented")
    parts = (root.rstrip("/") + ("/" + package if package else "") + ("/" + relative if relative else "")).split("/")
    encoded = "/".join([part if index == 0 and len(part) == 2 and part[1:] == ":" else form_urlencode([["p", part]]).removeprefix("p=").replace("+", "%20") for index, part in enumerate(parts)])
    return "file://" + ("/" if not encoded.startswith("/") else "") + encoded

def _gradle_repository_operation(state, mode, receiver, name, args, closure):
    kind = receiver["kind"]
    repository = state["repositories"][receiver["index"]] if kind == "maven" else None
    if mode == "get":
        if kind == "maven" and name == "url":
            return {"_gradle_value": "uri", "value": repository["url"]} if repository.get("url") else None
        if name in {"repositories": ["maven", "mavenCentral", "google"], "maven": ["uri", "url"]}.get(kind, []):
            return _gradle_eval_method(receiver, name)
    if mode == "set" and kind == "maven" and name == "url" and closure == None:
        repository["url"] = _gradle_repository_uri(args[0], state["package"], state["location"])
        return None
    if mode == "call":
        if kind == "repositories" and name == "invoke" and not args:
            _gradle_eval_schedule(state, closure, receiver)
            return receiver
        if kind == "repositories" and name in ["mavenCentral", "google"] and not args and closure == None:
            url = "https://repo.maven.apache.org/maven2" if name == "mavenCentral" else "https://dl.google.com/dl/android/maven2"
            state["repositories"].append({"url": url, "metadata_sources": ["mavenPom"]})
            return None
        if kind == "repositories" and name == "maven" and not args and closure != None:
            index = len(state["repositories"])
            state["repositories"].append({"metadata_sources": ["mavenPom"]})
            result = {"_gradle_value": "repository", "kind": "maven", "index": index}
            _gradle_eval_schedule(state, closure, result, [result])
            return result
        if kind == "maven" and name in ["uri", "url"] and len(args) == 1 and closure == None:
            value = _gradle_repository_uri(args[0], state["package"], state["location"])
            if name == "url":
                repository["url"] = value
                return None
            return {"_gradle_value": "uri", "value": value}
    _gradle_dsl_fail(state["location"], "Repository receiver " + kind + " does not implement " + mode + " " + name)

def _gradle_repository_policy(repository):
    policy = {"url": repository} if type(repository) == "string" else dict(repository)
    supported = ["url", "metadata_sources", "ignore_gradle_metadata_redirection", "include_groups", "include_modules", "exclude_groups", "exclude_modules", "releases_only", "snapshots_only"]
    if any([key not in supported for key in policy]):
        _diagnostic_fail("gradle_repository_policy_unsupported", "repositories", "Repository contains unsupported content, authentication or metadata rules", "Declare supported exact content filters and native metadata source policy")
    url = policy.get("url") or ""
    if type(url) == "string" and len(url) > 8192:
        _diagnostic_fail("gradle_resolution_limit", "repositories", "Repository base URL exceeds its byte budget", "Use a base URL of at most 8192 bytes")
    if type(url) != "string" or not any([url.startswith(scheme) for scheme in ["https://", "http://", "file:///"]]) or any([character in url for character in ["?", "#", "\n", "\r", "\x00"]]):
        _diagnostic_fail("gradle_repository_policy_unsupported", "repositories", "Repository requires an absolute HTTP(S) or file base URL without query or fragment", "Declare a credential-free repository base URL")
    if "@" in url.split("://", 1)[1].split("/")[0]:
        _diagnostic_fail("gradle_repository_policy_unsupported", "repositories", "Repository credentials must not appear in source identities", "Use execution-time authentication through the metadata response capability")
    policy["url"] = url.rstrip("/")
    sources = policy.get("metadata_sources", ["mavenPom"])
    if type(sources) != "list" or any([source not in ["gradleMetadata", "mavenPom", "artifact"] for source in sources]):
        _diagnostic_fail("gradle_repository_policy_unsupported", "repositories", "Unknown native metadata source", "Use gradleMetadata, mavenPom or artifact")
    policy["metadata_sources"] = [source for source in ["gradleMetadata", "mavenPom", "artifact"] if source in sources]
    for key in ["include_groups", "include_modules", "exclude_groups", "exclude_modules"]:
        values = policy.get(key) or []
        if type(values) != "list" or len(values) > 4096 or any([type(value) != "string" for value in values]):
            _diagnostic_fail("gradle_repository_policy_unsupported", "repositories", "Repository exact filters require bounded string lists", "Use at most 4096 exact entries per filter")
        if any([len(value) > 4096 for value in values]):
            _diagnostic_fail("gradle_resolution_limit", "repositories", "Repository filter entry exceeds its byte budget", "Use exact filter entries of at most 4096 bytes")
    for key in ["ignore_gradle_metadata_redirection", "releases_only", "snapshots_only"]:
        if type(policy.get(key, False)) != "bool":
            _diagnostic_fail("gradle_repository_policy_unsupported", "repositories", "Repository switches require boolean values", "Use native boolean metadata and content switches")
    if policy.get("releases_only") and policy.get("snapshots_only"):
        _diagnostic_fail("gradle_repository_policy_unsupported", "repositories", "Repository cannot be releases-only and snapshots-only together", "Retain the last effective native Maven content policy")
    return policy

def _gradle_repository_accepts(policy, group, module, version):
    identity = group + ":" + module
    if group in (policy.get("exclude_groups") or []) or identity in (policy.get("exclude_modules") or []):
        return False
    groups = policy.get("include_groups") or []
    modules = policy.get("include_modules") or []
    if (groups or modules) and group not in groups and identity not in modules:
        return False
    snapshot = version.endswith("-SNAPSHOT")
    return not ((snapshot and policy.get("releases_only")) or (not snapshot and policy.get("snapshots_only")))

def _gradle_repository_response(url, kind, repository, base, responses, observations):
    if url not in observations:
        observations.append(url)
    response = responses.get(url)
    request = {"url": url, "kind": kind, "repository": repository}
    if response == None:
        return {"request": request, "observations": observations}
    status = response.get("status")
    if status == "not_found":
        return {"missing": True}
    if status != "found":
        _diagnostic_fail("gradle_repository_response_failed", "repositories", "Metadata acquisition failed; only explicit not_found permits descriptor or repository fallback", "Repair authorization, transport, integrity or malformed metadata before retrying")
    path = response.get("path")
    if type(path) != "string" or not path or len(path) > 4096 or type(response.get("redirect", False)) != "bool":
        _diagnostic_fail("gradle_repository_response_failed", "repositories", "Found metadata requires an authenticated output path and a boolean redirect observation", "Supply the validated producer-relative metadata response")
    return {"selected": {"url": url, "kind": kind, "repository": repository, "path": path, "artifact_base": base}, "observations": observations}

def _gradle_repository_model(result, descriptor, module, version, responses, observations):
    selected = result.get("selected")
    if descriptor != "pom" or not selected or selected["kind"] == "pom":
        return result
    base = selected["artifact_base"]
    result = _gradle_repository_response(base + module + "-" + version + ".pom", "pom", selected["repository"], base, responses, observations)
    result["observations"] = observations
    return result

def gradle_repository_descriptor(coordinate, repositories, responses, descriptor = "component"):
    if len(repositories) > 256 or len(responses) > 1024:
        _diagnostic_fail("gradle_resolution_limit", "repositories", "Repository descriptor planning exceeds its bounded input set", "Use at most 256 repositories and 1024 responses per component")
    if len(coordinate) > 4096:
        _diagnostic_fail("gradle_resolution_limit", "requirements", "Repository coordinate exceeds its byte budget", "Use a coordinate of at most 4096 bytes")
    parts = coordinate.split(":")
    if len(parts) != 3 or not all(parts) or any([character in coordinate for character in ["/", "\\", "%", "?", "#", "\n", "\r", "\t", "\x00"]]) or any([part in [".", ".."] for part in parts]) or not all(parts[0].split(".")):
        _diagnostic_fail("gradle_metadata_invalid", "requirements", "Invalid repository component coordinate", "Use exact native group:name:version coordinates")
    if descriptor not in ["component", "pom"]:
        _diagnostic_fail("gradle_repository_policy_unsupported", "repositories", "Unknown descriptor request", "Use component or pom for parent and BOM model reads")
    group, module, version = parts
    policies = [_gradle_repository_policy(repository) for repository in repositories]
    policy_bytes = 0
    for policy in policies:
        policy_bytes += len(policy["url"])
        for key in ["include_groups", "include_modules", "exclude_groups", "exclude_modules"]:
            for value in (policy.get(key) or []):
                policy_bytes += len(value)
    if policy_bytes > 1048576:
        _diagnostic_fail("gradle_resolution_limit", "repositories", "Repository policy exceeds its aggregate byte budget", "Use at most one mebibyte of repository URLs and exact filters")
    observations = []
    fallback = None
    for index in range(len(policies)):
        policy = policies[index]
        if not _gradle_repository_accepts(policy, group, module, version):
            continue
        if version.endswith("-SNAPSHOT") or not _gradle_strict_exact(version):
            _diagnostic_fail("gradle_repository_selector_unsupported", "requirements", "Dynamic selectors and timestamped SNAPSHOT discovery require version metadata resolution", "Use an exact release until native version-metadata selection is implemented")
        base = policy["url"] + "/" + group.replace(".", "/") + "/" + module + "/" + version + "/"
        prefix = base + module + "-" + version
        sources = policy["metadata_sources"]
        for source in sources:
            kind, extension = {"gradleMetadata": ("module", ".module"), "mavenPom": ("pom", ".pom"), "artifact": ("artifact", ".jar")}[source]
            result = _gradle_repository_response(prefix + extension, kind, index, base, responses, observations)
            if result.get("request"):
                return result
            if result.get("missing"):
                continue
            if kind == "pom" and not policy.get("ignore_gradle_metadata_redirection") and responses[prefix + extension].get("redirect"):
                redirected = _gradle_repository_response(prefix + ".module", "module", index, base, responses, observations)
                if not redirected.get("missing"):
                    return _gradle_repository_model(redirected, descriptor, module, version, responses, observations)
            if kind == "artifact":
                if fallback == None:
                    fallback = result
                break
            return _gradle_repository_model(result, descriptor, module, version, responses, observations)
    return _gradle_repository_model(fallback, descriptor, module, version, responses, observations) if fallback != None else {"missing": True, "observations": observations}
