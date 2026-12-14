def _gradle_dependency_inventory(ctx, attrs):
    name = attrs["group"] + ":" + attrs["module"]
    coordinate = name + ":" + attrs["version"]
    origin = (ctx.get("_gradle_repository_origins") or {}).get(coordinate) or ""
    module_path = "/" + attrs["group"].replace(".", "/") + "/" + attrs["module"] + "/" + attrs["version"] + "/"
    if origin.endswith(module_path):
        origin = origin[:-len(module_path)]
    urls = attrs.get("urls") or []
    repositories = (ctx.get("attr") or {}).get("repositories", _GRADLE_DEFAULT_REPOSITORIES)
    if not origin and len(urls) == 1:
        suffix = module_path + attrs["file"]
        origin = urls[0][:-len(suffix)] if urls[0].endswith(suffix) else urls[0]
    if not origin and not attrs.get("file") and len(repositories) == 1:
        origin = repositories[0]
    origin = _dependency_inventory_url(origin).rstrip("/")
    public = origin in ["https://repo.maven.apache.org/maven2", "https://repo1.maven.org/maven2"]
    source = origin or _json_encode(["mirrors", sorted([_dependency_inventory_url(url) for url in urls or repositories]), attrs.get("integrity") or {}])
    return _dependency_inventory_record(ctx, "gradle.v1", "maven", name, attrs["version"],
        source = "https://repo.maven.apache.org/maven2" if public else source,
        osv_ecosystem = "Maven" if public and attrs.get("integrity") else "")

def _gradle_aar_targets(ctx, result):
    targets = []
    deferred = list(result.get("deferred") or [])
    for target in result["targets"]:
        if target["kind"] == "maven_artifact":
            target["attrs"]["_dependency_inventory"] = _gradle_dependency_inventory(ctx, target["attrs"])
        elif target["kind"] == "gradle_classpath":
            target["attrs"]["_dependency_inventory"] = _dependency_inventory_record(ctx, "gradle.v1")
        if target["kind"] != "maven_artifact" or not target["attrs"].get("file", "").endswith(".aar"):
            targets.append(target)
            continue
        archive = target["name"] + ".archive"
        attrs = dict(target["attrs"])
        attrs["_aar_archive"] = True
        targets.append({"name": archive, "kind": "maven_artifact", "attrs": attrs})
        deferred.append(defer_graph(
            key = target["name"] + ".contents",
            after = ["./" + archive],
            implementation = "gradle_aar_continue",
            promises = {target["name"]: "maven_artifact"},
            args = target,
            read = {"./" + archive: ["AndroidManifest.xml", "R.txt", "public.txt"]},
        ))
    result = dict(result)
    result["targets"] = targets
    result["deferred"] = deferred
    return result

def _gradle_aar_unsupported(message):
    _diagnostic_fail("gradle_aar_contents_unsupported", "file", message, "Use native Gradle for AARs requiring resource processing, manifest merging, consumer rules or other unsupported Android transformations")

def gradle_aar_continue(ctx):
    target = dict(ctx["args"])
    records = [record for trees in ctx["inputs"].values() for record in trees]
    if len(records) != 1 or records[0]["kind"] != "tree":
        _gradle_aar_unsupported("An AAR must publish one extracted archive tree")
    record = records[0]
    files = record["files"]
    manifest = files.get("AndroidManifest.xml")
    if manifest == None:
        _gradle_aar_unsupported("An AAR requires AndroidManifest.xml")
    root = xml_decode(manifest)
    if root["name"] != "manifest" or root["text"].strip() or any([key not in ["package", "xmlns:android"] for key in root["attributes"]]):
        _gradle_aar_unsupported("AAR manifest attributes require native manifest merging")
    for child in root["children"]:
        if child["name"] != "application" or child["attributes"] or child["children"] or child["text"].strip():
            _gradle_aar_unsupported("AAR manifest declarations require native manifest merging")
    for path in record["entries"]:
        parts = path.split("/")
        if path in ["AndroidManifest.xml", "classes.jar", "R.txt", "public.txt"]:
            if path in ["R.txt", "public.txt"] and files[path].strip():
                _gradle_aar_unsupported("AAR resource symbols require native resource processing")
            continue
        if len(parts) == 2 and parts[0] == "libs" and path.endswith(".jar"):
            continue
        if len(parts) > 1 and parts[0] == "assets":
            continue
        if len(parts) == 3 and parts[0] == "jni" and parts[1] in ["armeabi-v7a", "arm64-v8a", "x86", "x86_64"] and path.endswith(".so"):
            continue
        _gradle_aar_unsupported("Unsupported AAR entry `" + path + "`")
    target["attrs"] = dict(target["attrs"])
    target["attrs"]["_aar_contents"] = {"root": record["output"], "entries": record["entries"]}
    return {"targets": [target]}

def _gradle_aar_provider(provider, contents):
    root = contents["root"]
    entries = contents["entries"]
    jars = ([root + "/classes.jar"] if "classes.jar" in entries else []) + [root + "/" + path for path in entries if path.startswith("libs/") and path.endswith(".jar")]
    assets = [root + "/" + path for path in entries if path.startswith("assets/")]
    provider["transitive_compile_jars"] = jars
    provider["transitive_runtime_jars"] = jars
    provider["transitive_asset_roots"] = [root + "/assets"] if assets else []
    provider["transitive_asset_files"] = assets
    provider["transitive_android_native_libraries"] = [{"abi": path.split("/")[1], "path": root + "/" + path} for path in entries if path.startswith("jni/")]
    return provider
