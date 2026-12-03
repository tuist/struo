def _gradle_java_receiver(kind, name = ""):
    return {"_gradle_value": "java", "kind": kind, "name": name}

def _gradle_java_version(value, path):
    if type(value) == "dict" and value.get("_gradle_value") == "java" and value.get("kind") == "javaVersion":
        value = value["name"]
    value = str(value).removeprefix("1.")
    if not value.isdigit() or int(value) not in range(6, 18):
        _gradle_dsl_fail(path, "The Java compiler model supports language versions 6 through 17")
    return int(value)

def _gradle_java_dependency(value, state):
    if type(value) == "dict" and value.get("_gradle_value") == "java" and value.get("kind") == "dependency":
        return value["dependency"]
    if type(value) == "dict" and value.get("_gradle_value") == "java" and value.get("kind") == "catalogLibrary":
        catalog = toml_decode(state["files"]["gradle/libs.versions.toml"])
        return _gradle_catalog_requirement(catalog, value["name"])
    if type(value) != "string":
        _gradle_dsl_fail(state["location"], "Dependency notation must be a coordinate or a supported catalog library")
    parts = value.split(":")
    if len(parts) not in [2, 3] or not all(parts) or any([character in value for character in ["@", "/", "\\", "\n", "\r"]]):
        _gradle_dsl_fail(state["location"], "Dependencies require group:module[:version] coordinates without classifier or artifact overrides")
    return {"group": parts[0], "module": parts[1], "version": {"requires": parts[2]} if len(parts) == 3 else {}}

def _gradle_java_dependency_operation(state, mode, receiver, name, args, closure):
    kind = receiver["kind"]
    if mode == "get":
        if kind == "catalog":
            path = "gradle/libs.versions.toml"
            if path not in state["files"]:
                _gradle_dsl_fail(state["location"], "The libs accessor requires a captured " + path)
            accessor = receiver["name"] + ("." if receiver["name"] else "") + name
            aliases = (toml_decode(state["files"][path]).get("libraries") or {}).keys()
            matching = [alias for alias in aliases if alias.replace("-", ".").replace("_", ".") == accessor]
            if len(matching) == 1:
                return _gradle_java_receiver("catalogLibrary", matching[0])
            if not matching and any([alias.replace("-", ".").replace("_", ".").startswith(accessor + ".") for alias in aliases]):
                return _gradle_java_receiver("catalog", accessor)
            _gradle_dsl_fail(state["location"], "Unknown or ambiguous catalog accessor libs." + accessor)
        if kind == "dependencies" and name == "constraints":
            return _gradle_java_receiver("constraints")
        if kind == "dependency" and name == "version":
            return dict(receiver, kind = "versionConstraint")
        if kind == "dependency" and name == "exclude" and not receiver["dependency"].get("constraint"):
            return _gradle_eval_method(receiver, name)
        if kind == "dependencies" and name == "create":
            return _gradle_eval_method(receiver, name)
        if kind in ["dependencies", "constraints"] and name == "add":
            return _gradle_eval_method(receiver, name)
        if (kind in ["dependencies", "constraints"] and name in state["dependencies"]) or (kind == "versionConstraint" and name in ["require", "strictly", "prefer", "reject"]):
            return _gradle_eval_method(receiver, name)
    if mode == "call":
        if name == "invoke" and kind in ["dependencies", "constraints", "versionConstraint"] and not args:
            _gradle_eval_schedule(state, closure, receiver, [receiver])
            return receiver
        if kind in ["dependencies", "constraints"] and name == "add" and len(args) == 2 and type(args[0]) == "string":
            name, args = args[0], args[1:]
        if kind in ["dependencies", "constraints"] and name in state["dependencies"] and len(args) == 1:
            dependency = _gradle_java_dependency(args[0], state)
            if kind == "constraints":
                dependency["constraint"] = True
            state["dependencies"][name].append(dependency)
            result = dict(_gradle_java_receiver("dependency"), dependency = dependency)
            if closure != None:
                _gradle_eval_schedule(state, closure, result, [result])
            return result
        if kind == "dependencies" and name == "create" and len(args) == 1:
            result = dict(_gradle_java_receiver("dependency"), dependency = _gradle_java_dependency(args[0], state))
            if closure != None:
                _gradle_eval_schedule(state, closure, result, [result])
            return result
        if kind == "dependency" and name == "exclude" and closure == None and not receiver["dependency"].get("constraint"):
            if len(args) != 1 or type(args[0]) != "dict" or args[0].get("_gradle_value") != "namedArguments":
                _gradle_dsl_fail(state["location"], "Dependency exclusions require named group/module arguments")
            rule = args[0]["values"]
            if not rule or any([key not in ["group", "module"] or type(value) != "string" or not value for key, value in rule.items()]):
                _gradle_dsl_fail(state["location"], "Exclusion keys must be group/module with nonempty string values")
            rule = {"group": rule.get("group", "*"), "module": rule.get("module", "*")}
            rules = receiver["dependency"].setdefault("excludes", [])
            if rule not in rules:
                rules.append(dict(rule))
            return receiver
        if kind == "versionConstraint" and closure == None and args and all([type(value) == "string" and value for value in args]):
            version = receiver["dependency"]["version"]
            if name == "reject":
                version["rejects"] = list(args)
                return None
            if len(args) == 1 and name in ["require", "strictly", "prefer"]:
                version.pop("rejects", None)
                if name == "prefer":
                    version["prefers"] = args[0]
                else:
                    version["requires"] = args[0]
                    if name == "strictly":
                        version["strictly"] = args[0]
                    else:
                        version.pop("strictly", None)
                return None
    _gradle_dsl_fail(state["location"], "Java dependency receiver " + kind + " does not implement " + mode + " " + name)

def _gradle_java_operation(state, mode, receiver, name, args, closure):
    store = state["store"]
    if type(receiver) == "dict" and receiver.get("_gradle_value") == "repository":
        return _gradle_repository_operation(state, mode, receiver, name, args, closure)
    if type(receiver) != "dict" or receiver.get("_gradle_value") != "java":
        _gradle_dsl_fail(state["location"], "Unsupported Java value operation " + mode + " " + name)
    kind = receiver["kind"]
    if kind in ["configurationContainer", "configuration", "resolutionStrategy", "dependencySet"]:
        return _gradle_java_configuration_operation(state, mode, receiver, name, args, closure)
    if kind in ["dependencies", "constraints", "dependency", "versionConstraint", "catalog", "catalogLibrary"]:
        return _gradle_java_dependency_operation(state, mode, receiver, name, args, closure)
    if mode == "get":
        if kind == "project" and name in ["java", "tasks", "dependencies", "gradle"]:
            return _gradle_java_receiver(name)
        if kind == "project" and name == "configurations":
            return _gradle_java_receiver("configurationContainer")
        if kind == "project" and name == "repositories":
            return {"_gradle_value": "repository", "kind": "repositories"}
        if kind == "project" and name == "uri":
            return _gradle_eval_method(receiver, name)
        if (kind == "project" and name == "afterEvaluate") or (kind == "gradle" and name == "projectsEvaluated"):
            return _gradle_eval_method(receiver, name)
        if kind == "project" and name == "libs":
            return _gradle_java_receiver("catalog")
        if kind == "tasks" and name == "compileJava":
            if not state["path"].endswith(".kts"):
                _gradle_dsl_fail(state["location"], "Groovy task property access requires synchronous task realization; use tasks.named('compileJava') configuration")
            return _gradle_java_receiver("taskProvider", "compileJava")
        if kind == "java" and name == "toolchain":
            return _gradle_java_receiver("toolchain")
        if kind == "task" and name == "options":
            return _gradle_java_receiver("options")
        if kind == "options" and name == "release":
            return _gradle_java_receiver("property", "release")
        if kind == "options" and name in ["encoding", "debug", "warnings", "deprecation", "verbose"]:
            return store[name]
        if kind in ["project", "java"] and name in ["sourceCompatibility", "targetCompatibility"]:
            return _gradle_java_receiver("javaVersion", store[name] or store["sourceCompatibility"] or 17)
        if kind == "versions" and name in ["VERSION_1_" + str(value) for value in range(6, 11)] + ["VERSION_" + str(value) for value in range(11, 18)]:
            return _gradle_java_receiver("javaVersion", _gradle_java_version(name.removeprefix("VERSION_").replace("_", "."), state["location"]))
        if name in {"tasks": ["named"], "languageVersion": ["of"], "property": ["set", "get", "getOrNull"]}.get(kind, []):
            return _gradle_eval_method(receiver, name)
    if mode == "set" and closure == None:
        if kind in ["project", "java"] and name in ["sourceCompatibility", "targetCompatibility"]:
            store[name] = _gradle_java_version(args[0], state["location"])
            return None
        if kind == "toolchain" and name == "languageVersion":
            if args[0] != 17:
                _gradle_dsl_fail(state["location"], "Only the Java 17 compiler toolchain is modeled; another toolchain cannot be replaced by source compatibility")
            return None
        if kind == "options" and ((name in ["debug", "warnings", "deprecation", "verbose"] and type(args[0]) == "bool") or (name == "encoding" and type(args[0]) == "string" and args[0])):
            store[name] = args[0]
            return None
        if kind == "options" and name == "release" and type(args[0]) == "int":
            store["release"] = _gradle_java_version(args[0], state["location"])
            return None
    if mode == "call":
        if kind == "project" and name == "uri" and len(args) == 1 and closure == None:
            return {"_gradle_value": "uri", "value": _gradle_repository_uri(args[0], state["package"], state["location"])}
        if ((kind == "project" and name == "afterEvaluate") or (kind == "gradle" and name == "projectsEvaluated")) and not args:
            if state.get("lifecycle_closed"):
                _gradle_dsl_fail(state["location"], "Project lifecycle callbacks cannot be registered during dependency or task realization")
            _gradle_eval_schedule(state, closure, _gradle_java_receiver("project"), [receiver], deferred = True, priority = -200 if name == "afterEvaluate" else -100)
            return None
        if name == "invoke" and kind in ["java", "toolchain", "task"] and not args:
            _gradle_eval_schedule(state, closure, receiver)
            return receiver
        if kind == "taskProvider" and name == "invoke" and not args:
            _gradle_eval_schedule(state, closure, _gradle_java_receiver("task", "compileJava"), deferred = True)
            return receiver
        if kind == "tasks" and name == "named" and args == ["compileJava"]:
            if state["path"].endswith(".kts"):
                _gradle_dsl_fail(state["location"], "Kotlin named tasks require a declared JavaCompile type; use the typed tasks.compileJava accessor")
            result = _gradle_java_receiver("taskProvider", "compileJava")
            if closure != None:
                _gradle_eval_schedule(state, closure, _gradle_java_receiver("task", "compileJava"), deferred = True)
            return result
        if kind == "languageVersion" and name == "of" and len(args) == 1 and type(args[0]) == "int" and closure == None:
            return _gradle_java_version(args[0], state["location"])
        if kind == "property" and closure == None:
            if name == "set" and len(args) == 1 and type(args[0]) == "int":
                store[receiver["name"]] = _gradle_java_version(args[0], state["location"])
                return None
            if name in ["get", "getOrNull"] and not args:
                value = store[receiver["name"]]
                if value == None and name == "get":
                    _gradle_dsl_fail(state["location"], "Java compiler property has no value")
                return value
    _gradle_dsl_fail(state["location"], "Java receiver " + kind + " does not implement " + mode + " " + name)

def _gradle_java_options(document, requested):
    store = {"release": None, "sourceCompatibility": None, "targetCompatibility": None, "encoding": "UTF-8", "debug": True, "warnings": True, "deprecation": False, "verbose": False}
    for statement in document["statements"]:
        if statement["blocks"] and statement["blocks"][0] in [["plugins"], ["dependencyLocking"]]:
            _gradle_dsl_fail(document["build_path"], "Unsupported configuration declaration: " + " ".join(statement["tokens"]))
    program = [node for node in document["program"] if not (len(node["tokens"]) == 1 and node["tokens"][0]["text"] in ["plugins", "dependencyLocking"]) and not ([token["text"] for token in node["tokens"][:3]] == ["apply", "plugin", ":"] and len(node["tokens"]) == 4)]
    root = _gradle_java_receiver("project")
    state = {"path": document["build_path"], "store": store, "dependencies": {}, "files": document["files"], "configurations": {}, "configuration_names": {}, "lock_all": document["locking"]["all"], "package": document["package"], "repositories": []}
    _gradle_java_configurations_init(state, "java-library" in [plugin["id"] for plugin in document["plugins"]])
    state = _gradle_eval_program(program, _gradle_java_operation, root, bindings = {"project": root, "libs": _gradle_java_receiver("catalog"), "JavaLanguageVersion": _gradle_java_receiver("languageVersion"), "JavaVersion": _gradle_java_receiver("versions")}, context = state, deferred_before = 0)
    state["lifecycle_closed"] = True
    for name in requested:
        if name not in state["configuration_names"] or not state["configurations"][state["configuration_names"][name]]["resolvable"]:
            _gradle_dsl_fail(document["build_path"], "Choose an existing resolvable Java configuration: " + name)
        _gradle_java_configuration_realize(state, state["configuration_names"][name])
    snapshot = _gradle_java_configuration_snapshot(state, requested)
    state = _gradle_eval_program([], _gradle_java_operation, root, context = state)
    if _gradle_java_configuration_snapshot(state, requested) != snapshot:
        _gradle_dsl_fail(document["build_path"], "Dependencies or locking changed during compiler task realization")
    if any([not repository.get("url") for repository in state["repositories"]]):
        _gradle_dsl_fail(document["build_path"], "Every Maven repository must declare its URL")
    document["repositories"] = _gradle_settings_repositories(document["settings"], [_gradle_repository_policy(repository) for repository in state["repositories"]], document["build_path"])
    release = store["release"]
    source = store["sourceCompatibility"] or 17
    target = store["targetCompatibility"] or source
    argv = ["--release", str(release)] if release != None else ["-source", str(source), "-target", str(target)]
    argv.extend(["-encoding", store["encoding"], "-g" if store["debug"] else "-g:none", "-proc:none"])
    argv.extend([argument for name, argument in [("deprecation", "-deprecation"), ("warnings", "-nowarn"), ("verbose", "-verbose")] if store[name] == (name != "warnings")])
    return {"compiler_args": argv, "jvm_version": release if release != None else target, "project_jvm_version": target, "configuration_state": state}

def _gradle_java_compile_impl(ctx):
    sources = glob(ctx["srcs"])
    if ctx["capability"] == "metadata":
        return {"affected_inputs": sources}
    jars = _collect_transitive(ctx["deps"], "transitive_compile_jars", [])
    java_home = ctx["attr"].get("java_home") or host_env("JAVA_HOME") or _parent_dir(_parent_dir(host_path_canonicalize(_version_manager_tool("javac", host_which("javac")))))
    javac = java_home + "/bin/javac"
    classes = declare_output("classes")
    if sources:
        run_action(
            argv = [javac] + (ctx["attr"].get("compiler_args") or ["-encoding", "UTF-8", "-g", "-proc:none"]) + ["-classpath", (";" if host_os() == "windows" else ":").join(jars), "-sourcepath", "", "-d", classes] + sources,
            inputs = sources + jars,
            outputs = [classes],
            clean_paths = [classes],
            create_dirs = [classes],
            toolchain_identity = javac + "\x00" + host_command([javac, "-version"]).strip(),
            env = {"JAVA_HOME": java_home},
            resources = {"memory_bytes": 512 * 1024 * 1024},
            display_name = "Compile Gradle Java sources",
        )
    else:
        prepare_path(classes, kind = "remove")
        prepare_path(classes, kind = "directory")
    output = declare_output("classes.jar")
    write_archive([_artifact_entry(classes, "", kind = "tree")], output, format = "zip")
    return {"label_id": ctx["label"]["id"], "classes_jar": output, "transitive_compile_jars": [output] + jars, "affected_inputs": sources}

gradle_java_compile = target_kind(
    docs = "Compile a supported Gradle Java source set directly with javac. Produces a classes-only archive, not Gradle's configured JAR or a runtime/test provider.",
    attrs = [
        attr("java_home", "string", docs = "Java compiler home, defaulting to JAVA_HOME or resolved javac.", configurable = False),
        attr("compiler_args", "list<string>", docs = "Compiler options interpreted from the supported Java declaration model.", configurable = False),
    ],
    deps = [dep("deps", ["gradle_classpath"], "Only the source set's compile classpath. Runtime configurations do not block compilation.")],
    providers = ["gradle_compilation"],
    capabilities = [capability("build", ["default"])],
    examples = [example("gradle-java-compile-minimal", name = "Compile Java without Kotlin or Gradle execution", use_when = "Compile Java sources into a classes-only archive with an explicitly declared classpath.")],
    impl = _gradle_java_compile_impl,
)
