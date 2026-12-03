def _gradle_workspace_resolver(ctx):
    selection = dict(ctx)
    attrs = dict(ctx["attr"])
    captured = _gradle_capture_workspace(ctx)
    selection["files"] = captured["files"]
    declaration = _gradle_owned_declarations(captured["files"], None, project = True, owner_name = ctx["label"]["name"], package = ctx["label"]["package"], inventory = captured["inventory"])
    compilation = declaration.get("compilation")
    policies = declaration.get("dependency_locking") or {}
    locks = _gradle_lockfile_entries(selection["files"].get("gradle.lockfile") or "", "gradle.lockfile")[1] if policies else {}
    attrs["metadata_refresh"] = attrs.get("metadata_refresh") or "gradle-owned-v1:" + content_sha256(_json_encode([selection["files"].get("gradle.lockfile"), selection["files"].get("gradle/verification-metadata.xml")]))
    attrs.update({"metadata_mode": "repository", "requirements": declaration["requirements"], "configuration_attributes": declaration["configuration_attributes"], "repositories": declaration["repositories"]})
    selection["attr"] = attrs
    selection["_gradle_java_compilation"] = compilation != None
    selection["_gradle_declaration_inputs"] = [entry["path"] for entry in captured["inventory"]]
    result = {"targets": [], "roots": [], "deferred": []}
    for configuration in declaration["requirements"]:
        configured = dict(selection)
        configured["attr"] = dict(attrs)
        configured["attr"]["configurations"] = [configuration]
        if not attrs.get("lock_mode"):
            policy = policies.get(configuration)
            configured["attr"]["lock_mode"] = "locked" if policy == "STRICT" or (policy and configuration in locks) else "update"
        resolved = _gradle_dependencies_resolver(configured)
        for field in ["targets", "roots", "deferred"]:
            result[field].extend(resolved.get(field) or [])
    result["targets"].append({"name": "compileJava", "kind": "gradle_java_compile", "srcs": [_glob_literal(source) for source in compilation["sources"]], "deps": ["./" + selection["label"]["name"] + ".configuration.compileClasspath"], "attrs": {"java_home": attrs.get("java_home") or "", "compiler_args": compilation["compiler_args"]}})
    result["roots"] = ["compileJava"]
    return result

gradle_workspace = target_kind(
    docs = "Load supported single-project Java Gradle declarations in Struo. Gradle is never invoked for loading; Kotlin plugins, Android, multiproject and dynamic plugin semantics are unsupported.",
    attrs = [
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Package-relative native declarations, JVM source and resource globs.", configurable = False),
        attr("java_home", "string", docs = "Java 17 home; defaults to JAVA_HOME or resolved java.", configurable = False),
        attr("gradle_home", "string", docs = "Retained for compatibility; declaration loading does not invoke Gradle.", configurable = False),
        attr("metadata_refresh", "string", docs = "Explicit immutable metadata generation. By default, derived from native lock and verification bytes; set a new value for authorized refresh.", configurable = False),
        attr("metadata_cache_only", "bool", default = "False", configurable = False),
        attr("lock_mode", "string", docs = "Optional locked/update override. Otherwise follows active native locking; STRICT requires state, DEFAULT without state resolves without pins.", configurable = False),
    ],
    deps = [dep("deps", ["gradle_compilation", "java_library"], "Discovered native Java compilations.")],
    providers = ["gradle_workspace"],
    capabilities = [capability("build", [])],
    examples = [example("gradle-workspace-minimal", name = "Discover a Gradle Java-library project", use_when = "Build main Java classes directly while Struo resolves the compile classpath.")],
    resolver = _gradle_workspace_resolver,
    impl = _gradle_dependencies_impl,
)

gradle = native_project(
    target_kind = "gradle_workspace",
    docs = "Recognize supported Gradle Java projects from their native build scripts.",
    markers = ["build.gradle"],
    target_name = "gradle",
    inputs = ["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts", "gradle.properties", "gradle.lockfile", "gradle/*.toml", "gradle/verification-metadata.xml"],
    manifests = ["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts", "gradle.properties", "gradle.lockfile", "gradle/*.toml", "gradle/verification-metadata.xml"],
    exclude = _native_project_generated_dirs() + ["node_modules"],
    input_exclude = [".git", ".gradle"],
    on_match = "stop",
    requires_tools = [],
    claimed_by = ["react_native_android_application"],
    package_claimed_by = ["gradle_workspace", "gradle_dependencies", "gradle_declarations"],
)

gradle_kotlin_dsl = dict(gradle, markers = ["build.gradle.kts"])
