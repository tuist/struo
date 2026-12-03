def _gradle_pom_frame(coordinate, overrides):
    return {"coordinate": coordinate, "overrides": overrides, "key": coordinate + ":" + _json_encode(overrides), "stage": "load"}

def _gradle_pom_profiles(root):
    defaults = []
    absent = []
    for profile in _gradle_pom_child(root, "profiles")["children"]:
        if profile["name"] != "profile":
            continue
        activation = _gradle_pom_child(profile, "activation")
        if _gradle_pom_text(activation, "activeByDefault") == "true":
            defaults.append(profile)
        elif _gradle_pom_text(_gradle_pom_child(activation, "property"), "name").startswith("!"):
            absent.append(profile)
    return absent or defaults

def _gradle_pom_properties(root, overrides):
    own = {node["name"]: node["text"].strip() for node in _gradle_pom_child(root, "properties")["children"]}
    properties = dict(overrides)
    parent = _gradle_pom_child(root, "parent")
    for field in ["groupId", "artifactId", "version"]:
        value = _gradle_pom_text(parent, field)
        if value:
            for prefix in ["parent.", "project.parent."]:
                properties.setdefault(prefix + field, value)
    for key, value in own.items():
        properties.setdefault(key, value)
    for field in ["groupId", "artifactId", "version"]:
        value = _gradle_pom_text(root, field) or (_gradle_pom_text(parent, field) if field != "artifactId" else "")
        if value:
            for prefix in ["project.", "pom.", ""]:
                properties.setdefault(prefix + field, value)
    inherited_overrides = dict(overrides)
    inherited_overrides.update(own)
    return properties, inherited_overrides

def _gradle_pom_effective(ctx, coordinate):
    initial = _gradle_pom_frame(coordinate, {})
    stack = [initial]
    resolved = {}
    observations = {}
    for _ in range(10000):
        if not stack:
            return {"pom": resolved[initial["key"]], "observations": sorted(observations)}
        frame = stack[-1]
        if frame["stage"] == "load":
            path = (ctx["attr"].get("pom_metadata") or {}).get(frame["coordinate"])
            if not path or path not in ctx["files"]:
                return {"error": "Missing declared POM metadata for `" + frame["coordinate"] + "`", "code": "gradle_metadata_missing", "observations": sorted(observations), "coordinate": frame["coordinate"], "descriptor": "component" if frame == initial else "pom"}
            observations[path] = True
            source = ctx["files"][path]
            verified = _gradle_verify_metadata(ctx, frame["coordinate"], ".pom", source)
            if verified.get("error"):
                return verified
            root = _gradle_pom_xml(source)
            if _gradle_pom_redirect(root) and not ctx.get("_gradle_acquiring"):
                return {"error": "POM redirects to Gradle module metadata for `" + frame["coordinate"] + "`", "code": "gradle_metadata_redirect_unresolved"}
            if _gradle_pom_child(_gradle_pom_child(root, "distributionManagement"), "relocation")["children"]:
                return {"error": "POM relocation is not supported", "code": "gradle_pom_rule_unsupported"}
            properties, inherited_overrides = _gradle_pom_properties(root, frame["overrides"])
            profiles = _gradle_pom_profiles(root)
            for profile in profiles:
                properties.update({node["name"]: node["text"].strip() for node in _gradle_pom_child(profile, "properties")["children"]})
            frame.update({"root": root, "profiles": profiles, "properties": properties, "path": path, "stage": "parent"})
            parent = _gradle_pom_child(root, "parent")
            if parent["children"]:
                parent_coordinate = ":".join([_gradle_pom_expand(_gradle_pom_text(parent, field), properties) for field in ["groupId", "artifactId", "version"]])
                if parent_coordinate != frame["coordinate"]:
                    next_frame = _gradle_pom_frame(parent_coordinate, inherited_overrides)
                    frame["parent"] = next_frame["key"]
                    if any([ancestor["coordinate"] == parent_coordinate for ancestor in stack]):
                        return {"error": "POM parent/import cycle at `" + parent_coordinate + "`", "code": "gradle_pom_cycle"}
                    if next_frame["key"] not in resolved:
                        stack.append(next_frame)
                        continue
        if frame["stage"] == "parent":
            parent = resolved.get(frame.get("parent")) or {"properties": {}, "management": {}, "dependencies": {}}
            for key, value in parent["properties"].items():
                frame["properties"].setdefault(key, value)
            properties = frame["properties"]
            root = frame["root"]
            identity = [_gradle_pom_expand(properties.get("project." + field) or "", properties) for field in ["groupId", "artifactId", "version"]]
            if ":".join(identity) != frame["coordinate"]:
                return {"error": "POM identity does not match `" + frame["coordinate"] + "`", "code": "gradle_pom_invalid"}
            management = _gradle_pom_dependencies(_gradle_pom_child(root, "dependencyManagement"), properties)
            for profile in frame["profiles"]:
                management.extend(_gradle_pom_dependencies(_gradle_pom_child(profile, "dependencyManagement"), properties))
            frame.update({"identity": identity, "parent_pom": parent, "local_management": management, "imports": [dep for dep in management if dep["scope"] == "import"], "import_index": 0, "imported": {}, "stage": "imports"})
        if frame["stage"] == "imports":
            if frame["import_index"] < len(frame["imports"]):
                imported = frame["imports"][frame["import_index"]]
                imported_coordinate = ":".join([imported[field] for field in ["groupId", "artifactId", "version"]])
                next_frame = _gradle_pom_frame(imported_coordinate, {})
                if any([ancestor["coordinate"] == imported_coordinate for ancestor in stack]):
                    return {"error": "POM parent/import cycle at `" + imported_coordinate + "`", "code": "gradle_pom_cycle"}
                if next_frame["key"] not in resolved:
                    stack.append(next_frame)
                    continue
                for key, value in resolved[next_frame["key"]]["management"].items():
                    frame["imported"].setdefault(key, value)
                frame["import_index"] += 1
                continue
            parent = frame["parent_pom"]
            management = dict(parent["management"])
            management.update(frame["imported"])
            for dependency in frame["local_management"]:
                management[_gradle_pom_dependency_key(dependency)] = dependency
            dependencies = {_gradle_pom_dependency_key(dep): dep for dep in _gradle_pom_dependencies(frame["root"], frame["properties"])}
            for key, value in parent["dependencies"].items():
                dependencies.setdefault(key, value)
            for profile in frame["profiles"]:
                for dependency in _gradle_pom_dependencies(profile, frame["properties"]):
                    dependencies[_gradle_pom_dependency_key(dependency)] = dependency
            resolved[frame["key"]] = {"identity": frame["identity"], "properties": frame["properties"], "management": management, "dependencies": dependencies, "packaging": _gradle_pom_text(frame["root"], "packaging", "jar"), "path": frame["path"]}
            stack.pop()
    return {"error": "POM model exceeds 10000 evaluation steps", "code": "gradle_pom_limit"}

def _gradle_pom_metadata(ctx, coordinate):
    loaded = _gradle_pom_effective(ctx, coordinate)
    if loaded.get("error"):
        return loaded
    pom = loaded["pom"]
    group, name, version = pom["identity"]
    packaging = pom["packaging"]
    if packaging not in ["jar", "pom"]:
        return {"error": "POM packaging `" + packaging + "` needs its native artifact provider", "code": "gradle_pom_packaging_unsupported"}
    files = [{"name": name + "-" + version + ".jar", "url": name + "-" + version + ".jar"}]
    variants = []
    for usage in ["java-api", "java-runtime"]:
        dependencies = []
        for key, dependency in pom["dependencies"].items():
            managed = pom["management"].get(key) or {}
            scope = dependency["scope"] or managed.get("scope") or "compile"
            if dependency["optional"] or scope in ["provided", "test", "system"] or (usage == "java-api" and scope == "runtime"):
                continue
            if dependency["groupId"] == group and dependency["artifactId"] == name:
                continue
            if dependency["type"] != "jar" or dependency["classifier"]:
                return {"error": "POM dependency type/classifier needs an explicit artifact selection", "code": "gradle_pom_artifact_unsupported"}
            requirement = {"group": dependency["groupId"], "module": dependency["artifactId"], "version": {"requires": dependency["version"] or managed.get("version") or ""}}
            excludes = dependency["excludes"] or managed.get("excludes") or []
            if excludes:
                requirement["excludes"] = excludes
            dependencies.append(requirement)
        variants.append({"name": usage, "attributes": {"org.gradle.usage": usage, "org.gradle.category": "library"}, "dependencies": dependencies, "files": files})
        constraints = [{"group": dep["groupId"], "module": dep["artifactId"], "version": {"requires": dep["version"]}} for dep in pom["management"].values() if dep["scope"] != "import" and (dep["groupId"] != group or dep["artifactId"] != name)]
        variants.append({"name": usage + "-platform", "attributes": {"org.gradle.usage": usage, "org.gradle.category": "platform"}, "dependencyConstraints": constraints, "files": []})
    return {"metadata": {"formatVersion": "1.1", "component": {"group": group, "module": name, "version": version, "attributes": {"org.gradle.status": "integration" if version.endswith("-SNAPSHOT") else "release"}}, "variants": variants}, "path": pom["path"], "observations": loaded["observations"]}
