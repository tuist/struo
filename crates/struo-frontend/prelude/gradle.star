def _gradle_attr(ctx, key, default):
    value = ctx["attr"].get(key)
    return default if value == None else value

def _gradle_verification_metadata(source):
    root = xml_decode(source)
    if root["name"] != "verification-metadata":
        _diagnostic_fail("gradle_verification_metadata_invalid", "verification_metadata", "Expected a native verification-metadata root", "Repair the native verification document")
    for name in ["configuration", "components"]:
        if len([child for child in root["children"] if child["name"] == name]) > 1:
            _diagnostic_fail("gradle_verification_metadata_invalid", "verification_metadata", "Duplicate native `" + name + "` container", "Consolidate native verification containers before selecting dependencies")
    configuration = _gradle_pom_child(root, "configuration")
    for name in ["verify-metadata", "verify-signatures"]:
        if len([child for child in configuration["children"] if child["name"] == name]) > 1:
            _diagnostic_fail("gradle_verification_metadata_invalid", "verification_metadata", "Duplicate native `" + name + "` policy switch", "Choose one explicit native verification policy")
    if _gradle_pom_text(configuration, "verify-signatures", "false") != "false":
        _diagnostic_fail("gradle_checksum_policy_unsupported", "verification_metadata", "Native Gradle signature verification is enabled; checksum-only downloads cannot preserve that policy", "Use native Gradle verification until signature verification is supported")
    verify_metadata = _gradle_pom_text(configuration, "verify-metadata", "true")
    if verify_metadata not in ["true", "false"]:
        _diagnostic_fail("gradle_checksum_policy_unsupported", "verification_metadata", "Invalid native metadata verification policy", "Use native boolean verification switches")
    components = {}
    for component in _gradle_pom_child(root, "components")["children"]:
        if component["name"] != "component":
            continue
        attrs = component["attributes"]
        versions = components.setdefault(attrs.get("group", "") + ":" + attrs.get("name", ""), {})
        artifacts = versions.setdefault(attrs.get("version", ""), {})
        for artifact in component["children"]:
            if artifact["name"] != "artifact":
                continue
            checksums = artifacts.setdefault(artifact["attributes"].get("name", ""), {})
            for checksum in artifact["children"]:
                algorithm = checksum["name"]
                value = checksum["attributes"].get("value", "")
                if algorithm in ["sha1", "sha256", "sha512"] and value != value.lower():
                    _diagnostic_fail("gradle_checksum_policy_unsupported", "verification_metadata", "Native Gradle checksums must use lowercase hexadecimal values", "Review and correct the existing native checksum before selecting dependencies")
                if algorithm not in ["sha1", "sha256", "sha512"] or algorithm in checksums or not value or checksum["children"]:
                    checksums["unsupported"] = True
                else:
                    checksums[algorithm] = value
    return {"components": components, "verify_metadata": verify_metadata == "true"}

def _gradle_strict_exact(version):
    # Only an exact `strictly` version pins the lock: `1.2!!`, or
    # `{ strictly = "1.2" }`. Ranges and plain requirements may upgrade.
    if "!!" in version:
        strict, _prefer = version.split("!!", 1)
        version = strict
    elif not version:
        return ""
    for token in ["[", "]", "(", ")", ",", "+", "latest."]:
        if token in version:
            return ""
    return version

def _gradle_catalog_pins(source, aliases):
    catalog = toml_decode(source)
    versions = catalog.get("versions") or {}
    libraries = catalog.get("libraries") or {}
    pins = {}
    for alias in aliases:
        if alias not in libraries:
            _diagnostic_fail("gradle_catalog_library_missing", "libraries", "Version catalog has no library `" + alias + "`; available libraries: " + ", ".join(sorted(libraries.keys())), "Choose an existing library alias")
        library = libraries[alias]
        version = ""
        strict = False
        if type(library) == "string":
            parts = library.split(":")
            if len(parts) < 3:
                continue
            module = parts[0] + ":" + parts[1]
            version = parts[2]
            strict = "!!" in version
        else:
            module = library.get("module") or ((library.get("group") or "") + ":" + (library.get("name") or ""))
            raw = library.get("version")
            if type(raw) == "dict" and "ref" in raw:
                raw = versions.get(raw["ref"])
            if type(raw) == "dict":
                version = raw.get("strictly") or ""
                strict = bool(version)
            elif type(raw) == "string":
                version = raw
                strict = "!!" in raw
        exact = _gradle_strict_exact(version) if strict else ""
        if exact:
            pins[module] = {"alias": alias, "version": exact}
    return pins

def _gradle_catalog_requirement(catalog, alias):
    libraries = catalog.get("libraries") or {}
    if alias not in libraries:
        _diagnostic_fail("gradle_catalog_library_missing", "requirements", "Version catalog has no library `" + alias + "`; available libraries: " + ", ".join(sorted(libraries)), "Choose an existing library alias")
    library = libraries[alias]
    if type(library) == "string":
        parts = library.split(":")
        if len(parts) != 3 or not all(parts):
            _diagnostic_fail("gradle_catalog_invalid", "catalog", "Invalid library coordinate for `" + alias + "`", "Use group:name:version or a native library table")
        return {"group": parts[0], "module": parts[1], "version": {"requires": parts[2]}}
    unknown = [key for key in library if key not in ["module", "group", "name", "version"]]
    if unknown or (library.get("module") and (library.get("group") or library.get("name"))):
        _diagnostic_fail("gradle_catalog_invalid", "catalog", "Invalid library fields for `" + alias + "`", "Use module or group/name with native version fields")
    module = library.get("module") or ((library.get("group") or "") + ":" + (library.get("name") or ""))
    parts = module.split(":")
    if len(parts) != 2 or not all(parts):
        _diagnostic_fail("gradle_catalog_invalid", "catalog", "Invalid module for `" + alias + "`", "Use a native group:name module")
    raw = library.get("version") or {}
    if type(raw) == "dict" and "ref" in raw:
        versions = catalog.get("versions") or {}
        if len(raw) != 1 or raw["ref"] not in versions:
            _diagnostic_fail("gradle_catalog_version_missing", "catalog", "Unknown or mixed version.ref for `" + alias + "`", "Reference one declared catalog version")
        raw = versions[raw["ref"]]
    version = {}
    if type(raw) == "string":
        version["requires"] = raw
    else:
        for key, value in raw.items():
            if key not in ["require", "strictly", "prefer", "reject", "rejectAll"]:
                _diagnostic_fail("gradle_catalog_invalid", "catalog", "Unknown rich version field `" + key + "`", "Use native catalog rich-version fields")
            if key == "rejectAll":
                if value:
                    _diagnostic_fail("gradle_selector_unsupported", "catalog", "rejectAll requires an all-version rejection selector", "Use explicit exact rejects until range selection is supported")
            else:
                version[{"require": "requires", "strictly": "strictly", "prefer": "prefers", "reject": "rejects"}[key]] = value
    return {"group": parts[0], "module": parts[1], "version": version}

def _gradle_artifact_file(ctx, key, module, artifacts):
    overrides = _gradle_attr(ctx, "artifacts", {})
    if key in overrides:
        chosen = overrides[key]
        if chosen and chosen not in artifacts:
            _diagnostic_fail("gradle_artifact_unverified", "artifacts", ctx["label"]["id"] + ": `" + key + "` has no verified artifact `" + chosen + "`; verified files: " + ", ".join(sorted(artifacts.keys())), _GRADLE_LOCK_REPAIR)
        return chosen
    candidates = sorted([
        name
        for name in artifacts.keys()
        if (name.endswith(".jar") or name.endswith(".aar")) and not name.endswith("-sources.jar") and not name.endswith("-javadoc.jar")
    ])
    if len(candidates) == 1:
        return candidates[0]
    if len(candidates) > 1:
        _diagnostic_fail(
            "gradle_artifact_ambiguous",
            "artifacts",
            ctx["label"]["id"] + ": `" + key + ":" + module["version"] + "` has several verified archives (" + ", ".join(candidates) + "); verification metadata does not identify the selected variant",
            ["Use a separate dependency owner for each configuration's artifact selection:\n\n[target.attrs.artifacts]\n\"" + key + "\" = \"" + candidate + "\"" for candidate in candidates],
        )
    _diagnostic_fail("gradle_artifact_selection_required", "artifacts", ctx["label"]["id"] + ": `" + key + ":" + module["version"] + "` has no verified JAR or AAR; verification metadata does not establish that this module is metadata-only", "If native Gradle confirms a platform or metadata redirect, set artifacts[\"" + key + "\"] = \"\"; otherwise generate verification metadata by running the native tasks that consume its archives")

def _gradle_integrity(artifact):
    if artifact.get("unsupported") or len([key for key in artifact.keys() if key in ["sha512", "sha256", "sha1"]]) > 1:
        _diagnostic_fail("gradle_checksum_policy_unsupported", "verification_metadata", "Gradle's checksum policy requires alternatives or multiple algorithms; a single pinned download cannot represent it", "Use native Gradle verification for this dependency until the generic download primitive supports the complete checksum policy")
    for algorithm in ["sha512", "sha256", "sha1"]:
        if artifact.get(algorithm):
            return algorithm, artifact[algorithm]
    return "", ""

def _gradle_target_name(owner, value):
    return owner + "." + value

def _gradle_dependencies_resolver(ctx):
    if ctx["attr"].get("metadata_mode") == "native":
        return _gradle_declaration_resolver(ctx)
    selection = _gradle_verification_selection(ctx)
    if ctx["attr"].get("remove_configurations"):
        if not ctx["attr"].get("lock_proposal"):
            _diagnostic_fail("gradle_lock_proposal_invalid", "remove_configurations", "Removing lock configurations requires an explicit proposal", "Set lock_proposal and update mode")
        if not ctx["attr"].get("requirements"):
            return _gradle_lock_proposal(ctx, {"targets": [], "roots": []})
    mode = ctx["attr"].get("metadata_mode") or "declared"
    if mode not in ["declared", "repository"]:
        _diagnostic_fail("gradle_metadata_mode_invalid", "metadata_mode", "Unknown metadata mode", "Use declared or repository")
    if mode == "repository":
        if not ctx["attr"].get("requirements"):
            _diagnostic_fail("gradle_requirements_missing", "requirements", "Repository discovery requires configuration declarations", "Declare native dependency requirements and consumer attributes")
        return _gradle_lock_proposal(ctx, _gradle_acquisition_resolver(selection))
    if ctx["attr"].get("requirements"):
        return _gradle_lock_proposal(ctx, _gradle_aar_targets(selection, _gradle_selection_resolver(selection)))
    if ctx["attr"].get("lock_proposal"):
        _diagnostic_fail("gradle_lock_proposal_invalid", "lock_proposal", "Lock proposals require native requirements", "Declare requirements and choose update mode")
    files = ctx["files"]
    owner = ctx["label"]["name"]
    lockfile_path = _gradle_attr(ctx, "lockfile", "gradle.lockfile")
    verification_path = _gradle_attr(ctx, "verification_metadata", "gradle/verification-metadata.xml")
    catalog_path = _gradle_attr(ctx, "catalog", "gradle/libs.versions.toml")
    lockfile = files.get(lockfile_path)
    if lockfile == None:
        _diagnostic_fail("gradle_lockfile_missing", "lockfile", ctx["label"]["id"] + ": Gradle lockfile `" + lockfile_path + "` is not among the owner's srcs", ["Add `" + lockfile_path + "` to srcs", _GRADLE_LOCK_REPAIR])
    verification = files.get(verification_path)
    if verification == None:
        _diagnostic_fail("gradle_verification_metadata_missing", "verification_metadata", ctx["label"]["id"] + ": `" + verification_path + "` is not among the owner's srcs; Struo fetches only artifacts whose checksums Gradle verified", ["Add `" + verification_path + "` to srcs", _GRADLE_LOCK_REPAIR])
    modules, configurations = _gradle_lockfile_entries(lockfile, lockfile_path)
    components = _gradle_verification_metadata(verification)["components"]
    selected = _gradle_attr(ctx, "configurations", []) or sorted(configurations.keys())
    for name in selected:
        if name not in configurations:
            _diagnostic_fail("gradle_configuration_unlocked", "configurations", ctx["label"]["id"] + ": configuration `" + name + "` is not in " + lockfile_path + "; locked configurations: " + ", ".join(sorted(configurations.keys())), _GRADLE_LOCK_REPAIR)
    needed = {}
    for name in selected:
        for key in configurations[name]:
            needed[key] = True
    catalog = files.get(catalog_path)
    aliases = _gradle_attr(ctx, "libraries", [])
    if aliases and catalog == None:
        _diagnostic_fail("gradle_catalog_missing", "catalog", "Selected libraries require `" + catalog_path + "` among srcs", "Add the catalog to srcs")
    if aliases:
        for key, pin in _gradle_catalog_pins(catalog, aliases).items():
            for coordinates in needed.keys():
                locked = modules[coordinates]
                if locked["group"] + ":" + locked["name"] == key and locked["version"] != pin["version"]:
                    _diagnostic_fail("gradle_lockfile_stale", "lockfile", ctx["label"]["id"] + ": " + catalog_path + " pins `" + pin["alias"] + "` (" + key + ") strictly to " + pin["version"] + ", but " + lockfile_path + " locks " + locked["version"], _GRADLE_LOCK_REPAIR)
    repositories = [repository.rstrip("/") for repository in _gradle_attr(ctx, "repositories", _GRADLE_DEFAULT_REPOSITORIES)]
    affected = [lockfile_path, verification_path] + ([catalog_path] if aliases else [])
    targets = []
    names = {}
    for key in sorted(needed.keys()):
        module = modules[key]
        module_key = module["group"] + ":" + module["name"]
        verified = (components.get(module_key) or {}).get(module["version"])
        if verified == None:
            _diagnostic_fail("gradle_verification_metadata_stale", "verification_metadata", ctx["label"]["id"] + ": " + lockfile_path + " locks `" + key + "`, but " + verification_path + " has no checksums for it", _GRADLE_LOCK_REPAIR)
        file = _gradle_artifact_file(ctx, module_key, module, verified)
        algorithm, digest = _gradle_integrity(verified.get(file) or {}) if file else ("", "")
        if file and not digest:
            _diagnostic_fail("gradle_verification_metadata_stale", "verification_metadata", ctx["label"]["id"] + ": " + verification_path + " records no sha1, sha256, or sha512 for `" + file + "`", _GRADLE_LOCK_REPAIR)
        path = module["group"].replace(".", "/") + "/" + module["name"] + "/" + module["version"] + "/" + file
        urls = (_gradle_attr(ctx, "artifact_urls", {})).get(key + "/" + file)
        if file and urls == None and not file.startswith(module["name"] + "-" + module["version"]):
            _diagnostic_fail("gradle_artifact_url_unknown", "artifact_urls", "Verified artifact `" + file + "` does not identify its repository URL; Gradle module metadata may give it a different file name", "Set artifact_urls[\"" + key + "/" + file + "\"] to the artifact's URLs from native module metadata")
        name = _gradle_target_name(owner, "module-" + content_sha256(key))
        if name in names:
            fail(ctx["label"]["id"] + ": Maven modules `" + names[name] + "` and `" + key + "` map to the same target name `" + name + "`")
        names[name] = key
        module["target"] = name
        targets.append({
            "name": name,
            "kind": "maven_artifact",
            "attrs": {
                "group": module["group"],
                "module": module["name"],
                "version": module["version"],
                "file": file,
                "integrity": {algorithm: digest} if file else {},
                "urls": (urls if urls != None else [repository + "/" + path for repository in repositories]) if file else [],
                "_affected_srcs": affected,
            },
        })
    roots = []
    for name in selected:
        target = _gradle_target_name(owner, "configuration." + name)
        if target in names:
            fail(ctx["label"]["id"] + ": configuration `" + name + "` and Maven module `" + names[target] + "` map to the same target name `" + target + "`")
        roots.append(target)
        targets.append({
            "name": target,
            "kind": "gradle_classpath",
            "deps": ["./" + modules[key]["target"] for key in sorted(configurations[name])],
            "attrs": {"configuration": name, "_affected_srcs": affected},
        })
    return _gradle_aar_targets(ctx, {"targets": targets, "roots": roots})

def _gradle_dependencies_impl(ctx):
    return {"label_id": ctx["label"]["id"]}

def _maven_artifact_impl(ctx):
    attrs = ctx["attr"]
    coordinates = attrs["group"] + ":" + attrs["module"] + ":" + attrs["version"]
    provider = {
        "label_id": ctx["label"]["id"],
        "maven_coordinates": coordinates,
        "transitive_compile_jars": [],
        "transitive_runtime_jars": [],
        "transitive_data": [],
    }
    file = attrs.get("file") or ""
    if not file:
        return provider
    identifier = "maven_artifact:" + coordinates
    if file.endswith(".aar"):
        if attrs.get("_aar_archive"):
            download(urls = attrs["urls"], destination = declare_output("contents"), integrity = attrs["integrity"], extract = "zip", identifier = identifier, display_name = "Fetch " + file)
            return provider
        if attrs.get("_aar_contents"):
            return _gradle_aar_provider(provider, attrs["_aar_contents"])
        _gradle_aar_unsupported("An AAR must be selected through gradle_dependencies to discover its contents")
    if not file.endswith(".jar"):
        _diagnostic_fail("gradle_artifact_unsupported", "file", "Only selected JAR files can be exposed as Maven Java library providers", "Use native Gradle for AAR and other artifact formats")
    jar = declare_output(file)
    download(urls = attrs["urls"], destination = jar, integrity = attrs["integrity"], identifier = identifier, display_name = "Fetch " + file)
    provider["compile_jar"] = jar
    provider["runtime_jar"] = jar
    return provider

def _gradle_classpath_impl(ctx):
    jars = []
    for dep in ctx["deps"]:
        for jar in ([dep["compile_jar"]] if dep.get("compile_jar") else []) + (dep.get("transitive_compile_jars") or []):
            if jar not in jars:
                jars.append(jar)
    provider = {
        "label_id": ctx["label"]["id"],
        "gradle_configuration": ctx["attr"]["configuration"],
        "gradle_selected_coordinates": ctx["attr"].get("_selected_coordinates") or [],
        "transitive_compile_jars": jars,
        "transitive_runtime_jars": jars,
        "transitive_data": [],
    }
    return _with_android_runtime(provider, ctx["deps"])

gradle_dependencies = target_kind(
    docs = "Locked Maven dependencies from a Gradle build. Reads gradle.lockfile and gradle/verification-metadata.xml without running Gradle or using the network, and emits one fetch target per locked module plus one classpath target per locked configuration, so a consumer waits only for the modules in the configuration it compiles or runs against.",
    attrs = [
        attr("metadata_mode", "string", default = "\"declared\"", docs = "declared reads explicit metadata; repository acquires metadata through graph actions; native reads a strict supported literal Java Gradle declaration subset in Struo without invoking Gradle. Unsupported syntax fails explicitly. Starlark selects dependencies in every mode.", configurable = False),
        attr("java_home", "string", docs = "Retained for compatibility; declaration loading does not invoke Java.", configurable = False),
        attr("gradle_home", "string", docs = "Retained for compatibility; declaration loading does not invoke Gradle.", configurable = False),
        attr("metadata_refresh", "string", default = "\"\"", docs = "Explicit immutable observation generation for repository metadata. Required in repository mode; change for an authorized refresh.", configurable = False),
        attr("metadata_cache_only", "bool", default = "False", docs = "Restore recorded metadata from configured caches without source access; missing observations fail.", configurable = False),
        attr("requirements", "map<string,list<any>>", default = "{}", docs = "Native Maven requirements per configuration: group:name:version strings, native group/module/version records, or catalog references {library: alias} and {bundle: alias}. A group/module/version record with constraint: true influences reachable modules without introducing a dependency; attributed and forced constraints are unsupported. Enables Starlark selection instead of locked-closure import.", configurable = False),
        attr("module_metadata", "map<string,string>", default = "{}", docs = "Full group:name:version to package-relative .module file, declared in srcs. Supplies native dependencies, constraints, variants and artifact identities for Starlark selection.", configurable = False),
        attr("pom_metadata", "map<string,string>", default = "{}", docs = "Full group:name:version to package-relative native POM, declared in srcs. Supplies parent inheritance, imported BOM management and compile/runtime dependency views when no Gradle module metadata is declared.", configurable = False),
        attr("configuration_attributes", "map<string,any>", default = "{}", docs = "Explicit native consumer attributes per configuration for module variant selection.", configurable = False),
        attr("lock_mode", "string", default = "\"locked\"", docs = "Selection mode: locked enforces native lock entries and closure; update computes a new selection without mutating source files.", configurable = False),
        attr("lock_proposal", "bool", default = "False", docs = "Expose owner.lock-update to stage a native lockfile and guarded source-edit proposal from settled configurations in declared or repository mode. Script-derived native mode rejects proposals. Requires update mode and any existing lockfile in srcs; absent locks require expected absence and builds never apply proposals.", configurable = False),
        attr("remove_configurations", "list<string>", default = "[]", docs = "Explicit obsolete native lock configurations to remove in an update proposal. Removing the last configuration proposes deletion of the native lockfile, not an empty locked configuration.", configurable = False),
        attr("verification_additions", "map<string,any>", default = "{}", docs = "Explicit reviewed trust additions keyed by full coordinate, then artifact filename, then sha256. Requires an update proposal, preserves existing policy and cannot replace an existing checksum. Never enrolls hashes from downloads.", configurable = False),
        attr("lockfile", "string", default = "\"gradle.lockfile\"", docs = "Package-relative Gradle lockfile, written by `--write-locks`.", configurable = False),
        attr("verification_metadata", "string", default = "\"gradle/verification-metadata.xml\"", docs = "Package-relative Gradle dependency verification file that supplies each artifact's checksum.", configurable = False),
        attr("catalog", "string", default = "\"gradle/libs.versions.toml\"", docs = "Package-relative Gradle version catalog for explicitly selected libraries.", configurable = False),
        attr("libraries", "list<string>", default = "[]", docs = "Catalog aliases this dependency owner uses. Exact strict versions of these aliases are checked against the lock; unused aliases impose no constraints. This does not narrow the configuration's transitive classpath.", configurable = False),
        attr("configurations", "list<string>", default = "[]", docs = "Locked configurations to expose, such as compileClasspath and testRuntimeClasspath. Defaults to every configuration in the lockfile.", configurable = False),
        attr("repositories", "list<any>", default = "[\"https://repo.maven.apache.org/maven2\", \"https://dl.google.com/dl/android/maven2\"]", docs = "Ordered Maven base URLs; repository mode also accepts normalized content/metadata-source policy records. Selected component origins remain sticky; authenticated artifacts are content-keyed.", configurable = False),
        attr("artifacts", "map<string,string>", default = "{}", docs = "Selected JAR or supported AAR per `group:name` when verification lists several archives. Explicitly set an empty string for native metadata-only modules; absence of a verified archive is not proof that no archive exists. AAR resources, manifest merging and consumer rules remain unsupported.", configurable = False),
        attr("artifact_urls", "map<string,list<string>>", default = "{}", docs = "URLs keyed by `group:name:version/file` when a verified artifact name differs from its repository filename in native module metadata.", configurable = False),
    ],
    deps = [dep("deps", ["gradle_classpath"], "Classpath targets emitted from the lockfile.")],
    providers = ["gradle_dependencies"],
    capabilities = [capability("build", [])],
    source_references = [
        source_reference("Gradle", "Dependency locking", "https://docs.gradle.org/current/userguide/dependency_locking.html", "Use this for the gradle.lockfile format and how Gradle writes it."),
        source_reference("Gradle", "Dependency verification", "https://docs.gradle.org/current/userguide/dependency_verification.html", "Use this for verification-metadata.xml, the source of each artifact's checksum."),
        source_reference("Bazel rules_jvm_external", "maven_install", "https://github.com/bazel-contrib/rules_jvm_external", "Use when adopting a pinned maven_install.json; it also fetches one checksum-pinned file per artifact."),
    ],
    examples = [
        example("gradle-dependencies-minimal", name = "Kotlin tests on Gradle-locked Maven dependencies", use_when = "Use this when a Gradle build locks its dependencies and Struo should fetch them per module."),
    ],
    resolver = _gradle_dependencies_resolver,
    impl = _gradle_dependencies_impl,
)

maven_artifact = target_kind(
    docs = "One selected Maven archive fetched with its checksum. JARs remain whole; supported AARs use deferred contents discovery to expose optional classes, embedded JARs, assets and native libraries. A metadata-only module provides an empty classpath.",
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("group", "string", required = True, docs = "Maven group.", configurable = False),
        attr("module", "string", required = True, docs = "Maven artifact name.", configurable = False),
        attr("version", "string", required = True, docs = "Locked version.", configurable = False),
        attr("file", "string", docs = "Artifact file name inside the version directory, or empty for none.", configurable = False),
        attr("integrity", "map<string,string>", default = "{}", docs = "Checksum of the file keyed by algorithm.", configurable = False),
        attr("urls", "list<string>", default = "[]", docs = "Mirrors tried in order.", configurable = False),
        attr("_aar_archive", "bool", default = "False", docs = "Resolver-owned extraction producer for an AAR contents continuation.", configurable = False),
        attr("_aar_contents", "map<string,any>", default = "{}", docs = "Resolver-owned validated AAR output root and sorted entries. Classes, embedded JARs, assets and native libraries are optional; unsupported Android transformations fail before publication.", configurable = False),
        attr("_affected_srcs", "list<string>", default = "[]", docs = "Resolver-owned lock and verification paths for direct consumers' affected-test selection. These are not fetch action inputs.", configurable = False),
    ],
    providers = ["maven_artifact", "java_library"],
    capabilities = [capability("build", ["default", "jar"])],
    examples = [example("gradle-dependencies-minimal", name = "Fetch Gradle-locked Maven artifacts", use_when = "Acquire verified JUnit and Hamcrest archives as independent graph targets.")],
    impl = _maven_artifact_impl,
)

gradle_classpath = target_kind(
    docs = "The locked modules of one Gradle configuration, such as compileClasspath, as a java_library provider for Kotlin, Java, and Android consumers.",
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("configuration", "string", required = True, docs = "Gradle configuration name.", configurable = False),
        attr("_selected_coordinates", "list<string>", default = "[]", docs = "Resolver-owned converged coordinates for explicit native lock publication.", configurable = False),
        attr("_affected_srcs", "list<string>", default = "[]", docs = "Resolver-owned lockfile and verification paths that select this classpath's consumers in `struo query affected-tests`.", configurable = False),
    ],
    deps = [dep("deps", ["maven_artifact"], "Locked modules of the configuration.")],
    providers = ["gradle_classpath", "java_library"],
    capabilities = [capability("build", ["default", "jar"])],
    examples = [example("gradle-dependencies-minimal", name = "Expose a Gradle-locked configuration", use_when = "Provide a settled Java classpath to Kotlin, Java or Android consumers.")],
    impl = _gradle_classpath_impl,
)
