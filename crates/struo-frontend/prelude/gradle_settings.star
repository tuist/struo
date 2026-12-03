def _gradle_settings_receiver(kind, name = ""):
    return {"_gradle_value": "settings", "kind": kind, "name": name}

def _gradle_settings_directory(path, source):
    if type(path) != "string" or path.startswith("/") or "\\" in path or ":" in path:
        _gradle_dsl_fail(source, "Project directories must remain relative to the captured settings root")
    result = []
    for part in path.split("/"):
        if part in ["", "."]:
            continue
        if part == "..":
            if not result:
                _gradle_dsl_fail(source, "Project directory escapes the captured settings root")
            result.pop()
        else:
            result.append(part)
    return "/".join(result)

def _gradle_settings_include(store, path):
    if type(path) != "string":
        _gradle_dsl_fail(store["path"], "Project includes require evaluated string paths")
    parts = path.removeprefix(":").split(":")
    if not parts or any([part in ["", ".", ".."] or "/" in part or "\\" in part for part in parts]):
        _gradle_dsl_fail(store["path"], "Invalid Gradle project descriptor path")
    for index in range(len(parts)):
        selected = parts[:index + 1]
        identity = ":" + ":".join(selected)
        if identity not in store["projects"]:
            store["projects"][identity] = {"path": identity, "directory": "/".join(selected), "name": selected[-1], "build_file_name": None}

def _gradle_settings_operation(state, mode, receiver, name, args, closure):
    store = state["store"]
    if type(receiver) != "dict" or receiver.get("_gradle_value") != "settings":
        _gradle_dsl_fail(state["location"], "Unsupported settings value operation " + mode + " " + name)
    kind = receiver["kind"]
    selected = receiver["name"]
    if mode == "get":
        if kind == "repositoryModes" and name in ["PREFER_PROJECT", "PREFER_SETTINGS", "FAIL_ON_PROJECT_REPOS"]:
            return _gradle_settings_receiver("repositoryMode", name)
        if kind == "dependencyResolutionManagement" and name == "repositoriesMode":
            return _gradle_settings_receiver("repositoriesMode")
        if kind == "repositoriesMode" and name == "set":
            return _gradle_eval_method(receiver, name)
        if kind == "settings" and name == "rootProject":
            return _gradle_settings_receiver("project", ":")
        if kind == "settings" and name in ["pluginManagement", "dependencyResolutionManagement"]:
            return _gradle_settings_receiver(name)
        if kind in ["pluginManagement", "dependencyResolutionManagement"] and name == "repositories":
            return _gradle_settings_receiver("repositories", kind)
        if kind == "project" and name in ["name", "buildFileName"]:
            return store["projects"][selected][{"projectDir": "directory", "buildFileName": "build_file_name"}.get(name, name)]
        if kind == "maven" and name == "url":
            return store[selected][int(receiver["index"])].get("url")
        methods = {"settings": ["include", "project", "file"], "repositories": ["google", "mavenCentral", "gradlePluginPortal", "maven"], "maven": ["uri"]}
        if name in methods.get(kind, []):
            return _gradle_eval_method(receiver, name)
    if mode == "set":
        if kind == "dependencyResolutionManagement" and name == "repositoriesMode" and len(args) == 1 and type(args[0]) == "dict" and args[0].get("kind") == "repositoryMode":
            store["repositories_mode"] = args[0]["name"]
            return None
        if kind == "project" and name == "name" and selected == ":" and type(args[0]) == "string":
            store["projects"][selected]["name"] = args[0]
            return None
        if kind == "project" and name == "projectDir" and type(args[0]) == "dict" and args[0].get("_gradle_value") == "file":
            store["projects"][selected]["directory"] = args[0]["path"]
            return None
        if kind == "project" and name == "buildFileName" and type(args[0]) == "string" and "/" not in args[0] and "\\" not in args[0] and args[0] not in ["", ".", ".."]:
            store["projects"][selected]["build_file_name"] = args[0]
            return None
        if kind == "maven" and name == "url" and type(args[0]) == "string":
            store[selected][int(receiver["index"])]["url"] = args[0]
            return None
    if mode == "call":
        if kind == "repositoriesMode" and name == "set" and len(args) == 1 and closure == None and type(args[0]) == "dict" and args[0].get("kind") == "repositoryMode":
            store["repositories_mode"] = args[0]["name"]
            return None
        if name == "invoke" and kind in ["pluginManagement", "dependencyResolutionManagement", "repositories"] and not args:
            _gradle_eval_schedule(state, closure, receiver)
            return receiver
        if kind == "settings" and name == "include" and closure == None:
            for path in args:
                _gradle_settings_include(store, path)
            return None
        if kind == "settings" and name == "project" and len(args) == 1 and closure == None:
            path = ":" + args[0].removeprefix(":") if type(args[0]) == "string" else None
            if path not in store["projects"]:
                _gradle_dsl_fail(state["path"], "Project descriptor was not included: " + str(path))
            return _gradle_settings_receiver("project", path)
        if name == "file" and len(args) == 1 and closure == None:
            return {"_gradle_value": "file", "path": _gradle_settings_directory(args[0], state["path"])}
        if kind == "repositories" and name in ["google", "mavenCentral", "gradlePluginPortal"] and not args and closure == None:
            url = {"google": "https://dl.google.com/dl/android/maven2", "mavenCentral": "https://repo.maven.apache.org/maven2", "gradlePluginPortal": "https://plugins.gradle.org/m2"}[name]
            store[selected].append({"url": url, "metadata_sources": ["mavenPom"]})
            return None
        if kind == "repositories" and name == "maven" and not args and closure != None:
            index = len(store[selected])
            store[selected].append({})
            value = dict(_gradle_settings_receiver("maven", selected), index = index)
            _gradle_eval_schedule(state, closure, value)
            return value
        if kind == "maven" and name == "uri" and len(args) == 1 and type(args[0]) == "string" and closure == None:
            return args[0]
    _gradle_dsl_fail(state["location"], "Settings receiver " + kind + " does not implement " + mode + " " + name)

def _gradle_settings_document(files):
    settings = [path for path in ["settings.gradle", "settings.gradle.kts"] if path in files]
    if len(settings) > 1:
        _gradle_dsl_fail("settings.gradle", "Ambiguous settings scripts")
    path = settings[0] if settings else "settings.gradle"
    store = {"path": path, "projects": {":": {"path": ":", "name": None, "directory": "", "build_file_name": None}}, "pluginManagement": [], "dependencyResolutionManagement": [], "repositories_mode": "PREFER_PROJECT"}
    if settings:
        _gradle_eval_program(_gradle_syntax_program(files[path], path), _gradle_settings_operation, _gradle_settings_receiver("settings"), bindings = {"RepositoriesMode": _gradle_settings_receiver("repositoryModes")}, context = {"path": path, "store": store})
    for name in ["pluginManagement", "dependencyResolutionManagement"]:
        if any([not repository.get("url") for repository in store[name]]):
            _gradle_dsl_fail(path, "Every settings Maven repository must declare its URL")
        store[name] = [_gradle_repository_policy(repository) for repository in store[name]]
    for project in store["projects"].values():
        prefix = project["directory"] + "/" if project["directory"] else ""
        filename = project.pop("build_file_name")
        if filename == None:
            filename = "build.gradle" if prefix + "build.gradle" in files else "build.gradle.kts" if prefix + "build.gradle.kts" in files else "build.gradle"
        project["build_file"] = prefix + filename
    return {"path": settings[0] if settings else None, "projects": list(store["projects"].values()), "plugin_repositories": store["pluginManagement"], "dependency_repositories": store["dependencyResolutionManagement"], "repositories_mode": store["repositories_mode"]}

def _gradle_settings_repositories(settings, repositories, path):
    mode = settings["repositories_mode"]
    if repositories and mode == "FAIL_ON_PROJECT_REPOS":
        _gradle_dsl_fail(path, "Settings repositories mode FAIL_ON_PROJECT_REPOS forbids project repository declarations")
    return repositories if repositories and mode == "PREFER_PROJECT" else settings["dependency_repositories"]
