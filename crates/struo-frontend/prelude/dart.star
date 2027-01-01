_DART_EXAMPLES = [example("dart-console", name = "Dart console package", use_when = "Analyze, compile and test a Dart package.")]
_PUB_LOCK = "pub"
_DART_MANIFESTS = ["pubspec.yaml", "pubspec.lock", "pubspec_overrides.yaml"]
_DART_TOOL = tool("dart")

def _pub_problem(ctx, code, message, repair):
    label = ctx["label"]
    if struo_lock_request(ctx) != None or any([target["name"] == label["name"] for target in declared_targets(label["package"])]):
        _diagnostic_fail(code, "resolver_inputs", message, repair)
    analysis_warning("Skipping Dart project `" + label["id"] + "`: " + message + " " + repair)
    return {"roots": [], "attrs": {"_default_build": False, "_problem": message + " " + repair}}

def _pub_yaml(path):
    text = host_file_read(workspace_root() + "/" + path, optional = True, capture_errors = True)["value"]
    if text != None and not text.strip() and _basename(path) == "pubspec_overrides.yaml":
        return {}
    return yaml_decode(text, capture_errors = True).get("value") if text != None else None

def _pub_manifest(path):
    manifest = _pub_yaml(path)
    override = path.removesuffix("pubspec.yaml") + "pubspec_overrides.yaml"
    if host_symlink_target(workspace_root() + "/" + override):
        return None, ("pub.symlink", "Symlink at " + override + ".", "Use regular files for pub manifests.")
    if type(manifest) != "dict":
        return None, ("pub.invalid_manifest", "Cannot read `" + path + "` as a YAML mapping.", "Check the YAML in `" + path + "`.")
    if host_file_exists(workspace_root() + "/" + override):
        overrides = _pub_yaml(override)
        if type(overrides) != "dict":
            return None, ("pub.invalid_manifest", "Cannot read `" + override + "` as a YAML mapping.", "Check the override manifest.")
        manifest = dict(manifest)
        for key in ["workspace", "resolution", "dependency_overrides"]:
            if key in overrides:
                manifest[key] = overrides[key]
    return manifest, None

def _pub_public_source(name, spec):
    if any([key not in ["version", "hosted", "path"] for key in spec]) or ("hosted" in spec and "path" in spec):
        return False
    hosted = spec.get("hosted", "https://pub.dev")
    if type(hosted) == "dict":
        if hosted.get("name", name) != name:
            return False
        hosted = hosted.get("url", "https://pub.dev")
    return hosted in ["https://pub.dev", "https://pub.dev/"]

def _pub_link(ctx, path):
    absolute = workspace_root() + "/" + _package_relative(ctx, path)
    if host_symlink_target(absolute):
        return path
    if host_directory_exists(absolute):
        links = walk_symlinks(path)
        if links:
            return links[0].split("\x00")[0]

def _dart_name(name):
    return type(name) == "string" and name and not name[0].isdigit() and all([c.isalnum() or c == "_" for c in name.elems()])

def _pub_sources(patterns):
    return [pattern for pattern in patterns if glob([pattern], symlinks = "reject")]

def _pub_local_directory(prefix, directory, relative):
    if type(relative) != "string" or not relative or relative.startswith("/") or any([c in relative for c in ["\\", ":", "*", "?", "["]]):
        return None
    parts = directory.split("/") if directory else []
    for part in relative.split("/"):
        if part == "..":
            if not parts:
                return None
            parts.pop()
        elif part not in [".", ""]:
            parts.append(part)
            if part in [".struo", ".dart_tool", ".git"] or host_symlink_target(workspace_root() + "/" + prefix + "/".join(parts)):
                return None
    return "/".join(parts)

def _pub_target_name(used, name):
    candidate = name
    for index in range(len(used) + 1):
        if candidate not in used:
            used[candidate] = True
            return candidate
        candidate = "dart." + name + ("." + str(index) if index else "")

def _pub_resolve(ctx):
    locking = struo_lock_request(ctx)
    pins = struo_lock_read(ctx, _PUB_LOCK)
    inputs = [path for path in _DART_MANIFESTS if not pins or path != "pubspec.lock"]
    for path in inputs:
        if _pub_link(ctx, path):
            return _pub_problem(ctx, "pub.symlink", "Symlink at " + path + ".", "Use regular files for pub manifests.")
    paths = glob(["pubspec.yaml"], symlinks = "reject")
    if not paths:
        _diagnostic_fail("pub.manifest_required", "resolver_inputs", "Missing pubspec.yaml.", "Declare pub_workspace at the pub workspace root.")
    default_build = bool(host_which_optional("dart"))
    root, problem = _pub_manifest(paths[0])
    if problem:
        return _pub_problem(ctx, *problem)
    if root.get("resolution") == "workspace":
        return _pub_skip(ctx, "Run Struo at the pub workspace root.")
    members = {"": root}
    base = ctx["label"]["package"]
    prefix = base + "/" if base else ""
    patterns = root.get("workspace") or []
    if type(patterns) != "list":
        return _pub_problem(ctx, "pub.workspace", "Invalid workspace in pubspec.yaml.", "List the workspace package directories.")
    for pattern in patterns:
        if type(pattern) != "string" or not pattern or pattern.startswith("/") or ".." in pattern.split("/") or "\\" in pattern or "[" in pattern or "**" in pattern:
            return _pub_problem(ctx, "pub.member_path", "Invalid pub workspace member.", "List package directories below the workspace root or use a single * wildcard.")
        # A glob alone silently drops member directories that are symlinks.
        parents = [prefix]
        for part in pattern.split("/"):
            if part in ["", "."]:
                continue
            children = []
            for parent in parents:
                entries = [part]
                if "*" in part or "?" in part:
                    entries = [entry for entry in host_read_dir(workspace_root() + "/" + parent) if glob_matches(part, entry)]
                for entry in entries:
                    absolute = workspace_root() + "/" + parent + entry
                    if not host_directory_exists(absolute):
                        continue
                    if host_symlink_target(absolute):
                        return _pub_problem(ctx, "pub.symlink", "Symlink at " + parent + entry + ".", "Use regular directories for workspace members.")
                    children.append(parent + entry + "/")
            parents = children
        paths = [parent + "pubspec.yaml" for parent in parents if host_path_exists(workspace_root() + "/" + parent + "pubspec.yaml")]
        if not paths:
            return _pub_problem(ctx, "pub.member_missing", "No pubspec.yaml matches `" + pattern + "`.", "Check the workspace member paths in pubspec.yaml.")
        for path in paths:
            absolute = workspace_root() + "/" + path
            if host_symlink_target(absolute):
                return _pub_problem(ctx, "pub.symlink", "Symlink at " + path + ".", "Use regular files for pub manifests.")
            member, problem = _pub_manifest(path)
            if problem:
                return _pub_problem(ctx, *problem)
            if member.get("workspace"):
                return _pub_problem(ctx, "pub.nested_workspace", "Nested pub workspace in " + path + ".", "List all members in the root pubspec.yaml instead.")
            members[_parent_dir(path.removeprefix(prefix))] = member

    # Staging only the members would hide a package that shadows the root.
    for directory in members:
        parts = directory.split("/")
        for i in range(1, len(parts)):
            parent = "/".join(parts[:i])
            if parent not in members and host_path_exists(workspace_root() + "/" + prefix + parent + "/pubspec.yaml"):
                return _pub_problem(ctx, "pub.workspace_boundary", parent + "/pubspec.yaml blocks workspace resolution for " + directory + ".", "Include the intervening package as a workspace member or move it outside the member path.")

    owner = ctx["label"]["name"]
    used = {target["name"]: True for target in declared_targets(base)}
    used[owner] = True
    packages = _pub_target_name(used, owner + ".dependencies")
    manifests = _pub_sources(inputs)
    roots = []
    tests = []
    names = {}
    libraries = {}
    requirements = {}
    local = {}
    local_manifests = {}
    overridden = {}
    analysis_paths = []
    for directory, manifest in members.items():
        name = manifest.get("name")
        if not _dart_name(name) or name in names:
            return _pub_problem(ctx, "pub.package_name", "Invalid or duplicate Dart package name: " + str(name), "Give each pubspec.yaml a unique Dart package name.")
        if "flutter" in (manifest.get("environment") or {}):
            return _pub_flutter(ctx)
        names[name] = directory
        start = directory + "/" if directory else ""
        screenshots = manifest.get("screenshots")
        if type(screenshots) == "list":
            for image in screenshots:
                if type(image) == "dict":
                    path = _pub_local_directory(prefix, directory, image.get("path"))
                    if path and host_file_exists(workspace_root() + "/" + prefix + path):
                        analysis_paths.append(path)
        for path in ["lib", "bin", "test", "test_data", "test_fixes", "analysis_options.yaml", "dart_test.yaml", "pubspec_overrides.yaml"]:
            link = _pub_link(ctx, start + path)
            if link:
                return _pub_problem(ctx, "pub.symlink", "Symlink at " + link + ".", "Use regular files for Dart inputs.")
        if directory:
            manifests.extend(_pub_sources([start + "pubspec.yaml", start + "pubspec_overrides.yaml"]))
        replacements = manifest.get("dependency_overrides") or {}
        if type(replacements) != "dict":
            return _pub_problem(ctx, "pub.dependencies", "Invalid dependency_overrides in " + name, "Use a YAML mapping of packages to constraints.")
        if locking != None:
            if directory and manifest.get("resolution") != "workspace":
                _pub_error("Missing resolution: workspace in " + directory + "/pubspec.yaml")
            for child in replacements:
                if child in overridden:
                    _pub_error("Multiple workspace members override " + child)
        overridden.update(replacements)

    for directory, manifest in members.items():
        name = manifest["name"]
        start = directory + "/" if directory else ""
        for group in ["dependencies", "dev_dependencies", "dependency_overrides"]:
            deps = manifest.get(group) or {}
            if type(deps) != "dict":
                return _pub_problem(ctx, "pub.dependencies", "Invalid " + group + " in " + name, "Use a YAML mapping of packages to constraints.")
            for child, spec in deps.items():
                if not _dart_name(child) or child == name:
                    return _pub_problem(ctx, "pub.dependencies", "Invalid dependency name in " + name, "Use a Dart package name.")
                requirements[child] = True
                if group != "dependency_overrides" and child in overridden:
                    # The analyzer still checks the original path in pubspec.yaml.
                    if type(spec) == "dict" and "path" in spec:
                        path = _pub_local_directory(prefix, directory, spec["path"])
                        if path and not _pub_link(ctx, path + "/pubspec.yaml"):
                            analysis_paths.extend(_pub_sources([path + "/pubspec.yaml"]))
                    continue
                if type(spec) != "dict":
                    continue
                if spec.get("sdk") == "flutter":
                    return _pub_flutter(ctx)
                if not _pub_public_source(child, spec):
                    return _pub_problem(ctx, "pub.source", "Unsupported source for `" + child + "`.", "Use public pub.dev dependencies or pub workspace members.")
                if "path" in spec:
                    path = _pub_local_directory(prefix, directory, spec["path"])
                    if path != None and members.get(path, {}).get("name") == child:
                        continue
                    if not path or local.get(child, path) != path or _pub_link(ctx, path + "/pubspec.yaml") or _pub_link(ctx, path + "/lib"):
                        return _pub_problem(ctx, "pub.source", "Invalid path for `" + child + "`.", "Use a single directory inside the pub workspace without symlinks.")
                    if child not in local:
                        local[child] = path
                        source = path + "/pubspec.yaml"
                        data = _pub_yaml(prefix + source)
                        if type(data) != "dict" or data.get("name") != child or type(data.get("dependencies", {})) != "dict":
                            return _pub_problem(ctx, "pub.source", "Cannot load `" + child + "` at " + source, "Check the package name and dependencies.")
                        if child not in overridden and "flutter" in (data.get("environment") or {}):
                            return _pub_flutter(ctx)
                        for dep_name, dep_spec in data.get("dependencies", {}).items():
                            if dep_name in overridden:
                                continue
                            if type(dep_spec) == "dict" and dep_spec.get("sdk") == "flutter":
                                return _pub_flutter(ctx)
                            if type(dep_spec) == "dict" and ("path" in dep_spec or not _pub_public_source(dep_name, dep_spec)):
                                return _pub_problem(ctx, "pub.source", "Unsupported dependency of local package `" + child + "`.", "Use workspace members for nested path dependencies.")
                            requirements[dep_name] = True
                        manifests.append(source)
                        local_manifests[child] = data
                        libraries[child] = _pub_sources([path + "/lib/**/*"])
        libraries[name] = _pub_sources([start + "lib/**/*"])

    external = any([child not in names and child not in local for child in requirements])
    previous = pins or {}
    if not pins and "pubspec.lock" in manifests:
        imported, problem = _pub_validate(_pub_yaml(prefix + "pubspec.lock"), local, importing = locking != None or not external)
        if problem:
            return _pub_problem(ctx, *problem)
        if external:
            previous = {name: {pin["version"]: {"sha256": pin["description"]["sha256"]}} for name, pin in imported.items()}
        else:
            manifests.remove("pubspec.lock")
    if locking != None:
        return _pub_lock(ctx, manifests, previous, locking, members, local_manifests, overridden)
    declared = ctx["attr"].get("sdk_version")
    if declared and declared != _pub_sdk_pin(ctx, pins or {}):
        struo_lock_stale(ctx, _PUB_LOCK, "expected Dart SDK " + declared)
    hosted = _pub_locked_packages(ctx, pins or {})
    if pins:
        for child in local:
            if child in pins:
                struo_lock_stale(ctx, _PUB_LOCK, child + " now uses a local path")
    if not hosted and "pubspec.lock" not in manifests:
        if external:
            return _pub_problem(ctx, "pub.lock_required", "No dependency pins.", "Run `struo lock`.")
        if not root.get("environment"):
            default_build = False
    targets = [{"name": packages, "kind": "pub_dependencies", "srcs": manifests, "attrs": {"_local": local}}]

    for directory, manifest in members.items():
        start = directory + "/" if directory else ""
        name = manifest["name"]
        attrs = {"dir": directory or ".", "_default_build": default_build}
        deps = ["./" + packages]
        sources = list(manifests)
        pending = [name]
        seen = {name: True}
        for _ in range(len(libraries)):
            if not pending:
                break
            current = pending.pop()
            member = members[names[current]] if current in names else local_manifests[current]
            children = (member.get("dependencies") or {}).keys()
            if current == name:
                children.extend((member.get("dev_dependencies") or {}).keys())
                children.extend(overridden.keys())
            # Pub's lock omits edges from hosted packages back to local libraries.
            if any([child not in libraries for child in children]):
                seen = libraries
                break
            for child in children:
                if child not in seen:
                    seen[child] = True
                    pending.append(child)
        for child in seen:
            sources.extend(libraries[child])
        sources.extend(_pub_sources([start + "bin/**/*", start + "analysis_options.yaml", "analysis_options.yaml"]))
        suite = _pub_sources([start + "test/**/*", start + "test_data/**/*", start + "dart_test.yaml", "dart_test.yaml"]) + (ctx["attr"].get("test_data") or [])
        check = _pub_target_name(used, name + ".check")
        targets.append({"name": check, "kind": "dart_package", "srcs": _unique(sources + suite + analysis_paths), "attrs": attrs, "deps": deps})
        roots.append(check)
        for path in glob([start + "bin/*.dart"], symlinks = "reject"):
            entry = _basename(path).removesuffix(".dart")
            binary = name + "." + entry
            if binary in [check, name + ".test", packages, owner]:
                binary = name + ".bin." + entry
            binary = _pub_target_name(used, binary)
            targets.append({"name": binary, "kind": "dart_binary", "srcs": _unique(sources), "attrs": dict(attrs, entry = "bin/" + _basename(path)), "deps": deps})
            roots.append(binary)
        if glob([start + "test/**/*_test.dart"], symlinks = "reject"):
            if _pub_link(ctx, start + "example"):
                return _pub_problem(ctx, "pub.symlink", "Symlink in " + start + "example/.", "Use regular files for test examples.")
            suite.extend(_pub_sources([start + "example/**/*.dart", start + "example/pubspec.yaml", start + "test_fixes/**/*"]))
            runner = names.get("test", local.get("test"))
            if runner != None:
                suite.extend(_pub_sources([(runner + "/" if runner else "") + "bin/test.dart"]))
            test = _pub_target_name(used, name + ".test")
            if default_build:
                tests.append(test)
            test_attrs = dict(attrs, cache = name in (ctx["attr"].get("cache_tests") or []), env_inherit = ctx["attr"].get("test_env_inherit") or [])
            targets.append({"name": test, "kind": "dart_test", "srcs": _unique(sources + suite), "attrs": test_attrs, "deps": deps})
    return {"targets": targets, "roots": roots, "attrs": {"_default_build": default_build, "_default_test_roots": tests}}

def _pub_workspace_impl(ctx):
    if ctx["attr"].get("_problem"):
        _diagnostic_fail("pub.unresolved", "resolver_inputs", ctx["attr"]["_problem"], "Check pubspec.yaml and run `struo lock`.")
    return {"label_id": ctx["label"]["id"], "target_kind": "pub_workspace"}

def _pub_validate(lock, local = {}, importing = False):
    packages = lock.get("packages") if type(lock) == "dict" else None
    if type(packages) != "dict":
        return None, ("pub.invalid_lock", "Missing package map in pubspec.lock.", "Regenerate pubspec.lock with `dart pub get`.")
    for name, pin in packages.items():
        description = pin.get("description") if type(pin) == "dict" else None
        if type(description) == "dict" and pin.get("source") == "path" and (importing or (name in local and description == {"path": local[name], "relative": True})):
            continue
        if type(description) != "dict" or pin.get("source") != "hosted" or description.get("url") != "https://pub.dev" or description.get("name") != name:
            return None, ("pub.source", "Unsupported dependency `" + str(name) + "` in pubspec.lock.", "Use pub.dev or include local packages as pub workspace members.")
        version = pin.get("version")
        sha = description.get("sha256")
        if not _dart_name(name) or type(version) != "string" or not version or not all([c.isalnum() or c in ".-+" for c in version.elems()]) or type(sha) != "string" or len(sha) != 64 or not all([c in "0123456789abcdef" for c in sha.elems()]):
            return None, ("pub.invalid_pin", "Invalid pub.dev pin for `" + str(name) + "`.", "Regenerate pubspec.lock with `dart pub get`.")
    return {name: pin for name, pin in packages.items() if pin["source"] == "hosted"}, None

def _pub_sdk_pin(ctx, pins):
    if "dart-sdk" not in pins:
        return ""
    tables = pins["dart-sdk"]
    if len(tables) != 1 or tables.values()[0] or not _pub_version(tables.keys()[0]):
        _diagnostic_fail("lock.stale", "lock", "Expected one Dart SDK version in " + struo_lock_path(ctx, _PUB_LOCK) + "/dart-sdk.toml.", "Run `struo lock --update dart-sdk`.")
    return tables.keys()[0]

def _dart_version(output):
    version = output.partition("Dart SDK version: ")[2].partition(" ")[0]
    if not _pub_version(version):
        _diagnostic_fail("dart.sdk", None, "Cannot read the Dart SDK version.", "Check `dart --version` on PATH.")
    return version

def _pub_locked_packages(ctx, pins):
    packages = {}
    for name, tables in pins.items():
        if name == "dart-sdk":
            continue
        if len(tables) != 1:
            struo_lock_stale(ctx, _PUB_LOCK, "expected one version of " + name)
        for version, fields in tables.items():
            if fields.keys() != ["sha256"]:
                struo_lock_stale(ctx, _PUB_LOCK, "expected a pub.dev checksum for " + name)
            packages[name] = {"version": version, "source": "hosted", "dependency": "transitive", "description": {"name": name, "url": "https://pub.dev", "sha256": fields["sha256"]}}
    _, problem = _pub_validate({"packages": packages})
    if problem:
        struo_lock_stale(ctx, _PUB_LOCK, problem[1])
    return packages

def _pub_flutter(ctx):
    return _pub_problem(ctx, "pub.flutter", "Struo does not support Flutter projects.", "Run `flutter pub get` at the Flutter workspace root and build with Flutter.")

def _pub_skip(ctx, reason):
    if struo_lock_request(ctx) != None:
        if struo_lock_read(ctx, _PUB_LOCK):
            struo_lock_stale(ctx, _PUB_LOCK, reason)
        return {"targets": [{"name": ctx["label"]["name"] + "_proposal", "kind": "lock_proposal", "attrs": {"files": {}, "notes": [reason]}}]}
    return {"roots": [], "attrs": {"_default_build": False}}

def _pub_lock(ctx, manifests, pins, locking, members, paths, overrides):
    proposal = ctx["label"]["name"] + "_proposal"
    roots = {name: [_pub_constraint(spec)] for name, spec in overrides.items()}
    local = {}
    environments = {}
    for manifest in members.values() + paths.values():
        name = manifest["name"]
        if name in local or (name in overrides and name not in paths):
            _pub_error("Cannot replace workspace package " + name)
        local[name] = manifest.get("version", "0.0.0")
        if type(local[name]) != "string" or not _pub_version(local[name]):
            _pub_error("Invalid version for " + name + ": " + str(local[name]))
        if name not in overrides:
            environments[name] = (manifest.get("environment") or {}).get("sdk")
        if "workspace" in manifest or manifest.get("resolution") == "workspace":
            bounds = _pub_range(environments.get(name), sdk = True) or []
            language = max([[0, 0]] + [v[0][:2] for op, v in bounds if op in ["", ">=", ">"]])
            if language < [3, 5]:
                _pub_error(name + " needs a Dart SDK lower bound of 3.5.0 or later for workspaces.")
            if language < [3, 11] and any(["*" in p or "?" in p for p in manifest.get("workspace") or []]):
                _pub_error(name + " needs a Dart SDK lower bound of 3.11.0 or later for workspace globs.")
        for group in (["dependencies"] if name in paths else ["dependencies", "dev_dependencies"]):
            for child, spec in (manifest.get(group) or {}).items():
                if child not in overrides:
                    if child in paths and not (type(spec) == "dict" and "path" in spec):
                        _pub_error(child + " is required from both pub.dev and a local path")
                    roots.setdefault(child, []).append(_pub_constraint(spec))
    updates = {item.partition("@")[0]: item.partition("@")[2] for item in locking["update"]}
    requested = updates.pop("dart-sdk", None)
    sdk = ctx["attr"].get("sdk_version") or requested
    if requested and requested != sdk:
        _diagnostic_fail("dart.sdk", "sdk_version", "Dart " + requested + " conflicts with sdk_version = " + sdk + ".", "Change sdk_version in struo.star and run `struo lock`.")
    if not sdk and requested == None and "*" not in updates:
        sdk = _pub_sdk_pin(ctx, pins)
    if not sdk:
        dart = host_which_optional("dart")
        sdk = _dart_version(host_command([dart, "--version"], merge_stderr = True).strip()) if dart else ""
    args = {
        "name": proposal, "pins": pins, "update": updates, "imported": "pubspec.lock" in manifests,
        "roots": roots, "local": local, "paths": paths.keys(), "overrides": overrides.keys(),
        "sdk": sdk, "environments": environments, "refresh": locking["refresh"], "round": 0, "peak_retries": 0,
    }
    return dict(_pub_propose(args, {}), roots = ["./" + proposal])

def _pub_fetch(args, registry, missing):
    if args["round"] >= 64 or len(registry) + len(missing) > 2048:
        _pub_error("Dart registry discovery exceeded 64 rounds or 2048 packages.")
    targets = []
    read = {}
    pending = {}
    for name in missing[:64]:
        if name and not _dart_name(name):
            _pub_error("Invalid Dart dependency name: " + str(name))
        producer = args["name"] + "_metadata_" + name
        pending[producer] = name
        targets.append({"name": producer, "kind": "pub_dependencies", "attrs": {"_registry": name, "_refresh": args["refresh"]}})
        read["./" + producer] = ["body", "response.json"]
    return {"targets": targets, "deferred": [defer_graph(
        key = args["name"] + "_round_" + str(args["round"]), after = sorted(read), read = read, implementation = "pub_lock_result",
        promises = {args["name"]: "lock_proposal"},
        args = dict(args, pending = pending, registry = json_encode(registry), round = args["round"] + 1),
    )]}

def pub_lock_result(ctx):
    args = dict(ctx["args"])
    registry = json_decode(args.pop("registry"))
    for producer, outputs in ctx["inputs"].items():
        name = args["pending"][producer.rsplit("/", 1)[-1]]
        files = outputs[0]["files"]
        if not name:
            args["sdk"] = json_decode(files["body"])["version"]
            args["latest"] = True
        elif json_decode(files["response.json"])["status"] == "found":
            registry[name] = _pub_releases(args, name, json_decode(files["body"]))
        else:
            registry[name] = {"versions": []}
    return _pub_propose(args, registry)

def _pub_propose(args, registry):
    if not args["sdk"]:
        return _pub_fetch(args, registry, [""])
    sdk = _pub_version(args["sdk"])
    if not sdk:
        _pub_error("Expected an exact Dart SDK version, got " + args["sdk"])
    for name, constraint in args["environments"].items():
        if not _pub_matches(sdk, _pub_range(constraint, sdk = True)):
            _pub_error(name + " requires SDK " + str(constraint) + ", resolving for Dart " + args["sdk"])
    selected, missing, retries = _pub_solve(args, registry)
    args["peak_retries"] = max(args["peak_retries"], retries)
    if missing:
        return _pub_fetch(args, registry, missing)
    entries = [("dart-sdk", args["sdk"], {})]
    for name, version in sorted(selected.items()):
        sha = registry[name]["releases"][version][0]
        if type(sha) != "string" or len(sha) != 64 or not all([c in "0123456789abcdef" for c in sha.elems()]):
            _pub_error("Invalid pub.dev checksum for " + name)
        previous = args["pins"].get(name, {}).get(version)
        if previous != None and previous.get("sha256") != sha:
            _diagnostic_fail("lock.checksum", "lock", "Checksum changed for " + name + "@" + version, "Verify the published archive before changing the pin.")
        entries.append((name, version, {"sha256": sha}))
    for name, version in args["update"].items():
        if version and selected.get(name) != version:
            _pub_error("Could not select " + name + "@" + version)
    notes = ["Used pubspec.lock as the starting resolution. Struo pins now take precedence."] if args["imported"] else []
    if args.get("latest"):
        notes.append("Dart not found on PATH. Resolving for the latest stable SDK, " + args["sdk"] + ".")
    if args["peak_retries"]:
        notes.append("Dart version retries in the busiest resolution round: " + str(args["peak_retries"]))
    return {"targets": [{"name": args["name"], "kind": "lock_proposal", "attrs": {"files": struo_lock_files(entries), "notes": notes}}]}

def _pub_dependencies_impl(ctx):
    if ctx["attr"].get("_refresh"):
        name = ctx["attr"]["_registry"]
        url = "https://pub.dev/api/packages/" + name if name else "https://storage.googleapis.com/dart-archive/channels/stable/release/latest/VERSION"
        fetch_response(url = url, destination = declare_output("response"), trust_identity = "dart-registry-v1", refresh_identity = ctx["attr"]["_refresh"], max_bytes = 8 * 1024 * 1024, memory_bytes = 128 * 1024 * 1024, allow_not_found = bool(name))
        return {}
    pins = struo_lock_read(ctx, _PUB_LOCK)
    local = ctx["attr"].get("_local") or {}
    if pins or "pubspec.lock" not in ctx["srcs"]:
        packages = _pub_locked_packages(ctx, pins or {})
    else:
        packages, problem = _pub_validate(_pub_yaml(_package_relative(ctx, "pubspec.lock")), local)
        if problem:
            _diagnostic_fail(problem[0], "srcs", problem[1], problem[2])
    cache = ctx["build_dir"] + "/pub-" + content_sha256(json_encode(packages))[:16]
    inputs = []
    for name, pin in packages.items():
        sha = pin["description"]["sha256"]
        key = name + "-" + pin["version"]
        source = cache + "/hosted/pub.dev/" + key
        checksum = cache + "/hosted-hashes/pub.dev/" + key + ".sha256"
        download(urls = ["https://pub.dev/api/archives/" + key + ".tar.gz"], destination = source, integrity = {"sha256": sha}, extract = "tar.gz", display_name = "Fetch " + key)
        write_path(checksum, sha)
        inputs.extend([source, checksum])
    for name, path in local.items():
        data = _pub_yaml(_package_relative(ctx, path + "/pubspec.yaml"))
        packages[name] = {"source": "path", "version": data.get("version", "0.0.0"), "dependency": "transitive", "description": {"path": path, "relative": True}}
    lock = json_encode({"packages": packages}) if pins or "pubspec.lock" not in ctx["srcs"] else None
    return {"label_id": ctx["label"]["id"], "target_kind": "pub_dependencies", "pub_cache": cache, "pub_inputs": inputs, "pub_lock": lock, "dart_sdk": _pub_sdk_pin(ctx, pins or {})}

# Pub writes absolute paths. Generate them in the same action that consumes them.
_DART_RUNNER = '''
import 'dart:convert';
import 'dart:io';

Future<int> dart(List<String> args, String directory) async {
  final child = await Process.start(Platform.resolvedExecutable, args,
      workingDirectory: directory, mode: ProcessStartMode.inheritStdio);
  return child.exitCode;
}

Future<void> main(List<String> arguments) async {
  final stage = arguments[0];
  final files = jsonDecode(File(arguments[1]).readAsStringSync()) as Map;
  for (final file in files.entries) {
    final destination = File('$stage/${file.value}');
    destination.parent.createSync(recursive: true);
    File(file.key).copySync(destination.path);
  }
  final args = arguments.sublist(2);
  final directory = '$stage/${args[0]}';
  exitCode = await dart(['pub', 'get', '--offline', '--enforce-lockfile', '--no-example'], stage);
  if (exitCode != 0) {
    stderr.writeln('Check the Dart SDK and run `struo lock` to reconcile dependencies.');
    return;
  }
  if (args[1] != 'test') {
    exitCode = await dart(args.sublist(1), directory);
    return;
  }
  final target = args[2];
  exitCode = await dart(['test', '--reporter=expanded', '--concurrency=1'], directory);
  final passed = exitCode == 0;
  final status = passed ? 'passed' : 'failed';
  File(args[3]).writeAsStringSync(jsonEncode({
    'schema': 'struo.test_results.v1', 'target': target, 'status': status,
    'runner': {'type': 'dart', 'metadata': {'unit': 'suite'}},
    'summary': {'total': 1, 'passed': passed ? 1 : 0, 'failed': passed ? 0 : 1, 'skipped': 0, 'flaky': 0},
    'cases': [{'id': '$target::suite', 'name': target, 'suite': target, 'status': status,
      'attempts': [{'status': status}], 'runner_metadata': {'unit': 'suite'}}],
    'artifacts': {'logs': [args[4]], 'native_results': []},
  }));
}
'''

def _dart_impl(ctx, kind):
    target = ctx["label"]["id"]
    directory = ctx["attr"].get("dir") or "."
    if directory != "." and any([part in ["", ".", ".."] or ":" in part or "\\" in part for part in directory.split("/")]):
        _diagnostic_fail("dart.directory", "dir", "Invalid package directory.", "Use a directory relative to the pub workspace.")
    provider = {"label_id": target, "target_kind": kind}
    if kind == "dart_binary":
        entry = ctx["attr"]["entry"]
        if not entry.endswith(".dart") or entry.startswith("-") or any([part in ["", ".", ".."] or ":" in part or "\\" in part for part in entry.split("/")]):
            _diagnostic_fail("dart.entry", "entry", "Invalid Dart entry point.", "Name a Dart file relative to the package, such as bin/main.dart.")
        binary = declare_output("bin/" + _basename(entry).removesuffix(".dart") + (".exe" if host_os() == "windows" else ""))
        provider.update({"binary": binary, "default_output": binary})
        provider.update(_struo_executable_fields(binary, os = _struo_normalize_os(host_os()), architecture = _struo_normalize_architecture(host_arch())))
        if ctx["verb"] == "run":
            log = ctx["build_dir"] + "/run/stdout.log"
            run_action(argv = [binary] + ((ctx.get("run") or {}).get("args") or []), inputs = [binary], outputs = [log], stdout = log, stderr = log, cacheable = False, toolchain_identity = "struo.dart.run.v1")
            write_path(ctx["build_dir"] + "/run/run.json", _run_result_json(target))
            return provider
    files = sorted(glob(ctx["srcs"], symlinks = "reject"))
    cacheable = True
    env = {}
    if kind == "dart_test":
        cacheable = ctx["attr"].get("cache", False)
        for name in ctx["attr"].get("env_inherit") or []:
            if not _dart_name(name) or name.upper() in ["HOME", "PUB_CACHE", "DART_SUPPRESS_ANALYTICS"]:
                _diagnostic_fail("dart.environment", "env_inherit", "Invalid or reserved test variable: " + name, "Use a non-secret environment name that does not override Dart setup.")
            value = host_env(name, preserve_absence = True)
            if value != None:
                env[name] = value
        cwd = (ctx["label"]["package"] or ".") if directory == "." else _package_relative(ctx, directory)
        provider = _suite_info(ctx, "dart", files, {"argv": ["dart", "test"], "env": {}, "cwd": cwd})
        provider["test_info"]["execution"]["cacheable"] = cacheable
        provider["test_info"]["configuration"] = {"inherited_environment": content_sha256(json_encode(env))}
        if ctx["verb"] != "test":
            return provider
    dart = _resolve_host_executable("dart")
    if not dart:
        _diagnostic_fail("dart.sdk", None, "Dart SDK not found.", "Install the Dart SDK and put dart on PATH.")
    version = host_command([dart, "--version"], merge_stderr = True).strip()
    deps = ctx["deps"][0]
    expected = deps.get("dart_sdk")
    installed = _dart_version(version) if expected else None
    if expected and installed != expected:
        _diagnostic_fail("dart.sdk", None, "Expected Dart SDK " + expected + ", found " + installed + ".", "Put Dart " + expected + " on PATH. To change the pin, adjust sdk_version in struo.star if declared, then run `struo lock --update dart-sdk`.")
    stage = ctx["scratch_dir"] + "/project"
    package = ctx["label"]["package"]
    layout = {path: path.removeprefix(package + "/" if package else "") for path in files}
    lock = deps.get("pub_lock")
    if lock:
        staged_lock = ctx["scratch_dir"] + "/pubspec.lock"
        write_path(staged_lock, lock)
        layout[staged_lock] = "pubspec.lock"
        files.append(staged_lock)
    if any([".dart_tool" in path.split("/") for path in layout.values()]):
        _diagnostic_fail("dart.reserved_input", "srcs", "Pub owns .dart_tool in the staged project.", "Move test fixtures outside .dart_tool and declare them with test_data.")
    manifest = ctx["scratch_dir"] + "/files.json"
    write_path(manifest, json_encode(layout))
    runner = ctx["scratch_dir"] + "/runner.dart"
    write_path(runner, _DART_RUNNER)
    argv = [dart, execution_path(runner), execution_path(stage), execution_path(manifest), directory]
    options = {}
    if kind == "dart_test":
        results = _test_output_dir(ctx) + "/test_results.json"
        log = _test_output_dir(ctx) + "/dart.log"
        argv.extend(["test", target, execution_path(results), log])
        outputs = [results, log]
        options = {"stdout": log, "stderr": log}
    elif kind == "dart_binary":
        argv.extend(["compile", "exe", entry, "-o", execution_path(binary)])
        outputs = [binary]
    else:
        argv.append("analyze")
        outputs = [declare_output("analysis.log")]
        options = {"stdout": outputs[0]}
    home = ctx["scratch_dir"] + "/home"
    if kind == "dart_test":
        env.setdefault("TMPDIR", execution_path(home))
    env.update({"HOME": execution_path(home), "PUB_CACHE": execution_path(deps.get("pub_cache", home + "/cache")), "DART_SUPPRESS_ANALYTICS": "true"})
    run_action(
        display_name = "Dart " + argv[5] + " · " + target,
        argv = argv,
        env = env, cacheable = cacheable,
        inputs = files + [runner, manifest] + deps.get("pub_inputs", []), outputs = outputs,
        source_files = _action_source_files(files),
        clean_paths = [stage, home] + outputs,
        create_dirs = [stage, home] + _unique([_parent_dir(output) for output in outputs]),
        resources = {"cpu_slots": 1, "memory_bytes": 768 * 1024 * 1024},
        toolchain_identity = "struo.dart.v1\x00" + version,
        **options
    )
    return provider

def _dart_package_impl(ctx):
    return _dart_impl(ctx, "dart_package")

def _dart_binary_impl(ctx):
    return _dart_impl(ctx, "dart_binary")

def _dart_test_impl(ctx):
    return _dart_impl(ctx, "dart_test")

_DART_DEFAULT = attr("_default_build", "bool", default = "true", docs = "Include in targetless builds when the SDK is available.", configurable = False)
_DART_ATTRS = [attr("dir", "string", default = '"."', docs = "Package directory relative to the pub workspace.", configurable = False), _DART_DEFAULT]
_DART_DEPS = [dep("deps", ["pub_dependencies"], "Verified pub.dev sources.", min_count = 1, max_count = 1)]

pub_workspace = target_kind(
    docs = "Discover Dart packages, command-line programs and tests from pubspec.yaml.",
    lock = _PUB_LOCK,
    attrs = [
        attr("resolver_inputs", "list<string>", default = json_encode(_DART_MANIFESTS), docs = "Pub manifests and lockfile.", configurable = False),
        attr("sdk_version", "string", default = '""', docs = "Exact Dart SDK version to pin instead of selecting one automatically.", configurable = False),
        attr("_problem", "string", default = '""', docs = "Why discovery skipped this project.", configurable = False),
        attr("test_data", "list<string>", default = "[]", docs = "Additional workspace-relative test inputs.", configurable = False),
        attr("cache_tests", "list<string>", default = "[]", docs = "Package names whose tests depend only on declared inputs. Others always run.", configurable = False),
        attr("test_env_inherit", "list<string>", default = "[]", docs = "Non-secret host environment variables to include in test inputs.", configurable = False),
        _DART_DEFAULT,
        attr("_default_test_roots", "list<string>", default = "[]", docs = "Discovered test suites.", configurable = False),
    ],
    deps = [dep("deps", ["dart_package", "dart_binary"], "Package checks and programs.")],
    verbs = [verb("build", [])], examples = _DART_EXAMPLES,
    resolver = _pub_resolve, impl = _pub_workspace_impl,
)

pub_dependencies = target_kind(
    docs = "Resolve pub.dev dependencies during struo lock and verify pinned archives during builds.",
    attrs = [
        attr("_default_build", "bool", default = "false", docs = "Built by Dart consumers.", configurable = False),
        attr("_refresh", "string", default = '""', docs = "Lock request identity.", configurable = False),
        attr("_registry", "string", default = '""', docs = "Package metadata to fetch, or empty for the stable SDK version.", configurable = False),
        attr("_local", "map<string, string>", default = "{}", docs = "Local dependency directories relative to the pub root.", configurable = False),
    ],
    providers = ["pub_dependencies"], verbs = [verb("build", [])],
    examples = _DART_EXAMPLES, impl = _pub_dependencies_impl,
)

dart_package = target_kind(
    docs = "Analyze a locked Dart package.",
    attrs = _DART_ATTRS, deps = _DART_DEPS, providers = ["dart_package"],
    verbs = [verb("build", [])], tools = [_DART_TOOL], examples = _DART_EXAMPLES, impl = _dart_package_impl,
)

dart_binary = target_kind(
    docs = "Compile a Dart entry point to a native host executable.",
    attrs = _DART_ATTRS + [attr("entry", "string", required = True, docs = "Dart entry point relative to dir.", configurable = False)],
    deps = _DART_DEPS, providers = ["dart_binary", "struo_executable"],
    verbs = [verb("build", ["binary"]), verb("run", ["default"], ["binary"])],
    tools = [_DART_TOOL], examples = _DART_EXAMPLES, impl = _dart_binary_impl,
)

dart_test = target_kind(
    docs = "Run dart test as one suite with a normalized result and log.",
    attrs = _DART_ATTRS + [
        attr("cache", "bool", default = "false", docs = "Reuse results only when all suite inputs are declared.", configurable = False),
        attr("env_inherit", "list<string>", default = "[]", docs = "Non-secret host environment variables for the suite.", configurable = False),
    ], deps = _DART_DEPS, providers = ["struo_test_info"],
    verbs = [verb("test", ["default", "test_results", "logs"])],
    tools = [_DART_TOOL], examples = _DART_EXAMPLES, impl = _dart_test_impl,
)

pub = native_project(
    target_kind = "pub_workspace", target_name = "pub", markers = ["pubspec.yaml"],
    docs = "Recognizes Dart packages and pub workspaces.",
    inputs = ["pubspec_overrides.yaml", "pubspec.lock"], manifests = _DART_MANIFESTS + ["**/pubspec.yaml"],
    exclude = _native_project_generated_dirs() + [".dart_tool", ".pub-cache", "build"],
    input_exclude = [".dart_tool", ".pub-cache", "build", ".git"],
    package_claimed_by = ["pub_workspace"],
)
