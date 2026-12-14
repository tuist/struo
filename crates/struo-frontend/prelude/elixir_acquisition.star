def _mix_hex_validation_source():
    return """
Mix.start()
Mix.Local.append_archives()
[archive, package, version, inner, outer, output] = System.argv()
{:ok, result} = :mix_hex_tarball.unpack({:file, String.to_charlist(archive)}, :none)
for {kind, expected} <- [{:inner_checksum, inner}, {:outer_checksum, outer}] do
  actual = Base.encode16(Map.fetch!(result, kind), case: :lower)
  unless actual == String.downcase(expected), do: raise("Hex #{kind} disagrees with mix.lock for #{package}")
end
metadata = result.metadata
unless metadata["name"] == package and metadata["version"] == version do
  raise "Hex archive identity disagrees with mix.lock"
end
File.write!(output, :json.encode(%{"managers" => metadata["build_tools"] || []}))
"""

def _mix_hex_source_impl(ctx):
    attrs = ctx["attr"]
    archive = declare_output("package.tar")
    envelope = declare_output("envelope")
    source = declare_output("source")
    metadata = declare_output("package.json")
    toolchain = _elixir_mix_toolchain()
    script = ctx["scratch_dir"] + "/validate.exs"
    download(urls = attrs["urls"], destination = archive, integrity = {"sha256": attrs["outer_checksum"]})
    write_path(script, _mix_hex_validation_source())
    run_action(
        argv = [toolchain["elixir"], script, archive, attrs["package"], attrs["version"], attrs["checksum"], attrs["outer_checksum"], metadata],
        inputs = [script, archive],
        outputs = [metadata],
        env = _elixir_action_env_with(ctx, toolchain, {"MIX_ARCHIVES": toolchain["mix_home"] + "/archives"}),
        toolchain_identity = toolchain["identity"] + "\x00hex-validate.v1",
    )
    extract_archive(source = archive, destination = envelope, format = "tar")
    extract_archive(source = envelope + "/contents.tar.gz", destination = source, format = "tar.gz")
    return {"source_root": source}

def _mix_graph_hex_urls(identity, repository):
    if repository.get("error"):
        fail(repository["error"])
    if identity["repository"] != "hexpm":
        fail("Graph acquisition currently requires the public hexpm repository; custom repository trust and credentials must be declared before fetching " + identity["source"])
    filename = identity["package_name"] + "-" + identity["version"] + ".tar"
    urls = ["file://" + repository["cache_home"] + "/packages/hexpm/" + filename]
    if not repository["offline"]:
        urls.append(repository["url"].rstrip("/") + "/tarballs/" + filename)
    return urls

def mix_expand_hex_package(ctx):
    args = ctx["args"]
    source = None
    metadata = None
    for output in ctx["inputs"][ctx["after"][0]]:
        if output["output"].endswith("/source"):
            source = output["output"]
        if "package.json" in output["files"]:
            metadata = json_decode(output["files"]["package.json"])
    if source == None or metadata == None:
        fail("Hex acquisition did not publish its source tree and verified package metadata")
    attrs = dict(args["attrs"], _mix_source_root = _elixir_from_package(ctx, source), _mix_immutable = True)
    if not attrs["_mix_managers"]:
        attrs["_mix_managers"] = metadata["managers"]
    return {"targets": [{
        "name": args["name"],
        "kind": "mix_package",
        "deps": args["deps"],
        "dependencies": {"source": ctx["after"]},
        "srcs": _mix_source_globs(source),
        "attrs": attrs,
    }]}

def _mix_graph_locked_hex(ctx, graph, metadata = None, repository = None, round = 0):
    environment = graph["environments"][ctx["attrs"].get("mix_env") or "prod"]
    declarations = environment["declarations"]
    solution = mix_resolve(declarations, metadata or {}, lock = graph["lock"], lock_text = graph["lockfile"], retained_terms = graph["retained_terms"], mix_env = environment["mix_env"], mix_target = environment["mix_target"], sources = graph.get("sources"))
    if solution["status"] == "sources":
        return _mix_graph_metadata_round(ctx, graph, metadata or {}, repository, round, solution["metadata_requests"], solution["source_declarations"])
    if solution["status"] == "metadata":
        return _mix_graph_metadata_round(ctx, graph, metadata or {}, repository, round, solution["requests"])
    if solution["status"] != "solved":
        fail(solution["message"])
    prefix = ctx["attrs"].get("target_prefix") or "mix"
    targets = []
    deferred = []
    roots = []
    options = solution["declarations"]
    for app, declaration in options.items():
        if declaration.get("compile") not in [None, False]:
            fail("Mix dependency " + app + " uses an unsupported custom compile command; model it with a dedicated target kind")
    skipped = {app: True for app in options if options[app].get("compile") == False}
    umbrella_apps = {}
    if ctx["attrs"].get("_mix_umbrella"):
        umbrella_apps = {
            app: _elixir_workspace_source_root(ctx["label"]["package"], path) + "/mix_application_" + environment["mix_env"]
            for app, path in environment["apps_paths"].items()
            if app not in skipped
        }
    path_apps = {app: True for app in options if (options[app].get("_mix_source_key") or "").startswith("path:") and app not in umbrella_apps}
    mapped = ctx["attrs"].get("path_dependencies") or {}
    for app in mapped:
        if app not in path_apps:
            fail(ctx["label"]["id"] + ": path_dependencies maps `" + app + "`, but that application is not an active Mix path dependency; active path dependencies: " + ", ".join(sorted(path_apps)))
    names = {app: _mix_target_name(prefix, app) for app in solution["dependencies"] if app not in skipped and app not in umbrella_apps and not mapped.get(app)}
    references = {app: "./" + name for app, name in names.items()}
    references.update(umbrella_apps)
    references.update({app: target for app, target in mapped.items() if target and app not in skipped})
    for declaration in declarations:
        if _mix_declaration_active(declaration, environment["mix_env"], environment["mix_target"]) and declaration["app"] in references and declaration["app"] not in umbrella_apps:
            roots.append(references[declaration["app"]])
    if ctx["attrs"].get("_mix_umbrella"):
        roots = [references[app] for app in sorted(references) if app not in umbrella_apps]
    requested = ctx["attrs"].get("roots") or []
    if requested:
        roots = []
        for app in requested:
            if app not in references or app in umbrella_apps:
                fail("Unknown Mix root " + app + "; available roots: " + ", ".join(sorted([name for name in references if name not in umbrella_apps])))
            roots.append(references[app])
    for app in sorted(names):
        environment_attrs = _mix_environment_attributes(options[app])
        dependency_targets = [references[child] for child in solution["dependencies"][app] if child not in skipped]
        source_key = options[app].get("_mix_source_key")
        if source_key:
            source = graph["sources"][source_key]
            source_root = _elixir_from_package(ctx, source["source_root"])
            repository_root = _elixir_from_package(ctx, source["repository_root"]) if source.get("repository_root") else ""
            source_pattern_root = source["source_root"] if source["source_root"].startswith(".struo/") else source_root
            targets.append({"name": names[app], "kind": "mix_package", "srcs": _mix_source_globs(source_pattern_root),
                "deps": dependency_targets,
                "dependencies": {"source": [source["producer"]]} if source.get("producer") else {},
                "attrs": {
                    "app_name": app, "version": source["version"], "mix_env": source["mix_env"],
                    "_dependency_inventory": _mix_dependency_inventory(ctx, _mix_locked_identity(app, source["lock"]), source["lock"][1], options = source["lock"][3]) if source.get("lock") else _dependency_inventory_record(ctx, "mix.v1", "mix", app, source["version"], source = "path:" + source["source_root"]),
                    "env": environment_attrs["env"], "_mix_env_unset": environment_attrs["_mix_env_unset"],
                    "_mix_context_inputs": ctx["attrs"].get("resolver_inputs") or ctx["srcs"],
                    "config": ctx["attrs"].get("config") or [], "consolidate_protocols": False,
                    "_mix_local": not source.get("lock"), "_mix_locked": bool(source.get("lock")), "_mix_immutable": bool(source.get("producer")),
                    "_mix_package_name": app, "_mix_source": source_key, "_mix_source_root": source_root,
                    "_mix_repository_root": repository_root,
                    "srcs_exclude": _mix_package_build_trees(source_root),
                    "_mix_revision": source["lock"][2] if source.get("lock") else "",
                    "_mix_repository": source["lock"][1] if source.get("lock") else "",
                    "_mix_managers": [options[app].get("manager") or source["manager"]],
                    "_mix_manifest": ctx["attrs"].get("manifest") or "mix.exs",
                    "_mix_lockfile": ctx["attrs"].get("lockfile") or "mix.lock",
                    "_mix_root_config_entry": ctx["attrs"].get("config_entry") or "",
                    "_mix_root_config_env": environment["mix_env"],
                    "_mix_root_config_target": environment["mix_target"],
                }})
            continue
        entry = solution["lock"][app]
        identity = _mix_locked_identity(app, entry)
        if not identity["outer_checksum"]:
            return None
        if repository == None:
            return _mix_graph_repository_round(ctx, graph, metadata or {}, round)
        name = names[app]
        fetch_name = name + "-source"
        targets.append({"name": fetch_name, "kind": "mix_hex_source", "attrs": {
            "urls": _mix_graph_hex_urls(identity, repository),
            "package": identity["package_name"], "version": identity["version"],
            "checksum": identity["checksum"], "outer_checksum": identity["outer_checksum"],
        }})
        attrs = {
            "app_name": app,
            "_dependency_inventory": _mix_dependency_inventory(ctx, identity, repository["url"], verified = repository["url"].rstrip("/") == "https://repo.hex.pm"),
            "env": environment_attrs["env"], "_mix_env_unset": environment_attrs["_mix_env_unset"],
            "mix_env": options.get(app, {}).get("env") or ctx["attrs"].get("dependency_mix_env") or "prod",
            "version": identity["version"],
            "config": ctx["attrs"].get("config") or [],
            "consolidate_protocols": False,
            "_mix_locked": True,
            "_mix_package_name": identity["package_name"],
            "_mix_source": identity["source"],
            "_mix_checksum": identity["checksum"],
            "_mix_outer_checksum": identity["outer_checksum"],
            "_mix_revision": "", "_mix_repository": identity["repository"],
            "_mix_managers": [options[app]["manager"]] if options.get(app, {}).get("manager") else identity["managers"] or [],
            "_mix_manifest": ctx["attrs"].get("manifest") or "mix.exs",
            "_mix_lockfile": ctx["attrs"].get("lockfile") or "mix.lock",
            "_mix_root_config_entry": ctx["attrs"].get("config_entry") or "",
            "_mix_root_config_env": environment["mix_env"],
            "_mix_root_config_target": ctx["attrs"].get("config_target") or "host",
        }
        deferred.append(defer_graph(
            key = name + "-compile",
            after = ["./" + fetch_name],
            implementation = "mix_expand_hex_package",
            promises = {name: "mix_package"},
            build_deps = {name: dependency_targets},
            args = {"name": name, "attrs": attrs, "deps": dependency_targets},
            read = {"./" + fetch_name: ["package.json"]},
        ))
    destinations = {app: graph["sources"][options[app]["_mix_source_key"]]["source_root"] for app in options if (options[app].get("_mix_source_key") or "").startswith("path:")}
    result = {"targets": targets, "deferred": deferred, "roots": _unique(roots), "attrs": {"_mix_resolved": True, "_dependency_inventory": _dependency_inventory_record(ctx, "mix.v1"), "_mix_locked_roots": _unique(roots), "_mix_path_destinations": destinations}}
    if round:
        targets.append({"name": prefix + "-resolved", "kind": "mix_resolved_dependencies", "deps": _unique(roots), "attrs": {
            "lock_text": solution["lock_text"], "previous_text": graph["lockfile"],
            "lock_exists": graph.get("lock_exists", True),
            "destination": _package_relative(ctx, ctx["attrs"].get("lockfile") or "mix.lock"),
            "path_destinations": destinations,
            "_mix_publication": _json_encode(graph.get("publication") or {}),
        }})
    return result

def _mix_graph_promises(ctx, prefix):
    promises = {_mix_target_name(prefix, app): "mix_package" for app in ctx["attrs"].get("_mix_promised_apps") or []}
    promises[prefix + "-resolved"] = "mix_resolved_dependencies"
    return promises

def _mix_graph_resolver(ctx):
    if ctx["attrs"].get("graph_file"):
        return None
    manifest = ctx["attrs"].get("manifest") or "mix.exs"
    lockfile = ctx["attrs"].get("lockfile") or "mix.lock"
    if manifest not in ctx["files"]:
        return None
    prefix = ctx["attrs"].get("target_prefix") or "mix"
    patterns = ctx["attrs"].get("resolver_inputs") or ctx["srcs"]
    inputs = glob(patterns, exclude = ["**/" + name + "/**" for name in _MIX_SOURCE_EXCLUDES], symlinks = "reject")
    publication = _mix_publication_snapshot(ctx, inputs, patterns = patterns)
    lock_path = _elixir_workspace_source_root(ctx["label"]["package"], lockfile)
    lock_exists = host_file_exists(workspace_root() + "/" + lock_path)
    if lock_exists and lock_path not in inputs:
        fail("Include the native Mix lockfile in resolver_inputs: " + lockfile)
    if not lock_exists:
        publication = _mix_merge_publication(publication, {"reads": [{"path": lock_path, "expected": {"kind": "absent"}}]})
    name = prefix + "-root-manifest"
    owner = {"label": ctx["label"], "attrs": ctx["attrs"], "srcs": ctx["srcs"]}
    return {"targets": [{"name": name, "kind": "mix_source_metadata", "srcs": [_elixir_from_package(ctx, path) for path in inputs], "attrs": {
        "source_root": _parent_dir(manifest) or ".", "mix_env": ctx["attrs"].get("mix_env") or "prod",
        "mix_target": ctx["attrs"].get("config_target") or "host",
        "_mix_root": True, "_mix_manifest": manifest, "_mix_lockfile": lockfile,
        "_mix_context_inputs": patterns, "_mix_publication": _json_encode(publication),
    }}], "roots": ["./" + prefix + "-resolved"], "attrs": {"_mix_resolved": True, "_mix_locked_roots": ["./" + prefix + "-resolved"]}, "deferred": [defer_graph(
        key = prefix + "-root-resolution", after = ["./" + name],
        implementation = "mix_expand_root_manifest", promises = _mix_graph_promises(ctx, prefix),
        args = {"owner": owner, "publication": publication, "lock_exists": lock_exists},
        read = {"./" + name: ["manifest.json"]},
    )]}

def mix_expand_root_manifest(ctx):
    args = ctx["args"]
    graph = None
    for tree in ctx["inputs"][ctx["after"][0]]:
        if "manifest.json" in tree["files"]:
            graph = json_decode(tree["files"]["manifest.json"])
    if graph == None:
        fail("Mix root manifest action did not publish manifest.json")
    owner = args["owner"]
    manifest = owner["attrs"].get("manifest") or "mix.exs"
    graph["publication"] = args["publication"]
    graph["lock_exists"] = args["lock_exists"]
    ctx = owner
    mix_env = ctx["attrs"].get("mix_env") or "prod"
    environment = graph["environments"][mix_env]
    directory = _elixir_workspace_source_root(ctx["label"]["package"], _parent_dir(manifest) or ".")
    declarations = list(environment["declarations"])
    declarations.extend([{"app": app, "path": path, "env": mix_env} for app, path in environment["apps_paths"].items()])
    environment["declarations"] = _mix_graph_declarations(ctx, declarations, directory, mix_env)
    result = _mix_graph_locked_hex(ctx, graph, round = 1)
    if result == None:
        fail("Mix graph resolution requires authenticated Hex archive checksums")
    return {"targets": result.get("targets") or [], "deferred": result.get("deferred") or []}

def _mix_hex_repository():
    runtime = _elixir_host_runtime()
    home = host_env("HEX_CONFIG_HOME") or host_env("HEX_HOME") or (host_env("HOME") + "/.hex")
    config = home + "/hex.config"
    if host_file_exists(config):
        host_file_sha256(config)
    env = _elixir_action_env(runtime)
    env["HEX_HOME"] = home
    for key in ["HEX_CONFIG_HOME", "HEX_CACHE_HOME", "HEX_DATA_HOME", "HEX_MIRROR_URL", "HEX_MIRROR", "HEX_TRUSTED_MIRROR_URL", "HEX_TRUSTED_MIRROR", "HEX_UNSAFE_REGISTRY", "HEX_NO_VERIFY_REPO_ORIGIN", "HEX_OFFLINE"]:
        value = host_env(key)
        if value:
            env[key] = value
    archives = host_env("MIX_ARCHIVES") or _elixir_probe(runtime, [runtime["elixir"], "-e", "Mix.start()\nIO.write(Mix.path_for(:archives))"], env = env)
    return json_decode(_elixir_probe(runtime, [runtime["elixir"], "-e", """
Mix.start()
Mix.Local.append_archives()
result = try do
  unless Code.ensure_loaded?(Hex.State), do: raise("Hex acquisition requires an installed Hex archive; run mix local.hex")
  {:ok, _} = Application.ensure_all_started(:hex)
  if Hex.State.fetch!(:unsafe_registry) || Hex.State.fetch!(:no_verify_repo_origin) do
    raise "Struo requires Hex registry signature and repository origin verification"
  end
  repo = Hex.Repo.get_repo("hexpm")
  url = URI.parse(repo.url)
  if url.userinfo || url.query || url.fragment, do: raise("Hex repository URL must not contain credentials, query parameters or fragments")
  %{"url" => repo.url, "public_key" => repo.public_key,
    "cache_home" => Hex.State.fetch!(:cache_home), "offline" => !!Hex.State.fetch!(:offline)}
rescue
  error -> %{"error" => Exception.message(error)}
end
IO.binwrite(:json.encode(result))
"""], env = env, inputs = [config, archives]))

def _mix_repository_metadata_impl(ctx):
    policy = _json_encode(_mix_hex_repository())
    write_path(declare_output("repository-" + content_sha256(policy) + ".json"), policy)
    return {}

def _mix_graph_repository_round(ctx, graph, metadata, round):
    prefix = ctx["attrs"].get("target_prefix") or "mix"
    name = prefix + "-repository_policy"
    producer = "./" + name
    return {"targets": [{"name": name, "kind": "mix_repository_metadata"}], "deferred": [defer_graph(
        key = name,
        after = [producer],
        implementation = "mix_expand_hex_resolution",
        promises = _mix_graph_promises(ctx, prefix),
        args = {"owner": ctx, "graph": graph, "metadata": metadata, "repository_producer": _package_relative(ctx, name), "round": round, "source_producers": {}},
        read = {producer: ["repository-*.json"]},
    )]}

def _mix_hex_metadata_source():
    return """
Mix.start()
Mix.Local.append_archives()
[request_file, record_file, output] = System.argv()
request = request_file |> File.read!() |> :json.decode()
package = request["package"]
record = case :mix_hex_registry.unpack_package(File.read!(record_file), "hexpm", package, request["public_key"]) do
  {:ok, record} -> record
  {:error, reason} -> raise "Hex registry verification failed for #{package}: #{inspect(reason)}. The response is retained for this generation. Correct the origin or trust configuration, then change metadata_refresh (refresh_identity on mix_hex_metadata) to request a new response."
end
releases = Map.new(record.releases, fn release ->
  dependencies = Enum.map(release[:dependencies] || [], fn dependency ->
    %{"app" => dependency[:app] || dependency.package,
      "hex" => dependency.package, "repo" => dependency[:repository] || "hexpm",
      "requirement" => dependency.requirement, "optional" => !!dependency[:optional]}
  end)
  {release.version, %{"checksum" => Base.encode16(release.inner_checksum, case: :lower),
    "outer_checksum" => Base.encode16(release.outer_checksum, case: :lower),
    "dependencies" => dependencies, "retired" => release[:retired] != nil}}
end)
File.write!(output, :json.encode(%{"hexpm/" <> package => releases}))
"""

def _mix_hex_metadata_impl(ctx):
    attrs = ctx["attr"]
    response = declare_output("registry-response")
    output = declare_output("metadata.json")
    script = ctx["scratch_dir"] + "/metadata.exs"
    request = ctx["scratch_dir"] + "/request.json"
    home = ctx["scratch_dir"] + "/home"
    toolchain = _elixir_mix_toolchain()
    fetch_response(
        url = attrs["url"].rstrip("/") + "/packages/" + attrs["package"],
        destination = response,
        trust_identity = "hex-registry.v1:" + content_sha256(attrs["public_key"]),
        refresh_identity = attrs.get("refresh_identity") or "initial",
        max_bytes = 16 * 1024 * 1024,
        cache_only = attrs.get("offline", False),
    )
    write_path(script, _mix_hex_metadata_source())
    write_path(request, _json_encode({"package": attrs["package"], "public_key": attrs["public_key"]}))
    run_action(
        argv = [toolchain["elixir"], script, request, response + "/body", output],
        inputs = [script, request, response], outputs = [output],
        create_dirs = [home], clean_paths = [home],
        env = _elixir_action_env_with(ctx, toolchain, {"HOME": home, "MIX_ARCHIVES": toolchain["mix_home"] + "/archives", "HEX_HOME": home, "HEX_OFFLINE": "true"}),
        toolchain_identity = toolchain["identity"] + "\x00hex-registry.v2",
    )
    return {}

def _mix_graph_metadata_round(ctx, graph, metadata, repository, round, requests, source_requests = None):
    if round >= 100:
        fail("Mix metadata discovery round limit exceeded")
    if repository == None and (requests or [identity for identity in (source_requests or {}) if identity.startswith("git:")]):
        return _mix_graph_repository_round(ctx, graph, metadata, round)
    if requests and repository.get("error"):
        fail(repository["error"])
    prefix = ctx["attrs"].get("target_prefix") or "mix"
    targets = []
    after = []
    source_producers = {}
    read = {}
    for identity in requests:
        repo, package = identity.rsplit("/", 1)
        if repo != "hexpm":
            fail("Graph metadata acquisition requires an explicitly declared trust policy for repository " + repo)
        name = prefix + "-metadata-" + content_sha256(identity)[:16]
        after.append("./" + name)
        read["./" + name] = ["metadata.json"]
        targets.append({"name": name, "kind": "mix_hex_metadata", "attrs": {"package": package, "url": repository["url"], "public_key": repository["public_key"], "offline": repository["offline"], "refresh_identity": ctx["attrs"].get("metadata_refresh") or "initial"}})
    for identity, declaration in sorted((source_requests or {}).items()):
        environment_attrs = _mix_environment_attributes(declaration)
        name = prefix + "-manifest-" + content_sha256(identity + _json_encode(_mix_source_context(declaration)))[:16]
        if identity.startswith("git:"):
            selection = _mix_git_selection(declaration, graph["lock"].get(declaration["app"]), (graph.get("git_references") or {}).get(identity))
            name += "-" + selection["revision"][:12] if selection else "-references"
            declaration = dict(declaration, _mix_git_lock = selection["lock"] if selection else None, _mix_git_producer = "./" + name)
            after.append("./" + name)
            read["./" + name] = ["manifest.json", "body"]
            source_producers[_package_relative(ctx, name)] = declaration
            targets.append({"name": name, "kind": "mix_source_metadata", "attrs": {
                "source_root": ".", "mix_env": declaration["env"],
                "env": environment_attrs["env"], "_mix_env_unset": environment_attrs["_mix_env_unset"],
                "mix_target": graph["environments"][ctx["attrs"].get("mix_env") or "prod"]["mix_target"],
                "_mix_git_url": selection["url"] if selection else declaration.get("git") or ("https://github.com/" + declaration["github"] + ".git"),
                "_mix_git_revision": selection["revision"] if selection else "", "_mix_git_subdir": declaration.get("subdir") or "",
                "_mix_git_submodules": bool(declaration.get("submodules")),
                "_mix_source_app": declaration["app"], "_mix_source_manager": declaration.get("manager") or declaration.get("_mix_parent_manager") or "",
                "_mix_git_offline": repository.get("offline", False), "_mix_git_refresh": ctx["attrs"].get("metadata_refresh") or "initial",
            }})
            continue
        after.append("./" + name)
        read["./" + name] = ["manifest.json"]
        source_producers[_package_relative(ctx, name)] = declaration
        source_root = _elixir_from_package(ctx, declaration["_mix_source_root"])
        source_inputs = _mix_workspace_source_inputs({"label": ctx["label"], "attr": {"source_root": source_root, "_mix_context_inputs": ctx["attrs"].get("resolver_inputs") or ctx["srcs"]}})
        publication = _mix_publication_snapshot(ctx, source_inputs, source_root = declaration["_mix_source_root"])
        graph["publication"] = _mix_merge_publication(graph.get("publication") or {}, publication)
        targets.append({"name": name, "kind": "mix_source_metadata", "srcs": _mix_source_globs(source_root), "attrs": {
            "source_root": source_root, "mix_env": declaration["env"], "srcs_exclude": _mix_package_build_trees(source_root),
            "_mix_source_app": declaration["app"], "_mix_source_manager": declaration.get("manager") or declaration.get("_mix_parent_manager") or "",
            "env": environment_attrs["env"], "_mix_env_unset": environment_attrs["_mix_env_unset"],
            "_mix_context_inputs": ctx["attrs"].get("resolver_inputs") or ctx["srcs"],
            "mix_target": graph["environments"][ctx["attrs"].get("mix_env") or "prod"]["mix_target"],
            "_mix_publication": _json_encode(graph["publication"]),
        }})
    return {"targets": targets, "roots": ["./" + prefix + "-resolved"], "attrs": {"_mix_resolved": True, "_mix_locked_roots": ["./" + prefix + "-resolved"]}, "deferred": [defer_graph(
        key = prefix + "-resolve-" + str(round), after = after,
        implementation = "mix_expand_hex_resolution", promises = _mix_graph_promises(ctx, prefix),
        args = {"owner": {"label": ctx["label"], "attrs": ctx["attrs"], "srcs": ctx["srcs"]}, "graph": graph, "metadata": metadata, "repository": repository, "round": round + 1, "source_producers": source_producers},
        read = read,
    )]}

def mix_expand_hex_resolution(ctx):
    args = ctx["args"]
    metadata = dict(args["metadata"])
    graph = dict(args["graph"])
    repository = args.get("repository")
    repository_producer = args.get("repository_producer")
    if repository_producer:
        for tree in ctx["inputs"][repository_producer]:
            name = _basename(tree["output"])
            if name in tree["files"]:
                policy = tree["files"][name]
                if name != "repository-" + content_sha256(policy) + ".json":
                    fail("Mix repository policy content does not match its output name")
                repository = json_decode(policy)
        if repository == None:
            fail("Mix repository verification did not publish a policy")
    sources = dict(graph.get("sources") or {})
    references = dict(graph.get("git_references") or {})
    for producer in sorted(ctx["inputs"]):
        declaration = args["source_producers"].get(producer)
        if declaration and declaration.get("_mix_git_lock"):
            declaration = dict(declaration)
            for tree in ctx["inputs"][producer]:
                if tree["output"].endswith("/source"):
                    declaration["_mix_repository_root"] = tree["output"]
                    declaration["_mix_source_root"] = tree["output"] + ("/" + declaration["subdir"] if declaration.get("subdir") else "")
        for tree in ctx["inputs"][producer]:
            if "metadata.json" in tree["files"]:
                metadata.update(json_decode(tree["files"]["metadata.json"]))
            if tree["output"].endswith("/references") and "body" in tree["files"]:
                references[declaration["_mix_source_key"]] = tree["files"]["body"]
            if tree["output"].endswith("/manifest.json") and "manifest.json" in tree["files"]:
                sources[declaration["_mix_source_key"]] = _mix_graph_read_source(args["owner"], declaration, json_decode(tree["files"]["manifest.json"]))
    graph["sources"] = sources
    graph["git_references"] = references
    result = _mix_graph_locked_hex(args["owner"], graph, metadata, repository, args["round"])
    return {"targets": result.get("targets") or [], "deferred": result.get("deferred") or []}

def _mix_resolved_dependencies_impl(ctx):
    attrs = ctx["attr"]
    lock = declare_output("mix.lock")
    proposal = declare_output("source-update.json")
    write_path(lock, attrs["lock_text"])
    expected = {"kind": "sha256", "digest": content_digest(attrs["previous_text"], "sha256")} if attrs["lock_exists"] else {"kind": "absent"}
    transaction = json_decode(attrs.get("_mix_publication") or "{}")
    transaction["updates"] = [{
        "destination": attrs["destination"], "expected": expected,
        "change": {"kind": "output", "path": "mix.lock", "digest": content_digest(attrs["lock_text"], "blake3")},
    }]
    write_path(proposal, _json_encode(transaction))
    provider = _mix_dependencies_impl(ctx)
    provider["locked"] = True
    provider["path_dependency_destinations"] = attrs.get("path_destinations") or {}
    return provider
