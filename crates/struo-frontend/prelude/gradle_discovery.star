def _gradle_dsl_fail(path, detail):
    _diagnostic_fail("gradle_dsl_unsupported", "resolver_inputs", path + ": " + detail, "Use supported Gradle configuration semantics or explicit Struo targets; Struo never executes Gradle to load declarations")

def _gradle_dsl_compat_tokens(tokens):
    result = []
    join = False
    for token in tokens:
        text = token["text"]
        if token["kind"] == "string":
            literal = not (token.get("interpolate") and "$" in text) and "\x00" not in text
            result.append(('"' if literal else "expression:") + text)
        elif token["kind"] == "symbol" and text in [".", ":"] and result:
            result[-1] += text
            join = text == "."
        elif join:
            result[-1] += text
            join = False
        else:
            result.append("`" + text + "`" if token["kind"] == "identifier" and "-" in text else text)
    return result

def _gradle_dsl_statements(source, path, program = None):
    pending = [{"nodes": _gradle_syntax_program(source, path) if program == None else program, "blocks": []}]
    result = []
    for _ in range(65536):
        if not pending:
            return result
        frame = pending.pop()
        if not frame["nodes"]:
            continue
        node = frame["nodes"][0]
        pending.append({"nodes": frame["nodes"][1:], "blocks": frame["blocks"]})
        tokens = _gradle_dsl_compat_tokens(node["tokens"])
        result.append({"blocks": frame["blocks"], "tokens": tokens, "block": node["body"] != None})
        if node["body"] != None:
            pending.append({"nodes": node["body"], "blocks": frame["blocks"] + [tokens]})
    _gradle_dsl_fail(path, "Script exceeds the statement budget")
    return result

def _gradle_dsl_call(tokens, path):
    if len(tokens) == 2 and tokens[1].startswith('"') and not path.endswith(".kts"):
        return [tokens[0], tokens[1][1:]]
    if len(tokens) == 4 and tokens[1] == "(" and tokens[2].startswith('"') and tokens[3] == ")":
        return [tokens[0], tokens[2][1:]]
    _gradle_dsl_fail(path, "Expected a single literal string argument: " + " ".join(tokens))

def _gradle_owned_document(files, owner_name = "gradle", package = "", inventory = None):
    scripts = [path for path in ["build.gradle", "build.gradle.kts"] if path in files]
    if len(scripts) != 1:
        _gradle_dsl_fail("build.gradle", "Exactly one Groovy or Kotlin build script must be captured")
    file_paths = sorted(files) if inventory == None else [entry["path"] for entry in inventory]
    for path in file_paths:
        if path.startswith("buildSrc/") or path.startswith("build-logic/"):
            _gradle_dsl_fail(path, "Custom build logic is unsupported")
    settings = _gradle_settings_document(files)
    project_name = settings["projects"][0]["name"]
    path = scripts[0]
    program = _gradle_syntax_program(files[path], path)
    document = {"version": 1, "build_path": path, "program": program, "settings_path": settings["path"], "settings": settings, "project_name": project_name, "owner_name": owner_name, "package": package, "files": files, "inventory": inventory, "file_paths": file_paths, "plugins": [], "repositories": [], "dependencies": {}, "locking": {"all": False, "mode": "DEFAULT"}, "imports": [], "statements": []}
    repositories = document["repositories"]
    for statement in _gradle_dsl_statements(files[path], path, program):
        blocks = statement["blocks"]
        tokens = statement["tokens"]
        block = statement["block"]
        if not blocks:
            if block and tokens in [["plugins"], ["repositories"], ["dependencies"], ["dependencyLocking"]]:
                continue
            if not block and len(tokens) == 2 and tokens[0] == "import":
                if not path.endswith(".kts") or tokens[1] not in ["org.jetbrains.kotlin.gradle.dsl.JvmTarget", "org.jetbrains.kotlin.gradle.dsl.KotlinVersion"]:
                    _gradle_dsl_fail(path, "Unsupported imported symbol: " + " ".join(tokens))
                document["imports"].append(tokens[1])
                continue
            if not path.endswith(".kts") and not block and len(tokens) == 3 and tokens[:2] == ["apply", "plugin:"] and tokens[2].startswith('"'):
                document["plugins"].append({"id": tokens[2][1:], "version": None})
                continue
            document["statements"].append(statement)
        elif blocks == [["plugins"]] and not block:
            version = None
            if "version" in tokens:
                index = tokens.index("version")
                if len(tokens) != index + 2 or not tokens[-1].startswith('"'):
                    _gradle_dsl_fail(path, "Plugin versions must be single literal strings")
                version = tokens[-1][1:]
                tokens = tokens[:index]
            if path.endswith(".kts") and tokens in [["java"], ["`java-library`"]]:
                plugin = "java" if tokens == ["java"] else "java-library"
            else:
                call = _gradle_dsl_call(tokens, path)
                if call[0] not in ["id", "kotlin"]:
                    _gradle_dsl_fail(path, "Unsupported plugin declaration: " + " ".join(tokens))
                plugin = "org.jetbrains.kotlin." + call[1] if call[0] == "kotlin" else call[1]
            document["plugins"].append({"id": plugin, "version": version})
        elif blocks and blocks[0] in [["dependencies"], ["repositories"]] and document["plugins"] and all([plugin["id"] in ["java", "java-library"] for plugin in document["plugins"]]):
            continue
        elif blocks == [["repositories"]]:
            if not block and tokens == ["mavenCentral", "(", ")"]:
                repositories.append({"url": "https://repo.maven.apache.org/maven2", "metadata_sources": ["mavenPom"]})
            elif not block and tokens == ["google", "(", ")"]:
                repositories.append({"url": "https://dl.google.com/dl/android/maven2", "metadata_sources": ["mavenPom"]})
            elif block and tokens == ["maven"]:
                repositories.append({})
            else:
                _gradle_dsl_fail(path, "Unsupported repository declaration")
        elif blocks == [["repositories"], ["maven"]] and not block:
            if tokens[:2] == ["url", "="]:
                value = tokens[2:]
            elif tokens[:1] == ["url"]:
                value = tokens[1:]
            else:
                _gradle_dsl_fail(path, "Unsupported Maven repository policy")
            url = value[0][1:] if len(value) == 1 and value[0].startswith('"') else _gradle_dsl_call(value, path)[1] if value[:1] == ["uri"] else None
            if not url or not url.startswith("https://"):
                _gradle_dsl_fail(path, "Maven URL must be an absolute credential-free HTTPS literal")
            if repositories[-1]:
                _gradle_dsl_fail(path, "Repeated Maven URL assignments are unsupported")
            repositories[-1].update(_gradle_repository_policy({"url": url, "metadata_sources": ["mavenPom"]}))
        elif blocks == [["dependencies"]] and not block:
            if not document["plugins"]:
                _gradle_dsl_fail(path, "Apply a supported Java plugin before dependency declarations")
            call = _gradle_dsl_call(tokens, path)
            parts = call[1].split(":")
            if len(parts) != 3 or not all(parts):
                _gradle_dsl_fail(path, "Dependencies require literal group:module:version coordinates")
            document["dependencies"].setdefault(call[0], []).append({"group": parts[0], "module": parts[1], "version": {"requires": parts[2]}})
        elif blocks == [["dependencyLocking"]] and not block:
            if tokens == ["lockAllConfigurations", "(", ")"]:
                document["locking"]["all"] = True
            elif tokens[:2] == ["lockMode", "="] and tokens[2:] in [["LockMode.STRICT"], ["LockMode.DEFAULT"]]:
                document["locking"]["mode"] = tokens[2].split(".")[-1]
            else:
                _gradle_dsl_fail(path, "Unsupported dependency locking policy")
        else:
            document["statements"].append(statement)
    if any([not repository.get("url") for repository in repositories]):
        _gradle_dsl_fail(path, "Every Maven repository must declare one literal URL")
    document["repositories"] = _gradle_settings_repositories(settings, repositories, path)
    return document

def _gradle_owned_declarations(files, configurations, project = False, owner_name = "gradle", package = "", inventory = None):
    document = _gradle_owned_document(files, owner_name, package, inventory)
    if len(document["settings"]["projects"]) != 1 or document["settings"]["projects"][0]["directory"]:
        _gradle_dsl_fail(document["settings_path"], "Multiproject compilation lowering is not implemented; settings descriptors were evaluated without dropping included projects")
    if document["settings"]["projects"][0]["build_file"] != document["build_path"]:
        _gradle_dsl_fail(document["settings_path"], "Selected root build file differs from the captured build script")
    configurations = configurations if configurations != None else ["compileClasspath"]
    path = document["build_path"]
    plugins = [plugin["id"] for plugin in document["plugins"]]
    if document["imports"] or not plugins or any([plugin["id"] not in ["java", "java-library"] or plugin["version"] != None for plugin in document["plugins"]]):
        _gradle_dsl_fail(path, "A supported Java plugin is required; other plugin semantics are not modeled")
    options = _gradle_java_options(document, configurations)
    state = options["configuration_state"]
    declaration = {"version": 1, "requirements": {}, "configuration_attributes": {}, "repositories": document["repositories"], "dependency_locking": {}}
    for name in configurations:
        identity = state["configuration_names"][name]
        configuration = state["configurations"][identity]
        declaration["requirements"][name] = _gradle_java_configuration_dependencies(state, identity)
        attributes = dict(configuration["attributes"])
        if configuration.get("jvm_source"):
            attributes["org.gradle.jvm.version"] = options["jvm_version"] if configuration["jvm_source"] == "main" else options["project_jvm_version"]
        declaration["configuration_attributes"][name] = attributes
        if configuration["locking"]:
            declaration["dependency_locking"][name] = document["locking"]["mode"]
    if project:
        sources = sorted([source for source in document["file_paths"] if source.startswith("src/main/java/") and source.endswith(".java")])
        if any([source.endswith("/module-info.java") for source in sources]):
            _gradle_dsl_fail(path, "Modular Java compilation is unsupported")
        declaration["compilation"] = {"sources": sources, "compiler_args": options["compiler_args"]}
    return declaration

def _gradle_declaration_resolver(ctx):
    attrs = ctx["attr"]
    if attrs.get("lock_proposal"):
        _diagnostic_fail("gradle_native_publication_unsupported", "lock_proposal", "Gradle script-derived source publication is not supported", "Use explicit declared or repository requirements for lock proposals")
    for key in ["requirements", "configuration_attributes", "module_metadata", "pom_metadata", "libraries", "artifacts", "artifact_urls"]:
        if attrs.get(key):
            _diagnostic_fail("gradle_declaration_override_unsupported", key, "Gradle declarations cannot be combined with selection overrides", "Remove the override or use declared/repository metadata mode")
    configurations = attrs.get("configurations") or []
    if not configurations or len(configurations) > 128 or len(_unique(configurations)) != len(configurations):
        _gradle_dsl_fail("configurations", "Choose a bounded distinct list of standard Java classpaths")
    declaration = _gradle_owned_declarations(ctx["files"], configurations, owner_name = ctx["label"]["name"], package = ctx["label"]["package"])
    if declaration["dependency_locking"] and (attrs.get("lockfile") or "gradle.lockfile") != "gradle.lockfile":
        _diagnostic_fail("gradle_native_lockfile_mismatch", "lockfile", "Gradle dependency locking uses the standard gradle.lockfile", "Remove the lockfile override or use explicit repository declarations")
    selection = dict(ctx)
    selected = dict(attrs)
    selected.update({"metadata_mode": "repository", "requirements": declaration["requirements"], "configuration_attributes": declaration["configuration_attributes"], "repositories": declaration["repositories"]})
    selection["attr"] = selected
    selection["_gradle_declaration_inputs"] = sorted(ctx["files"])
    return _gradle_dependencies_resolver(selection)

def _gradle_declarations_impl(ctx):
    files = ctx["attr"].get("declaration_files")
    if files == None:
        prefix = ctx["label"]["package"] + "/" if ctx["label"]["package"] else ""
        files = {source[len(prefix):]: host_file_read(workspace_root() + "/" + source) for source in glob(ctx["srcs"])}
    declaration = _gradle_owned_declarations(files, ctx["attr"]["configurations"], ctx["attr"].get("project_compilation", False), ctx["label"]["name"], ctx["label"]["package"])
    write_path(declare_output("declarations.json"), _json_encode(declaration))
    return {}

gradle_declarations = target_kind(
    docs = "Struo-owned strict Gradle declaration reader. No Gradle or Java process runs during loading; unsupported syntax and plugin semantics fail explicitly.",
    attrs = [
        attr("java_home", "string", docs = "Retained for compatibility; declaration loading does not invoke Java.", configurable = False),
        attr("gradle_home", "string", docs = "Retained for compatibility; declaration loading does not invoke Gradle.", configurable = False),
        attr("project_dir", "string", docs = "Retained for compatibility; Java relative repository URLs resolve against the declaring package.", configurable = False),
        attr("declaration_files", "map<string,string>", docs = "Resolver-owned captured declaration bytes.", configurable = False),
        attr("configurations", "list<string>", required = True, configurable = False),
        attr("project_compilation", "bool", default = "False", docs = "Include the supported JVM compilation model.", configurable = False),
    ],
    providers = ["gradle_declarations"],
    capabilities = [capability("build", ["default"])],
    examples = [example("gradle-declarations-minimal", name = "Read Gradle declarations without Gradle", use_when = "Inspect supported literal Java project declarations without running a native loader.")],
    impl = _gradle_declarations_impl,
)
