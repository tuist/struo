def _gradle_java_configuration_new(state, name, parents = [], attributes = {}, resolvable = True, declarable = True, register = True):
    if type(name) != "string" or not name or len(name) > 256 or any([character in name for character in ["/", "\\", ":", ",", "\n", "\r", "\x00"]]):
        _gradle_dsl_fail(state["path"], "Configuration names must be bounded native names")
    if len(state["configurations"]) >= 1024:
        _gradle_dsl_fail(state["path"], "Configuration graph exceeds 1024 objects")
    if register and name in state["configuration_names"]:
        _gradle_dsl_fail(state["path"], "Configuration already exists: " + name)
    identity = str(len(state["configurations"]))
    configuration = {"name": name, "parents": list(parents), "attributes": dict(attributes), "resolvable": resolvable, "declarable": declarable, "dependencies": [], "locking": state["lock_all"], "defaults": [], "callbacks": [], "realized": False}
    state["configurations"][identity] = configuration
    if register:
        state["configuration_names"][name] = identity
        if declarable:
            state["dependencies"][name] = configuration["dependencies"]
    return _gradle_java_receiver("configuration", identity)

def _gradle_java_configurations_init(state, library):
    for name in ["implementation", "compileOnly", "runtimeOnly", "testImplementation", "testCompileOnly", "testRuntimeOnly"] + (["api", "compileOnlyApi"] if library else []):
        _gradle_java_configuration_new(state, name, resolvable = False)
    inheritance = {"testImplementation": ["implementation"], "testRuntimeOnly": ["runtimeOnly"]}
    if library:
        inheritance.update({"implementation": ["api"], "compileOnly": ["compileOnlyApi"], "testCompileOnly": ["compileOnlyApi"]})
    for name, parents in inheritance.items():
        state["configurations"][state["configuration_names"][name]]["parents"] = [state["configuration_names"][parent] for parent in parents]
    for name, parents, usage, elements in [
        ("compileClasspath", ["compileOnly", "implementation"], "java-api", "classes"),
        ("runtimeClasspath", ["runtimeOnly", "implementation"], "java-runtime", "jar"),
        ("testCompileClasspath", ["testCompileOnly", "testImplementation"], "java-api", "classes"),
        ("testRuntimeClasspath", ["testRuntimeOnly", "testImplementation"], "java-runtime", "jar"),
    ]:
        attributes = {"org.gradle.category": "library", "org.gradle.dependency.bundling": "external", "org.gradle.jvm.environment": "standard-jvm", "org.gradle.libraryelements": elements, "org.gradle.usage": usage}
        result = _gradle_java_configuration_new(state, name, [state["configuration_names"][parent] for parent in parents], attributes, declarable = False)
        state["configurations"][result["name"]]["jvm_source"] = "project" if name.startswith("test") else "main"

def _gradle_java_configuration_lineage(state, identity):
    result = []
    pending = [identity]
    for _ in range(16384):
        if not pending:
            return result
        current = pending.pop()
        if current not in result:
            result.append(current)
            pending.extend(reversed(state["configurations"][current]["parents"]))
    _gradle_dsl_fail(state["path"], "Configuration inheritance exceeds its work budget")

def _gradle_java_configuration_dependencies(state, identity):
    result = []
    seen = {}
    for current in _gradle_java_configuration_lineage(state, identity):
        for dependency in state["configurations"][current]["dependencies"]:
            key = _json_encode(dependency)
            if key not in seen:
                seen[key] = True
                result.append(dependency)
    return result

def _gradle_java_configuration_realize(state, identity):
    for current in _gradle_java_configuration_lineage(state, identity):
        configuration = state["configurations"][current]
        if configuration["realized"]:
            continue
        configuration["realized"] = True
        for effect in configuration["defaults"]:
            if not any([not dependency.get("constraint") for dependency in configuration["dependencies"]]):
                state.update(_gradle_eval_program([], _gradle_java_operation, effect["receiver"], context = state, effects = [effect], deferred_before = 0))
        for effect in configuration["callbacks"]:
            state.update(_gradle_eval_program([], _gradle_java_operation, effect["receiver"], context = state, effects = [effect], deferred_before = 0))

def _gradle_java_configuration_snapshot(state, requested):
    return _json_encode([[name, _gradle_java_configuration_dependencies(state, state["configuration_names"][name]), state["configurations"][state["configuration_names"][name]]["locking"]] for name in requested])

def _gradle_java_configuration_operation(state, mode, receiver, name, args, closure):
    kind = receiver["kind"]
    identity = receiver["name"]
    configuration = state["configurations"].get(identity)
    if mode == "get":
        if kind == "configurationContainer":
            if name in ["create", "getByName", "add"]:
                return _gradle_eval_method(receiver, name)
            if name in ["empty", "parent", "name", "project", "properties", "ext", "extensions", "names", "asMap", "displayName"]:
                _gradle_dsl_fail(state["location"], "Configuration shorthand collides with an object property; use getByName or create")
            if name not in state["configuration_names"] and receiver.get("creating"):
                return _gradle_java_configuration_new(state, name)
            if name in state["configuration_names"]:
                return _gradle_java_receiver("configuration", state["configuration_names"][name])
        if kind == "configuration" and name == "resolutionStrategy":
            return _gradle_java_receiver("resolutionStrategy", identity)
        if kind == "configuration" and name in ["name", "canBeResolved"]:
            return configuration["name" if name == "name" else "resolvable"]
        if kind == "dependencySet" and name == "empty":
            return not any([not dependency.get("constraint") for dependency in configuration["dependencies"]])
        methods = {"configuration": ["extendsFrom", "defaultDependencies", "withDependencies", "copyRecursive"], "resolutionStrategy": ["activateDependencyLocking", "deactivateDependencyLocking"], "dependencySet": ["add"]}
        if name in methods.get(kind, []):
            return _gradle_eval_method(receiver, name)
    if mode == "set" and kind == "configuration" and closure == None:
        if name == "canBeResolved" and type(args[0]) == "bool":
            configuration["resolvable"] = args[0]
            return None
    if mode == "call":
        if kind == "configurationContainer":
            if name == "invoke" and not args:
                _gradle_eval_schedule(state, closure, dict(receiver, creating = True))
                return receiver
            if name == "create" and len(args) == 1:
                result = _gradle_java_configuration_new(state, args[0])
                if closure != None:
                    _gradle_eval_schedule(state, closure, result, [result])
                return result
            if name == "getByName" and len(args) == 1 and args[0] in state["configuration_names"]:
                result = _gradle_java_receiver("configuration", state["configuration_names"][args[0]])
                if closure != None:
                    _gradle_eval_schedule(state, closure, result, [result])
                return result
            if name == "add" and len(args) == 1 and closure == None and type(args[0]) == "dict" and args[0].get("kind") == "configuration":
                value = state["configurations"][args[0]["name"]]
                if value["name"] in state["configuration_names"]:
                    _gradle_dsl_fail(state["location"], "Configuration already exists: " + value["name"])
                state["configuration_names"][value["name"]] = args[0]["name"]
                if value["declarable"]:
                    state["dependencies"][value["name"]] = value["dependencies"]
                return True
        if kind == "configuration":
            if name == "invoke" and not args:
                _gradle_eval_schedule(state, closure, receiver, [receiver])
                return receiver
            if name == "extendsFrom" and args and closure == None:
                if configuration["realized"]:
                    _gradle_dsl_fail(state["location"], "Changing inheritance after dependency realization is unsupported")
                for parent in args:
                    if type(parent) != "dict" or parent.get("kind") != "configuration" or identity in _gradle_java_configuration_lineage(state, parent["name"]):
                        _gradle_dsl_fail(state["location"], "Configuration inheritance must use configuration objects without cycles")
                    if parent["name"] not in configuration["parents"]:
                        configuration["parents"].append(parent["name"])
                return receiver
            if name in ["defaultDependencies", "withDependencies"] and not args and closure != None:
                if configuration["realized"]:
                    _gradle_dsl_fail(state["location"], "Registering dependency callbacks after realization is unsupported")
                target = _gradle_java_receiver("dependencySet", identity)
                configuration["defaults" if name == "defaultDependencies" else "callbacks"].append({"closure": closure, "receiver": target, "arguments": [target]})
                return None
            if name == "copyRecursive" and not args and closure == None:
                if any([state["configurations"][parent]["defaults"] or state["configurations"][parent]["callbacks"] for parent in _gradle_java_configuration_lineage(state, identity)]):
                    _gradle_dsl_fail(state["location"], "Synchronous copies with dependency realization callbacks are unsupported")
                result = _gradle_java_configuration_new(state, configuration["name"] + "Copy", attributes = configuration["attributes"], resolvable = configuration["resolvable"], declarable = configuration["declarable"], register = False)
                copied = state["configurations"][result["name"]]
                copied["locking"] = configuration["locking"]
                if configuration.get("jvm_source"):
                    copied["jvm_source"] = configuration["jvm_source"]
                for dependency in _gradle_java_configuration_dependencies(state, identity):
                    value = dict(dependency, version = dict(dependency["version"]))
                    if value["version"].get("rejects"):
                        value["version"]["rejects"] = list(value["version"]["rejects"])
                    if value.get("excludes"):
                        value["excludes"] = [dict(rule) for rule in value["excludes"]]
                    copied["dependencies"].append(value)
                return result
        if kind == "resolutionStrategy" and not args and closure == None and name in ["activateDependencyLocking", "deactivateDependencyLocking"]:
            configuration["locking"] = name == "activateDependencyLocking"
            return None
        if kind == "dependencySet" and name == "add" and len(args) == 1 and closure == None:
            dependency = _gradle_java_dependency(args[0], state)
            if dependency in configuration["dependencies"]:
                return False
            configuration["dependencies"].append(dependency)
            return True
    _gradle_dsl_fail(state["location"], "Java configuration receiver " + kind + " does not implement " + mode + " " + name)
