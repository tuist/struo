def _cargo_graph_name(ctx, value):
    return ctx["label"]["name"] + "_resolve_" + content_sha256(_json_encode(value))[:24]

def _cargo_graph_input(ctx, name):
    for producer, outputs in ctx["inputs"].items():
        if producer.split("/")[-1] == name:
            if len(outputs) != 1:
                fail("Cargo source producer must declare exactly one output")
            return outputs[0]
    fail("missing declared Cargo producer `" + name + "`")

def _cargo_registry_body(ctx, producer):
    files = _cargo_graph_input(ctx, producer)["files"]
    if "cached-index" in files:
        return files["cached-index"]
    return files["body"] if json_decode(files["response.json"])["status"] == "found" else None

_CARGO_SPARSE_CRATES_IO = "https://index.crates.io/"
_CARGO_SPARSE_CACHE_DIRS = ["index.crates.io-1949cf8c6b5b557f", "index.crates.io-6f17d22bba15001f"]

def _cargo_cache_root():
    if host_env("STRUO_CARGO_CACHE") != "1" or host_os() == "windows":
        return ""
    home = host_env("HOME")
    cargo_home = host_env("CARGO_HOME") or (home + "/.cargo" if home else "")
    return cargo_home.rstrip("/") + "/registry" if cargo_home.startswith("/") else ""

def _cargo_cache_index(root, path, name, pins):
    for cache in _CARGO_SPARSE_CACHE_DIRS:
        file = root + "/index/" + cache + "/.cache/" + path
        if not host_file_exists(file):
            continue
        text = host_file_read(file, optional = True, capture_errors = True)["value"]
        if text == None or len(text) > 8 * 1024 * 1024 or not text.startswith("\x03\x02\x00\x00\x00"):
            continue
        # Cargo's sparse cache v3 stores a validator followed by NUL-delimited version/JSON pairs.
        fields = text[5:].split("\x00", 131074)
        if len(fields) % 2 != 0 or fields[-1] != "" or len(fields) >= 131074:
            continue
        rows = {}
        for i in range(1, len(fields) - 1, 2):
            version = fields[i]
            if version not in pins:
                continue
            row = fields[i + 1]
            entry = json_decode(row, capture_errors = True)["value"] if len(row) <= 16384 and "\n" not in row else None
            if version in rows or type(entry) != "dict" or entry.get("vers") != version or entry.get("cksum") != pins[version]:
                rows = {}
                break
            rows[version] = row
        if len(rows) == len(pins):
            body = "\n".join(rows.values())
            if len(body) > 128 * 1024:
                continue
            packages = _cargo_registry_packages(body, _CARGO_CRATES_IO_SOURCES[0], name, max_work = 2000000, compact = True, versions = sorted(pins))
            checksums = {package["version"]: package["checksum"] for package in _cargo_registry_candidates(packages)}
            if checksums == pins:
                return body
    return None

def _cargo_registry_metadata_impl(ctx):
    if ctx["attr"].get("directory") != None:
        return _cargo_directory_metadata_impl(ctx)
    url = ctx["attr"]["url"]
    cache = ctx["attr"].get("cache_root")
    pins = ctx["attr"].get("cache_pins")
    if cache and pins:
        name = url.rsplit("/", 1)[-1]
        body = _cargo_cache_index(cache, _cargo_graph_index_path(name), name, pins)
        if body != None:
            write_path(declare_output("cached-index"), body)
            return {}
    options = {"git_revision": ctx["attr"]["git_revision"]} if ctx["attr"].get("git_revision") != None else {}
    if ctx["attr"].get("git_object_prefix", False):
        options["git_object_prefix"] = True
    # A fetch may buffer a sixteenth of its reservation, so this keeps the
    # 8 MiB bound while admitting twice as many index fetches as the default.
    fetch_response(url = ctx["attr"]["url"], destination = declare_output("response"), trust_identity = "cargo-registry-v1", refresh_identity = ctx["attr"].get("refresh") or "retained-v1", max_bytes = 8 * 1024 * 1024, memory_bytes = _CARGO_INDEX_FETCH_MEMORY, allow_not_found = not ctx["attr"]["url"].startswith("git+"), **options)
    return {}

_CARGO_INDEX_FETCH_MEMORY = 128 * 1024 * 1024

# A registry archive streams to disk while it is hashed and unpacked; its
# reservation bounds the archive's entry metadata, a quarter of it, which
# fits 32768 entries. The default estimate admitted only a few dozen
# downloads at once.
_CARGO_ARCHIVE_DOWNLOAD_MEMORY = 64 * 1024 * 1024

def _cargo_source_impl(ctx):
    output = declare_output("source")
    if ctx["attr"].get("directory") != None:
        return _cargo_directory_source_impl(ctx, output)
    if ctx["attr"].get("revision"):
        git_acquire(url = ctx["attr"]["url"], revision = ctx["attr"]["revision"], destination = output, submodules = "recursive")
    else:
        download(urls = ctx["attr"].get("cache_urls", []) + [ctx["attr"]["url"]], destination = output, integrity = {"sha256": ctx["attr"]["checksum"]}, extract = "tar.gz", strip_components = 1, memory_bytes = _CARGO_ARCHIVE_DOWNLOAD_MEMORY)
    return {"source_root": output, "materialize_before_dependent_analysis": True}

cargo_registry_metadata = target_kind(
    docs = "Bounded registry metadata observation used by Cargo graph resolution.",
    attrs = [attr("url", "string", required = True, configurable = False), attr("directory", "string", docs = "Workspace-relative Cargo directory source, instead of a registry URL.", configurable = False), attr("package_name", "string", docs = "Package name requested from a directory source.", configurable = False), attr("refresh", "string", default = "retained-v1", configurable = False), attr("git_revision", "string", docs = "Cargo-admissible historical Git expression, resolved to an exact commit before source acquisition.", configurable = False), attr("git_object_prefix", "bool", default = "false", docs = "Resolve a hexadecimal revision base as a unique object prefix without reference-name fallback.", configurable = False), attr("cache_root", "string", configurable = False), attr("cache_pins", "map<string, string>", configurable = False)],
    providers = ["cargo_registry_metadata"],
    capabilities = [capability("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Observe registry metadata and acquire a checksum-pinned crate before compiling its consumer.")],
    impl = _cargo_registry_metadata_impl,
)

cargo_source = target_kind(
    docs = "One Cargo source acquired by its native archive checksum or exact Git commit.",
    attrs = [attr("url", "string", required = True, configurable = False), attr("checksum", "string", required = True, configurable = False), attr("directory", "string", docs = "Workspace-relative selected package directory to snapshot for deferred checksum validation.", configurable = False), attr("revision", "string", docs = "Exact Git commit instead of an archive checksum, including recursively pinned Git submodules.", configurable = False), attr("cache_urls", "list<string>", default = "[]", configurable = False)],
    providers = ["cargo_source"],
    capabilities = [capability("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Acquire a checksum-pinned crate as an explicit compiler input.")],
    impl = _cargo_source_impl,
)

def _cargo_graph_definitions_impl(ctx):
    return {}

cargo_graph_definitions = target_kind(
    docs = "Cargo graph definition completion, without compiling declared packages.",
    providers = ["cargo_graph_definitions"],
    capabilities = [capability("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Retain definition completion separately from crate compilation.")],
    impl = _cargo_graph_definitions_impl,
)

# A boundary only demands its crate. Releasing it at the crate's `.rmeta` lets a
# workspace crate start compiling there, as Cargo pipelines it; a consumer that
# needs the full output still waits on its own inputs.
cargo_compile_unit = target_kind(
    docs = "Manifest-ready selected Cargo compile unit, demanded independently of its consumer definition.",
    accepts_ready_dependencies = True,
    deps = [dep("deps", ["rust_crate", "rust_proc_macro"], "The exact selected compile unit.")],
    providers = ["cargo_compile_unit"],
    capabilities = [capability("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Make a selected crate build-reachable before its consumer is ready.")],
    impl = _cargo_graph_definitions_impl,
)

def cargo_graph_definitions_complete(ctx):
    return {"targets": [{"name": ctx["args"]["definitions"], "kind": "cargo_graph_definitions"}]}

def _cargo_graph_registry(ctx, source):
    configuration = _cargo_config_document(ctx)
    sources = configuration.get("source") or {}
    name = "crates-io" if source in _CARGO_CRATES_IO_SOURCES else ""
    if not name:
        matches = [name for name, entry in sources.items() if entry.get("registry") and _cargo_registry_source(entry["registry"]) == source]
        if len(matches) > 1:
            fail("Cargo registry identity has multiple configured source entries")
        name = matches[0] if matches else ""
    seen = {}
    for _ in range(len(sources) + 1):
        entry = sources.get(name) or {}
        replacement = entry.get("replace-with")
        if not replacement:
            if "directory" in entry:
                return "directory+" + _cargo_manifest_path(ctx["label"]["package"], entry["directory"])
            unsupported = [selector for selector in ["directory", "local-registry", "git"] if selector in entry]
            if unsupported:
                fail("unsupported Cargo source replacement `" + name + "`: " + ", ".join(unsupported) + "; Cargo graph acquisition currently requires a sparse registry")
            location = entry.get("registry") or ("sparse+https://index.crates.io/" if source in _CARGO_CRATES_IO_SOURCES else source)
            if not location.startswith("sparse+"):
                return "git+" + location.removeprefix("registry+")
            return location.removeprefix("sparse+").rstrip("/") + "/"
        if replacement in seen or replacement not in sources:
            fail("Cargo source replacement is missing or cyclic: `" + replacement + "`")
        seen[replacement] = True
        name = replacement
    fail("Cargo source replacement did not converge")

def _cargo_graph_index_path(name):
    name = name.lower()
    if not name or any([character not in "abcdefghijklmnopqrstuvwxyz0123456789_-" for character in name.elems()]):
        fail("invalid Cargo registry package name `" + name + "`")
    if len(name) <= 2:
        return str(len(name)) + "/" + name
    if len(name) == 3:
        return "3/" + name[0] + "/" + name
    return name[:2] + "/" + name[2:4] + "/" + name

def _cargo_graph_round(args):
    original = args["ctx"]
    seen = args["seen"]
    packages = args["packages"] + _cargo_registry_candidates(args.get("registry_packages", []))
    available = {}
    for key in seen:
        source, name = json_decode(key)
        available[(None if source.startswith("git+") else name, source)] = True
    answer = _cargo_graph_solve(args, packages, metadata_available = available)
    if args.get("pinned") != None and (answer["status"] not in ["resolved", "needs_metadata"] or (answer["status"] == "resolved" and answer["selection"]["backtracked"])):
        return _cargo_graph_widen(args)
    if answer["status"] not in ["resolved", "needs_metadata"]:
        fail(answer["diagnostic"]["message"])
    if answer["status"] == "resolved":
        return _cargo_graph_acquire(dict(args, packages = packages, registry_packages = []), answer)
    request = answer["request"]
    source = request["source"]
    if source.startswith("git+"):
        key = _json_encode([source, "git"])
        requests = {key: dict(request, git = True, key = key)}
    else:
        requests = {}
        for name in [""] + [item["name"] for item in answer["requests"]]:
            key = _json_encode([source, name])
            if key not in seen:
                requests[key] = {"source": source, "name": name}

        # A lockfile names the packages a selection reaches, so their indexes
        # are observed together instead of one dependency level per round.
        ahead = {}
        for key in args.get("pinned") or {}:
            if key not in seen and key not in requests:
                pinned_source, pinned_name = json_decode(key)
                if pinned_source == source:
                    ahead[key] = {"source": source, "name": pinned_name}
        if len(seen) + len(requests) + len(ahead) <= 512:
            requests.update(ahead)
    if len(seen) + len(requests) > 512:
        fail("Cargo registry discovery exceeds 512 metadata observations")
    for key in sorted(requests):
        request = requests[key]
        repository = request["source"] if request.get("git", False) else _cargo_graph_registry(original, request["source"])
        if repository.startswith("directory+"):
            return _cargo_directory_round(args, answer["request"], repository.removeprefix("directory+"))
        if repository.startswith("git+"):
            return _cargo_git_round(args, dict(request, key = key), repository)
    targets = []
    read = {}
    pending = []
    cache_root = original.get("_cargo_cache_root")
    cache_pins = {}
    if cache_root and args.get("pinned") != None:
        for package in args["locked"]:
            if package["source"] in _CARGO_CRATES_IO_SOURCES and package["checksum"]:
                cache_pins.setdefault(package["name"], {})[package["version"]] = package["checksum"]
    for key in sorted(requests):
        request = requests[key]
        name = _cargo_graph_name(original, ["index", request["source"], request["name"]])
        base = _cargo_graph_registry(original, request["source"])
        path = _cargo_graph_index_path(request["name"]) if request["name"] else "config.json"
        attrs = {"url": base + path, "refresh": _rust_attr(original, "metadata_refresh", "retained-v1")}
        pins = cache_pins.get(request["name"])
        cached = base == _CARGO_SPARSE_CRATES_IO and request["source"] in _CARGO_CRATES_IO_SOURCES and bool(pins)
        targets.append({"name": name, "kind": "cargo_registry_metadata", "attrs": dict(attrs, cache_root = cache_root, cache_pins = pins) if cached else attrs})
        read["./" + name] = ["body", "response.json", "cached-index"] if cached else ["body", "response.json"]
        pending.append(dict(request, producer = name, uncached = attrs) if cached else dict(request, producer = name))
        seen[key] = True
    next_args = dict(args, pending = pending, round = args["round"] + 1)
    deferred = []
    if args["round"] == 0 and args.get("pinned") != None and args.get("publication") == None:
        next_args["source_sets"] = {consumer["name"]: _cargo_graph_name(original, ["sources", consumer["name"]]) for consumer in args["consumers"]}
        deferred.append(_cargo_locked_sources_request(next_args, read))
    deferred.append(defer_graph(key = _cargo_graph_name(original, ["metadata", args["round"]]), after = sorted(read), read = read, implementation = "cargo_graph_metadata", promises = args["promises"], build_deps = _cargo_graph_committed(next_args), args = next_args))
    return {"targets": targets, "deferred": deferred}

# Each promised target of a workspace package demands that package's locked
# source set, so those sources are acquired while selection is still being
# solved. Every continuation and final definition keeps the edge.
def _cargo_graph_committed(args):
    sets = args.get("source_sets")
    if sets == None:
        return {}
    return {name: ["./" + sets[consumer["name"]]] for consumer in args["consumers"] for name in consumer["promises"]}

def _cargo_graph_source_target(ctx, registry, package):
    url = registry["dl"]
    if "{" not in url:
        url = url.rstrip("/") + "/{crate}/{version}/download"
    prefix = _cargo_graph_index_path(package["name"]).rsplit("/", 1)[0]
    for field, value in [("crate", package["name"]), ("version", package["version"]), ("sha256-checksum", package["checksum"]), ("prefix", prefix), ("lowerprefix", prefix.lower())]:
        url = url.replace("{" + field + "}", value)
    if "{" in url or "}" in url:
        fail("unsupported Cargo registry download placeholder")
    attrs = {"url": url, "checksum": package["checksum"]}
    cache_root = ctx.get("_cargo_cache_root")
    if cache_root and package["source"] in _CARGO_CRATES_IO_SOURCES and url.startswith("https://static.crates.io/"):
        root_url = "file://" + cache_root.replace("%", "%25").replace("#", "%23").replace("?", "%3F").replace("\\", "%5C")
        archive = package["name"] + "-" + package["version"] + ".crate"
        attrs["cache_urls"] = [root_url + "/cache/" + directory + "/" + archive for directory in _CARGO_SPARSE_CACHE_DIRS]
    return {"name": _cargo_graph_name(ctx, ["source", list(_cargo_solver_identity(package)), package["checksum"]]), "kind": "cargo_source", "attrs": attrs}

def cargo_graph_metadata(ctx):
    args = ctx["args"]
    pinned = args.get("pinned")
    for request in args["pending"]:
        text = _cargo_registry_body(ctx, request["producer"])
        if text == None:
            if not request["name"]:
                fail("Cargo registry configuration was not found")
            continue
        if request["name"]:
            versions = pinned.get(_json_encode([request["source"], request["name"]])) if pinned != None else None
            args["registry_packages"].extend(_cargo_registry_packages(text, request["source"], request["name"], max_work = 2000000, compact = True, versions = versions))
        else:
            args["registries"][request["source"]] = json_decode(text)
    args["observed"] = args.get("observed", []) + args["pending"]
    return _cargo_graph_round(args)

def _cargo_graph_solve(args, packages, metadata_available = None):
    # Registry observation already validates requirements, even for versions never tried by the solver.
    return _cargo_resolve_manifest_graph(packages, args["roots"], locked = args["locked"], resolver = args["resolver"], host = args["host"], target = args["target"], dev_units = True, incompatible_rust_versions = args["rust_policy"], rustc_version = args["rustc_version"], max_work = 4000000, metadata_available = metadata_available, validated_registry = True)

# While a lockfile pins a registry package, only the pinned versions of its
# index are read. A selection that takes the first candidate of every request
# is the one the complete index gives, because pinned versions are tried
# first. Any other outcome reads every observed index again in full, so a
# stale lockfile resolves as it does without the shortcut.
def _cargo_graph_pinned(locked):
    pinned = {}
    for package in locked:
        source = package.get("source") or ""
        if source.startswith(("registry+", "sparse+")):
            pinned.setdefault(_json_encode([source, package["name"]]), []).append(package["version"])
    return pinned if pinned else None

def _cargo_graph_widen(args):
    observed = args.get("observed", [])
    targets = []
    pending = []
    for request in observed:
        if "uncached" in request:
            # A local observation contains only locked versions, never the full candidate set.
            name = _cargo_graph_name(args["ctx"], ["index-full", request["source"], request["name"]])
            targets.append({"name": name, "kind": "cargo_registry_metadata", "attrs": request["uncached"]})
            pending.append(dict(request, producer = name))
        else:
            pending.append(request)
    next_args = dict(args, pinned = None, registry_packages = [], observed = [], pending = pending, round = args["round"] + 1)
    if not observed:
        return _cargo_graph_round(next_args)
    read = {"./" + request["producer"]: ["body", "response.json"] for request in pending}
    return {"targets": targets, "deferred": [defer_graph(key = _cargo_graph_name(args["ctx"], ["metadata", args["round"]]), after = sorted(read), read = read, implementation = "cargo_graph_metadata", promises = args["promises"], build_deps = _cargo_graph_committed(args), args = next_args)]}

def _cargo_graph_closure(seeds, edges, budget):
    result = {}
    pending = list(seeds)
    for _ in range(max(0, budget[0]) + 1):
        if not pending:
            return result
        identity = pending.pop()
        if not _cargo_solver_spend(budget, 1):
            break
        if identity not in result:
            result[identity] = True
            pending.extend(edges.get(identity) or [])
    fail("Cargo per-consumer lowering exhausted its work budget")

def _cargo_graph_consumer_lowering(args, answer):
    selection = answer["selection"]["packages"]
    edges = {_cargo_solver_identity(package): [tuple(edge["package"]) for edge in package["dependency_edges"]] for package in selection}
    parents = {}
    for parent, children in edges.items():
        for child in children:
            parents.setdefault(child, []).append(parent)
    budget = [4000000]
    deferred = []
    completed = []
    boundaries = {}
    consumers = []
    selected_units = {(tuple(unit["package"]), unit["context"]): unit for unit in answer["units"]}
    variants = _cargo_host_variants(selected_units, budget)
    dev_variants = _cargo_dev_variants(answer["packages"], answer["build_units"], answer["units"])
    committed = _cargo_graph_committed(args)
    for consumer in args["consumers"]:
        identity = tuple(consumer["identity"])
        host = selected_units.get((identity, "host"))
        target = selected_units.get((identity, "target"))
        promises = dict(consumer["promises"])
        package = [package for package in args["packages"] if _cargo_solver_identity(package) == identity][0]
        if host != None and (args["split_host"] or identity in variants) and not package.get("proc_macro", False):
            library = _cargo_workspace_name(package["name"])
            for name, kind in consumer["promises"].items():
                if kind == "rust_library":
                    promises[library + "-host" + name.removeprefix(library)] = "rust_library"
        examples = _cargo_example_names([package])
        if consumer["name"] and identity in dev_variants:
            for name, kind in list(promises.items()):
                if kind != "rust_test" and name not in examples:
                    promises[name + "-dev"] = kind
        consumers.append(dict(consumer, promises = promises))
    if not any([unit["context"] == "host" for unit in answer["units"]]):
        for unit in answer["units"]:
            identity = tuple(unit["package"])
            if identity[2].startswith("path+"):
                continue
            ready = _cargo_graph_name(args["ctx"], ["compile", list(identity)])
            boundaries[identity] = "./" + ready
            consumers.append({"identity": list(identity), "name": "", "promises": {ready: "cargo_compile_unit"}, "ready": ready})
    prepared = {_cargo_solver_identity(package): package for package in answer["packages"]}
    units = {tuple(unit["package"]): unit for unit in answer["units"] if unit["context"] == "target"}
    build_units = {tuple(unit["package"]): unit for unit in answer["build_units"] if unit["context"] == "target"}
    groups = {}
    for consumer in consumers:
        descendants = _cargo_graph_closure([tuple(consumer["identity"])], edges, budget)
        # Incoming contexts and shared features depend on every ancestor of the emitted closure.
        required = _cargo_graph_closure(descendants, parents, budget)
        acquisitions = [item for item in args["acquisitions"] if tuple(item["identity"]) in required or _rust_attr(args["ctx"], "build_script_sources", {})]
        read = {"./" + item["producer"]: ["Cargo.toml"] + ([".cargo-checksum.json"] if prepared[tuple(item["identity"])].get("_graph_directory") else []) for item in acquisitions}
        identity = tuple(consumer["identity"])
        source = identity[2]
        if source.startswith("path+"):
            source = "path+" + _cargo_workspace_relative_root(args["ctx"], source.removeprefix("path+"))
        gate = _cargo_graph_name(args["ctx"], ["lower", [identity[0], identity[1], source]])
        completed.append("./" + gate)
        promises = dict(consumer["promises"])
        promises[gate] = "cargo_graph_definitions"
        demands = {}
        if "ready" not in consumer:
            for scope, scoped in [("test", units), ("build", build_units)]:
                for edge in (scoped.get(identity) or {}).get("dependencies", []):
                    dependency = prepared[identity]["dependencies"][edge["slot"]]
                    boundary = boundaries.get(tuple(edge["package"]))
                    if boundary != None and dependency.get("cargo_kind") in [None, "normal"]:
                        demands.setdefault(scope, []).append(boundary)
        # Libraries and binaries wait only on what `cargo build` compiles for them.
        examples = _cargo_example_names([prepared[identity]]) if identity in prepared else {}
        build_deps = {name: sorted(_unique(demands.get("test" if kind == "rust_test" or name.endswith("-dev") or name in examples else "build", []))) for name, kind in consumer["promises"].items()}
        build_deps = {name: refs for name, refs in build_deps.items() if refs}
        group = groups.setdefault(_json_encode(sorted(read)), {"read": read, "acquisitions": acquisitions, "promises": {}, "build_deps": {}, "lowerings": []})
        group["promises"].update(promises)
        for name in consumer["promises"]:
            if name in build_deps or name in committed:
                group["build_deps"][name] = build_deps.get(name, []) + committed.get(name, [])
        group["lowerings"].append({"emit": [list(identity) for identity in sorted(descendants)], "consumer": consumer["name"], "gate": gate, "ready": consumer.get("ready"), "unit_identity": consumer["identity"], "demands": build_deps})
    # Consumers that wait on the same archives share one lowering, which
    # solves the graph once and emits each of their slices. Each consumer
    # still waits only on the archives its slice needs.
    for key in sorted(groups):
        group = groups[key]
        gates = sorted([lowering["gate"] for lowering in group["lowerings"]])
        name = gates[0] if len(gates) == 1 else _cargo_graph_name(args["ctx"], ["lower", gates])
        deferred.append(defer_graph(key = name, after = sorted(group["read"]), read = group["read"], implementation = "cargo_graph_lower", promises = group["promises"], build_deps = group["build_deps"], args = dict(args, dev_variants = [list(identity) for identity in sorted(dev_variants)], acquisitions = group["acquisitions"], lowerings = group["lowerings"])))
    deferred.append(defer_graph(key = args["definitions"], after = completed, implementation = "cargo_graph_definitions_complete", promises = {args["definitions"]: "cargo_graph_definitions"}, args = {"definitions": args["definitions"]}))
    return deferred

def _cargo_graph_acquire(args, answer):
    if args.get("publication") != None:
        return _cargo_graph_lock_output(args, answer)
    selected = {_cargo_solver_identity(package): True for package in answer["selection"]["packages"]}
    packages = [_cargo_registry_unpack(package) for package in args["packages"] if _cargo_solver_identity(package) in selected]
    targets = []
    acquisitions = []
    units = {tuple(unit["package"]): True for unit in answer["units"]}
    locked = {_cargo_solver_identity(package): package for package in args["locked"]}
    for package in packages:
        if package.get("workspace_member", False) or package["source"].startswith("path+"):
            continue
        if package["source"].startswith("git+"):
            continue
        pin = locked.get(_cargo_solver_identity(package))
        if pin != None and pin.get("checksum") != None and pin["checksum"] != package["checksum"]:
            fail("Cargo registry checksum disagrees with Cargo.lock for `" + package["name"] + "@" + package["version"] + "`")
        if _cargo_solver_identity(package) not in units:
            continue
        name = _cargo_graph_name(args["ctx"], ["source", list(_cargo_solver_identity(package)), package["checksum"]])
        if package.get("_graph_directory"):
            targets.append({"name": name, "kind": "cargo_source", "attrs": {"url": "", "directory": package["_graph_directory"], "checksum": package["checksum"]}})
            acquisitions.append({"producer": name, "identity": list(_cargo_solver_identity(package))})
            continue
        targets.append(_cargo_graph_source_target(args["ctx"], args["registries"][package["source"]], package))
        acquisitions.append({"producer": name, "identity": list(_cargo_solver_identity(package))})
    args = dict(args, packages = packages, acquisitions = acquisitions, pinned = None, observed = [], pending = [])
    return {"targets": targets, "deferred": _cargo_graph_consumer_lowering(args, answer)}

def cargo_graph_lower(ctx):
    args = ctx["args"]
    acquired = {}
    for acquisition in args["acquisitions"]:
        acquired[tuple(acquisition["identity"])] = (_cargo_graph_input(ctx, acquisition["producer"]), acquisition["producer"])
    packages = []
    producers = {_cargo_solver_identity(package): package["_graph_producer"] for package in args["packages"] if package.get("_graph_producer")}
    for package in args["packages"]:
        source = acquired.get(_cargo_solver_identity(package))
        if source != None:
            output, producer = source
            if package.get("_graph_directory"):
                _cargo_directory_validate(output, package)
            document = toml_decode(output["files"]["Cargo.toml"])
            root = _workspace_absolute(output["output"])
            registries = {name: value["index"] for name, value in (_cargo_config_document(args["ctx"]).get("registries") or {}).items() if value.get("index")}
            readmes = [name for name in _CARGO_DEFAULT_READMES if name in output["entries"] and host_file_exists(root + "/" + name)]
            manifest = _cargo_manifest_package(document, root, registries = registries, files = readmes)
            if manifest["name"] != package["name"] or manifest["version"] != package["version"]:
                fail("Cargo archive manifest disagrees with its selected registry identity")
            targets = _cargo_manifest_targets(manifest, document, output["entries"])
            package = dict(manifest, source = package["source"], dependencies = package["dependencies"], features = package["features"], checksum = package["checksum"], targets = targets, proc_macro = any(["proc-macro" in target["kind"] for target in targets]), _graph_source_root = output["output"])
            producers[_cargo_solver_identity(package)] = producer
        packages.append(package)
    answer = _cargo_graph_solve(args, packages)
    active = {tuple(unit["package"]): True for unit in answer["units"]}
    packages = [package for package in packages if _cargo_solver_identity(package) in active]
    ids = {_cargo_solver_identity(package): _json_encode(list(_cargo_solver_identity(package))) for package in packages}
    units = {(tuple(unit["package"]), unit["context"]): unit for unit in answer["units"]}
    variants = _cargo_host_variants(units, [4000000])
    split_host = args["split_host"] or bool(variants)
    members = [ids[_cargo_solver_identity(package)] for package in packages if package.get("workspace_member", False)]
    metadata = {"packages": [dict(package, id = ids[_cargo_solver_identity(package)], source = None if package["source"].startswith("path+") else package["source"], _graph_host_source_root = _cargo_package_root(package) if package["source"].startswith("path+") else "", _graph_share_host = not args["split_host"] and _cargo_solver_identity(package) not in variants, _graph_member_host = (args["split_host"] or _cargo_solver_identity(package) in variants) and (_cargo_solver_identity(package), "host") in units and not package.get("proc_macro", False)) for package in packages], "_struo_workspace_inputs": args["local"]["manifest_inputs"], "workspace_root": args["local"]["root"], "workspace_members": members, "workspace_default_members": [ids[_cargo_solver_identity(package)] for package in packages if package.get("workspace_member", False) and _parent_dir(package["manifest_path"]) in args["local"]["default_members"]], "resolve": {"nodes": _cargo_local_nodes(answer["packages"], units, ids, "target")}}
    host_metadata = dict(metadata, resolve = {"nodes": _cargo_local_nodes(answer["packages"], units, ids, "host")})
    built = {(tuple(unit["package"]), unit["context"]): unit for unit in answer["build_units"]}
    # Every lowering names the same `-dev` variants as the plan that promised
    # them. Re-solving here sees only the archives this lowering acquired, such
    # as which registry packages are procedural macros, so it can disagree.
    dev_variants = _cargo_dev_variant_keys(metadata["packages"], {ids[tuple(identity)]: True for identity in args["dev_variants"] if tuple(identity) in ids}, _rust_target(args["ctx"]))
    original = args["ctx"]
    lowerings = args.get("lowerings")
    if lowerings == None and args.get("emit") != None:
        lowerings = [{field: args.get(field) for field in ["emit", "consumer", "gate", "ready", "unit_identity", "demands"]}]
    emit_package_ids = None
    if lowerings != None:
        emit_package_ids = {}
        for lowering in lowerings:
            emitted_ids = {ids[tuple(identity)]: True for identity in lowering["emit"] if tuple(identity) in ids}
            lowering["_emitted_ids"] = emitted_ids
            for package in metadata["packages"]:
                if (package["id"] in emitted_ids and package["id"] not in members) or (package["id"] in members and package["name"] == lowering["consumer"]):
                    emit_package_ids[package["id"]] = True
    def emit(metadata, host_metadata):
        resolution = _cargo_metadata_resolution(dict(original, attrs = dict(original["attrs"], split_host_variants = split_host)), metadata, host_metadata, emit_package_ids = emit_package_ids)
        return _cargo_workspace_emit(original, dict(resolution, metadata = metadata, host_metadata = host_metadata, split_host = split_host, emit_package_ids = emit_package_ids))

    emitted = emit(metadata, host_metadata)
    if dev_variants:
        build_targets = emit(dict(metadata, resolve = {"nodes": _cargo_local_nodes(answer["packages"], built, ids, "target")}), dict(metadata, resolve = {"nodes": _cargo_local_nodes(answer["packages"], built, ids, "host")}))["targets"]
        emitted = dict(emitted, targets = _cargo_dev_variant_targets(build_targets, emitted["targets"], dev_variants, _cargo_example_names(metadata["packages"])))
    duplicate_counts = _cargo_duplicate_counts(metadata["packages"], {member: True for member in members})
    # Cargo requires a build script of every package that declares `links`.
    linked = {(_cargo_workspace_name(package["name"]) if package["id"] in members else _cargo_target_name(package, duplicate_counts, _rust_target(original))): True for package in metadata["packages"] if package.get("links")}
    by_name = {_cargo_target_name(package, duplicate_counts, _rust_target(original)): producers.get(_cargo_solver_identity(package)) for package in metadata["packages"] if package.get("source") != None}
    for target in emitted["targets"]:
        producer = by_name.get(target["name"].removesuffix("-dev").removesuffix("-host"))
        if producer:
            target.setdefault("dependencies", {})["source_deps"] = ["./" + producer]
    if lowerings == None:
        return {"targets": _cargo_split_build_scripts(emitted["targets"], linked)}
    committed = _cargo_graph_committed(args)
    package_names = {package["id"]: _cargo_target_name(package, duplicate_counts, _rust_target(original)) for package in metadata["packages"]}
    by_consumer = {}
    for lowering in lowerings:
        by_consumer.setdefault(lowering["consumer"], []).append(lowering)
    selected = {}
    for lowering in lowerings:
        for package_id in lowering["_emitted_ids"]:
            if package_id not in members:
                selected[package_names[package_id]] = True
    targets = []
    emitted_names = {}
    for target in emitted["targets"]:
        package = target["attrs"].get("cargo_package")
        owners = by_consumer.get(package) if package != None else None
        if not owners and target["name"].removesuffix("-dev").removesuffix("-host") not in selected:
            continue
        if owners:
            target.setdefault("dependencies", {})["resolution_deps"] = ["./" + args["definitions"]]
            if target["name"] in committed:
                target["dependencies"]["acquisition_deps"] = committed[target["name"]]
            for lowering in owners:
                if target["name"] in lowering["demands"]:
                    target["dependencies"]["readiness_deps"] = lowering["demands"][target["name"]]
        targets.append(target)
        emitted_names[target["name"]] = True
    for lowering in lowerings:
        targets.append({"name": lowering["gate"], "kind": "cargo_graph_definitions"})
        if lowering.get("ready") != None:
            name = package_names[ids[tuple(lowering["unit_identity"])]]
            if name not in emitted_names:
                fail("Cargo manifest-ready boundary has no selected compile unit")
            targets.append({"name": lowering["ready"], "kind": "cargo_compile_unit", "deps": ["./" + name]})
    return {"targets": _cargo_split_build_scripts(targets, linked)}

def _cargo_graph_resolver(ctx, publish = False):
    if not _rust_attr(ctx, "metadata_refresh", "retained-v1").strip():
        _diagnostic_fail("cargo.metadata_refresh", "metadata_refresh", "Cargo metadata_refresh must not be blank", "Set a nonblank observation identity, such as retained-v1 or refresh-v2.")
    if _rust_attr(ctx, "metadata_file", "") or _rust_attr(ctx, "vendor_dir", ""):
        return None
    local = _cargo_local_packages(ctx, _package_relative(ctx, _rust_attr(ctx, "manifest", "Cargo.toml")), external = True)
    # Builds apply `[patch]`; lockfile proposals cannot record it yet.
    if local == None or (publish and local["document"].get("patch")):
        fail("Cargo graph patch/replace resolution is not implemented; native resolution will not be invoked")
    packages = local["packages"]
    if not publish and not any([dependency.get("source") and not dependency["source"].startswith("path+") for package in packages for dependency in package["dependencies"] if dependency.get("kind") != "dev" or package["workspace_member"]]):
        return None
    roots = _cargo_local_roots(ctx, local)
    ids = {_cargo_solver_identity(package): _json_encode(list(_cargo_solver_identity(package))) for package in packages}
    prepared = _cargo_selection_packages(packages, [1000000])
    nodes = [{"id": ids[_cargo_solver_identity(package)], "deps": [], "features": _cargo_feature_closure(package, roots[index]["features"], default_features = roots[index]["default_features"])["features"]} for index, package in enumerate([package for package in prepared if package.get("workspace_member", False)])]
    metadata = {"packages": [dict(package, id = ids[_cargo_solver_identity(package)], source = None) for package in packages], "_struo_workspace_inputs": local["manifest_inputs"], "workspace_root": local["root"], "workspace_members": [ids[_cargo_solver_identity(package)] for package in packages if package["workspace_member"]], "resolve": {"nodes": nodes}}
    probe = host_which("rustc")
    sysroot = host_cached_command([probe, "--print", "sysroot"], inputs = []).strip()
    rustc = sysroot + "/bin/" + _host_exe("rustc")
    version = host_cached_command([rustc, "--version", "--verbose"], inputs = [])
    host_triple = _rust_host_triple_from_version(version)
    if not publish:
        ctx = dict(ctx, _cargo_rustc = [rustc, host_triple])
        ctx = dict(ctx, _cargo_shared_attrs = _cargo_shared_attrs(ctx))
    seed = {"targets": [{"name": ctx["label"]["name"] + "_proposal", "kind": "cargo_lock_output", "attrs": {}}], "roots": ["./" + ctx["label"]["name"] + "_proposal"], "attrs": {}} if publish else _cargo_workspace_emit(ctx, {"metadata": metadata, "specs": [], "split_host": False})
    host = _cargo_local_platform(rustc, host_triple)
    document = local["document"]
    resolver = (document.get("workspace") or {}).get("resolver", document.get("package", {}).get("resolver"))
    if resolver == None:
        root_package = [package for package in packages if _parent_dir(package["manifest_path"]) == local["root"]]
        edition = root_package[0]["edition"] if root_package else "2015"
        resolver = "3" if edition == "2024" else ("2" if edition == "2021" else "1")
    lock = (ctx.get("files") or {}).get(_rust_attr(ctx, "lockfile", "Cargo.lock"))
    args = {"ctx": ctx, "local": local, "packages": packages, "roots": roots, "resolver": resolver, "host": host, "target": host if not _rust_target(ctx) or _rust_target(ctx) == host_triple else _cargo_local_platform(rustc, _rust_target(ctx)), "split_host": _cargo_requires_host_variants(ctx, _rust_target(ctx), host_triple), "rustc_version": version.split(" ")[1], "rust_policy": (_cargo_config_document(ctx).get("resolver") or {}).get("incompatible-rust-versions"), "locked": _cargo_lock_packages(toml_decode(lock), retain_replacements = True) if lock != None else [], "seen": {}, "registries": {}, "round": 0, "promises": {target["name"]: target["kind"] for target in seed["targets"]}}
    args["registry_packages"] = []
    args["consumers"] = [{"identity": list(_cargo_solver_identity(package)), "name": package["name"], "promises": {target["name"]: target["kind"] for target in seed["targets"] if target["attrs"].get("cargo_package") == package["name"]}} for package in packages if package["workspace_member"]]
    args["definitions"] = _cargo_graph_name(ctx, ["definitions"])
    if publish:
        policy = _rust_attr(ctx, "update", "retained")
        if policy not in ["retained", "all"]:
            fail("Cargo lock update must be `retained` or `all`")
        args["publication"] = _cargo_lock_snapshot(ctx, local, lock)
        args["publication_locked"] = args["locked"]
        if policy == "all":
            args["locked"] = []
    else:
        args["pinned"] = _cargo_graph_pinned(args["locked"])
        if args["pinned"] and _rust_attr(ctx, "metadata_refresh", "retained-v1") == "retained-v1":
            args["ctx"] = dict(ctx, _cargo_cache_root = _cargo_cache_root())
    result = _cargo_graph_round(args)
    result["roots"] = seed["roots"]
    result["attrs"] = seed["attrs"]
    return result
