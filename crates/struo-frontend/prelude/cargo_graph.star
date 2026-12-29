def _cargo_graph_name(ctx, value):
    salt = ctx.get("_graph_salt")
    return ctx["label"]["name"] + "_resolve_" + content_sha256(_json_encode([salt, value] if salt else value))[:24]

def _cargo_pack_args(args):
    return {"_packed": _json_encode(args)}

def _cargo_unpack_args(args):
    return json_decode(args["_packed"]) if type(args) == "dict" and "_packed" in args else args

_CARGO_PLAN_WORKSPACE_TOKEN = "${STRUO_WORKSPACE_ROOT}"

def _cargo_encode_plan(plan_data):
    encoded = _json_encode(plan_data)
    root = workspace_root()
    if root:
        token = _json_encode(root)[1:-1]
        encoded = encoded.replace(token, _CARGO_PLAN_WORKSPACE_TOKEN)
    return encoded

def _cargo_decode_plan(raw):
    root = workspace_root()
    if root and _CARGO_PLAN_WORKSPACE_TOKEN in raw:
        token = _json_encode(root)[1:-1]
        raw = raw.replace(_CARGO_PLAN_WORKSPACE_TOKEN, token)
    return json_decode(raw)

def _cargo_graph_inputs_index(ctx):
    index = {}
    for producer, outputs in ctx["inputs"].items():
        name = producer.rsplit("/", 1)[-1]
        if name not in index:
            index[name] = outputs
    return index

def _cargo_graph_input_from(index, name):
    outputs = index.get(name)
    if outputs == None:
        fail("missing declared Cargo producer `" + name + "`")
    if len(outputs) != 1:
        fail("Cargo source producer must declare exactly one output")
    return outputs[0]

def _cargo_graph_input(ctx, name):
    for producer, outputs in ctx["inputs"].items():
        if producer.rsplit("/", 1)[-1] == name:
            if len(outputs) != 1:
                fail("Cargo source producer must declare exactly one output")
            return outputs[0]
    fail("missing declared Cargo producer `" + name + "`")

def _cargo_registry_body_entry(inputs_index, producer):
    files = _cargo_graph_input_from(inputs_index, producer)["files"]
    if "cached-index" in files:
        return (files, "cached-index")
    return (files, "body") if json_decode(files["response.json"])["status"] == "found" else None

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
        git_acquire(url = ctx["attr"]["url"], revision = ctx["attr"]["revision"], destination = output, submodules = ctx["attr"].get("submodules", "recursive"), omit_absolute_links = True)
    else:
        download(urls = ctx["attr"].get("cache_urls", []) + [ctx["attr"]["url"]], destination = output, integrity = {"sha256": ctx["attr"]["checksum"]}, extract = "tar.gz", strip_components = 1, memory_bytes = _CARGO_ARCHIVE_DOWNLOAD_MEMORY)
    if ctx["attr"].get("_materialize_before_dependent_analysis", False):
        return {"source_root": output, "materialize_before_dependent_analysis": True}
    return {"source_root": output}

cargo_registry_metadata = target_kind(
    docs = "Bounded registry metadata observation used by Cargo graph resolution.",
    attrs = [attr("url", "string", required = True, configurable = False), attr("directory", "string", docs = "Workspace-relative Cargo directory source, instead of a registry URL.", configurable = False), attr("package_name", "string", docs = "Package name requested from a directory source.", configurable = False), attr("refresh", "string", default = "retained-v1", configurable = False), attr("git_revision", "string", docs = "Cargo-admissible historical Git expression, resolved to an exact commit before source acquisition.", configurable = False), attr("git_object_prefix", "bool", default = "false", docs = "Resolve a hexadecimal revision base as a unique object prefix without reference-name fallback.", configurable = False), attr("cache_root", "string", configurable = False), attr("cache_pins", "map<string, string>", configurable = False)],
    providers = ["cargo_registry_metadata"],
    verbs = [verb("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Observe registry metadata and acquire a checksum-pinned crate before compiling its consumer.")],
    impl = _cargo_registry_metadata_impl,
)

cargo_source = target_kind(
    docs = "One Cargo source acquired by its native archive checksum or exact Git commit.",
    attrs = [attr("url", "string", required = True, configurable = False), attr("checksum", "string", required = True, configurable = False), attr("directory", "string", docs = "Workspace-relative selected package directory to snapshot for deferred checksum validation.", configurable = False), attr("revision", "string", docs = "Exact Git commit instead of an archive checksum, including recursively pinned Git submodules.", configurable = False), attr("submodules", "string", default = "recursive", docs = "Submodule policy for Git acquisition: recursive, omit, or reject.", configurable = False), attr("cache_urls", "list<string>", default = "[]", configurable = False), attr("_materialize_before_dependent_analysis", "bool", default = "false", configurable = False)],
    providers = ["cargo_source"],
    verbs = [verb("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Acquire a checksum-pinned crate as an explicit compiler input.")],
    impl = _cargo_source_impl,
)

def _cargo_graph_definitions_impl(ctx):
    plan = ctx["attr"].get("plan") or ""
    if plan:
        write_path(declare_output("plan.json"), plan)
    return {}

cargo_graph_definitions = target_kind(
    docs = "Cargo graph definition completion, without compiling declared packages.",
    attrs = [attr("plan", "string", default = "", configurable = False)],
    providers = ["cargo_graph_definitions"],
    verbs = [verb("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Retain definition completion separately from crate compilation.")],
    impl = _cargo_graph_definitions_impl,
)

# A boundary only demands its crate. Releasing it at the crate's `.rmeta` lets a
# workspace crate start compiling there, as Cargo pipelines it; a consumer that
# needs the full output still waits on its own inputs.
cargo_compile_unit = target_kind(
    docs = "Manifest-ready selected Cargo compile unit, demanded independently of its consumer definition.",
    accepts_ready_dependencies = True,
    deps = [
        dep("deps", ["rust_crate", "rust_proc_macro"], "The exact selected compile unit."),
        dep("readiness_deps", ["cargo_compile_unit"], "Selected Cargo compile units reachable before this compile unit's definition settles.", waits = False),
    ],
    providers = ["cargo_compile_unit"],
    verbs = [verb("build", [])],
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
    mode = args.get("lock_mode")
    if mode in ["build", "check"]:
        unpinned = _cargo_struo_lock_unpinned(args, answer)
        if unpinned != None:
            if mode == "check":
                return _cargo_struo_lock_solve(args)
            struo_lock_stale(original, _CARGO_STRUO_LOCK, "it pins no version of `" + unpinned + "` that the manifests accept.")
    elif args.get("pinned") != None and (answer["status"] not in ["resolved", "needs_metadata"] or (answer["status"] == "resolved" and answer["selection"]["backtracked"])):
        return _cargo_graph_widen(args)
    if answer["status"] not in ["resolved", "needs_metadata"]:
        fail(answer["diagnostic"]["message"])
    if answer["status"] == "resolved":
        return _cargo_graph_acquire(dict(args, packages = packages, registry_packages = []), answer)
    request = answer["request"]
    source = request["source"]

    # Every locked package may need its index observed, so a lockfile raises
    # the bound by its size, even when an update ignores its pins; the base
    # bounds what unlocked selection explores.
    limit = 4096 + len(args.get("publication_locked", args["locked"]))
    if source.startswith("git+"):
        requests = {}
        for item in answer["requests"]:
            if item["source"].startswith("git+"):
                key = _json_encode([item["source"], "git"])
                if key not in seen and key not in requests:
                    requests[key] = dict(item, git = True, key = key)
        if not requests:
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
        for key in args.get("pinned") or args.get("ahead") or {}:
            if key not in seen and key not in requests:
                pinned_source, pinned_name = json_decode(key)
                if pinned_source == source:
                    ahead[key] = {"source": source, "name": pinned_name}
        if len(seen) + len(requests) + len(ahead) <= limit:
            requests.update(ahead)
    if len(seen) + len(requests) > limit:
        fail("Cargo registry discovery exceeds " + str(limit) + " metadata observations")
    if requests and all([requests[key].get("git", False) for key in requests]):
        return _cargo_git_batch_round(args, [(requests[key], requests[key]["source"]) for key in sorted(requests)])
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
    if args["round"] == 0 and args["consumers"] and args.get("pinned") != None and args.get("publication") == None and args.get("locking") == None:
        next_args["source_sets"] = {consumer["name"]: {"build": _cargo_graph_name(original, ["sources", consumer["name"], "build"]), "test": _cargo_graph_name(original, ["sources", consumer["name"]])} for consumer in args["consumers"]}
        deferred.append(_cargo_locked_sources_request(next_args, read))
    deferred.append(_cargo_graph_metadata_defer(original, next_args, pending, sorted(read), args["round"]))
    return {"targets": targets, "deferred": deferred}

_CARGO_METADATA_READ_BATCH = 250

def _cargo_graph_metadata_defer(original, args, pending, all_after, round_label):
    batch = pending[:_CARGO_METADATA_READ_BATCH]
    rest = pending[_CARGO_METADATA_READ_BATCH:]
    read = {"./" + request["producer"]: (["body", "response.json", "cached-index"] if "uncached" in request else ["body", "response.json"]) for request in batch}
    after = all_after if all_after != None else sorted(read)
    next_args = dict(args, pending = batch, pending_rest = rest)
    return defer_graph(key = _cargo_graph_name(original, ["metadata", round_label]), after = after, read = read, implementation = "cargo_graph_metadata", promises = args["promises"], build_deps = _cargo_graph_committed(next_args), args = _cargo_pack_args(next_args))

# Each promised target of a workspace package demands the locked sources of
# its scope, so those sources are acquired while selection is still being
# solved: libraries and binaries the sources `cargo build` reaches, tests and
# examples every source the package reaches. Every continuation and final
# definition keeps the edge.
def _cargo_graph_committed(args):
    sets = args.get("source_sets")
    if sets == None:
        return {}
    return {name: ["./" + sets[consumer["name"]]["test" if name in consumer["tests"] else "build"]] for consumer in args["consumers"] for name in consumer["promises"]}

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
    if ctx.get("_cargo_materialize_sources") or (ctx.get("attr") or {}).get("build_script_sources"):
        attrs["_materialize_before_dependent_analysis"] = True
    cache_root = ctx.get("_cargo_cache_root")
    if cache_root and package["source"] in _CARGO_CRATES_IO_SOURCES and url.startswith("https://static.crates.io/"):
        root_url = "file://" + cache_root.replace("%", "%25").replace("#", "%23").replace("?", "%3F").replace("\\", "%5C")
        archive = package["name"] + "-" + package["version"] + ".crate"
        attrs["cache_urls"] = [root_url + "/cache/" + directory + "/" + archive for directory in _CARGO_SPARSE_CACHE_DIRS]
    return {"name": _cargo_graph_name(ctx, ["source", list(_cargo_solver_identity(package)), package["checksum"]]), "kind": "cargo_source", "attrs": attrs}

def cargo_graph_metadata(ctx):
    args = _cargo_unpack_args(ctx["args"])
    pinned = args.get("pinned")
    inputs_index = _cargo_graph_inputs_index(ctx)
    for request in args["pending"]:
        entry = _cargo_registry_body_entry(inputs_index, request["producer"])
        if entry == None:
            if not request["name"]:
                fail("Cargo registry configuration was not found")
            continue
        files, body_key = entry
        if request["name"]:
            versions = pinned.get(_json_encode([request["source"], request["name"]])) if pinned != None else None
            args["registry_packages"].extend(_cargo_registry_packages(files, request["source"], request["name"], max_work = 2000000, compact = True, versions = versions, text_key = body_key))
        else:
            args["registries"][request["source"]] = json_decode(files[body_key])
    args["observed"] = args.get("observed", []) + args["pending"]
    if args.get("pending_rest"):
        return {"targets": [], "deferred": [_cargo_graph_metadata_defer(args["ctx"], dict(args, round = args["round"] + 1), args["pending_rest"], None, args["round"])]}
    return _cargo_graph_round(args)

def _cargo_graph_solve(args, packages, metadata_available = None):
    # Registry observation already validates requirements, even for versions never tried by the solver.
    work = max(4000000, len(packages) * 32000)
    steps = max(10000, len(packages) * 16)
    return _cargo_resolve_manifest_graph(packages, args["roots"], locked = args["locked"], resolver = args["resolver"], host = args["host"], target = args["target"], dev_units = True, incompatible_rust_versions = args["rust_policy"], rustc_version = args["rustc_version"], max_work = work, max_steps = steps, metadata_available = metadata_available, validated_registry = True, git_patches = args.get("git_patches", []), pin_policy = {"build": "exact", "check": "exact", "solve": "release"}.get(args.get("lock_mode"), "native"))

# Re-activates compile contexts over an already-settled version selection once
# archive manifests reveal `proc_macro` targets, without repeating version selection.
def _cargo_graph_contexts(args, packages, include_dev = True):
    selection = args.get("selection")
    if selection == None:
        return _cargo_graph_solve(args, packages)
    budget = [max(4000000, len(packages) * 32000)]
    prepared = _cargo_selection_packages(packages, budget)
    if prepared == None:
        fail("Cargo manifest adaptation exhausted its work budget")
    sliced = bool(args.get("sliced", False))
    build_units = _cargo_compile_contexts(prepared, selection, args["roots"], args["resolver"], args["host"], args["target"], False, budget, sliced = sliced)
    if build_units == None:
        fail("Cargo context activation exhausted its work budget")
    if include_dev:
        units = _cargo_compile_contexts(prepared, selection, args["roots"], args["resolver"], args["host"], args["target"], True, budget, sliced = sliced)
        if units == None:
            fail("Cargo context activation exhausted its work budget")
    else:
        units = build_units
    return {"status": "resolved", "packages": prepared, "selection": selection, "units": units, "build_units": build_units}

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
    next_args = dict(args, pinned = None, registry_packages = [], observed = [], pending = pending, pending_rest = [], round = args["round"] + 1)
    if not observed:
        return _cargo_graph_round(next_args)
    all_after = sorted(["./" + request["producer"] for request in pending])
    return {"targets": targets, "deferred": [_cargo_graph_metadata_defer(args["ctx"], next_args, pending, all_after, args["round"])]}

# `cargo build` resolves a package's libraries and binaries without its
# development dependencies, so its definitions read only the archives of
# packages reached through normal and build edges. Tests and examples read
# every archive their package reaches. Edges are the selected version graph's,
# which keep every platform and optional dependency, so a scope's closure never
# misses a package that decides its definitions. Only packages a scope reaches
# from `members` take part in its feature resolution, so only they are parents.
def _cargo_graph_scope_edges(selection, prepared, members, budget):
    edges = {"test": {}, "build": {}}
    for package in selection:
        identity = _cargo_solver_identity(package)
        dependencies = prepared[identity]["dependencies"]
        edges["test"][identity] = [tuple(edge["package"]) for edge in package["dependency_edges"]]
        edges["build"][identity] = [tuple(edge["package"]) for edge in package["dependency_edges"] if dependencies[edge["slot"]].get("cargo_kind") != "dev"]
    parents = {}
    for scope, scoped in edges.items():
        reached = _graph_closure(members, scoped, budget)
        parents[scope] = {}
        for parent, children in scoped.items():
            if parent in reached:
                for child in children:
                    parents[scope].setdefault(child, []).append(parent)
    return edges, parents

# A consumer's library and binary promises lower in the build scope with the
# `-host` variants `cargo build` compiles. Its tests, examples, `-dev`
# variants and any `-host` variant only tests compile lower in the test scope.
def _cargo_graph_scoped_promises(consumer, package, host_units, variants, split_host, dev_variants):
    identity = tuple(consumer["identity"])
    in_build = (identity, "target") in host_units["build"] or (identity, "host") in host_units["build"]
    in_test = (identity, "target") in host_units["test"] or (identity, "host") in host_units["test"]
    if not in_build and not in_test:
        return {"build": {}, "test": {}}
    examples = _cargo_example_names([package])
    plain = {name: kind for name, kind in consumer["promises"].items() if kind != "rust_test" and name not in examples}
    hosts = {}
    library = _cargo_workspace_name(package["name"])
    for scope in ["build", "test"]:
        hosts[scope] = {}
        if (identity, "host") in host_units[scope] and (split_host or identity in variants[scope]) and not package.get("proc_macro", False):
            for name, kind in plain.items():
                if kind == "rust_library":
                    hosts[scope][library + "-host" + name.removeprefix(library)] = "rust_library"
    if not in_build:
        test = dict(consumer["promises"])
        test.update(hosts["test"])
        return {"build": {}, "test": test}
    build = dict(plain)
    build.update(hosts["build"])
    test = {name: kind for name, kind in consumer["promises"].items() if name not in plain}
    if consumer["name"] and identity in dev_variants:
        for name, kind in list(plain.items()) + list(hosts["test"].items()):
            test[name + "-dev"] = kind
    else:
        for name, kind in hosts["test"].items():
            if name not in build:
                test[name] = kind
    return {"build": build, "test": test}

def _cargo_graph_manifest_paths(acquisition, package):
    subdirectory = acquisition.get("git_subdir")
    return [subdirectory + "/Cargo.toml" if subdirectory else "Cargo.toml"] + ([".cargo-checksum.json"] if package.get("_graph_directory") else [])

# A dependency set defines every selected external package at once.
def _cargo_graph_set_lowering(args):
    packages = {_cargo_solver_identity(package): package for package in args["packages"]}
    read = {}
    for item in args["acquisitions"]:
        read.setdefault("./" + item["producer"], []).extend(_cargo_graph_manifest_paths(item, packages[tuple(item["identity"])]))
    fields = ["ctx", "local", "packages", "selection", "roots", "resolver", "host", "target", "split_host", "acquisitions", "dependency_set"]
    return defer_graph(key = _cargo_graph_name(args["ctx"], ["set"]), after = sorted(read), read = {producer: sorted(_unique(paths)) for producer, paths in read.items()}, implementation = "cargo_graph_lower", promises = args["promises"], args = _cargo_pack_args(dict({field: args[field] for field in fields}, dev_variants = [])))

def _cargo_graph_consumer_lowering(args, answer, plan_targets = None):
    selection = answer["selection"]["packages"]
    selection_by_id = {_cargo_solver_identity(package): freeze(package) for package in selection}
    packages_by_id = {_cargo_solver_identity(package): freeze(package) for package in args["packages"]}
    acquisitions_by_id = {tuple(item["identity"]): freeze(item) for item in args["acquisitions"]}
    prepared = {_cargo_solver_identity(package): package for package in answer["packages"]}
    budget = [max(4000000, len(args["packages"]) * 32000)]
    selected_units = {(tuple(unit["package"]), unit["context"]): unit for unit in answer["units"]}
    built_units = {(tuple(unit["package"]), unit["context"]): unit for unit in answer["build_units"]}
    host_units = {"test": selected_units, "build": built_units}
    variants = {"test": _cargo_host_variants(selected_units, budget), "build": _cargo_host_variants(built_units, budget)}
    dev_variants = _cargo_dev_variants(answer["packages"], answer["build_units"], answer["units"])
    committed = _cargo_graph_committed(args)
    active_ids = {tuple(unit["package"]): True for unit in answer["units"]}
    active_external = [packages_by_id[identity] for identity in sorted(active_ids) if identity in packages_by_id and not packages_by_id[identity].get("workspace_member", False)]
    duplicate_counts = {key: count for key, count in _cargo_duplicate_counts(active_external, {}).items() if count > 1}
    boundaries = {}
    for unit in answer["build_units"]:
        identity = tuple(unit["package"])
        if identity[2].startswith("path+"):
            continue
        context = unit["context"]
        ready = _cargo_graph_name(args["ctx"], ["compile", list(identity)] + ([context] if context != "target" else []))
        boundaries[(identity, context, "build")] = "./" + ready
    scoped_units = {"test": selected_units, "build": built_units}
    all_sources = _rust_attr(args["ctx"], "build_script_sources", {})
    read_paths_by_id = {tuple(item["identity"]): _cargo_graph_manifest_paths(item, prepared[tuple(item["identity"])]) for item in args["acquisitions"]}

    def unit_demands(identity, context, scope, allow_build, allow_dev, self_ready = None):
        unit = scoped_units[scope].get((identity, context))
        if unit == None:
            return []
        refs = []
        for edge in unit.get("dependencies", []):
            dependency = prepared[identity]["dependencies"][edge["slot"]]
            kind = dependency.get("cargo_kind")
            if kind == "build" and not allow_build:
                continue
            if kind == "dev" and not allow_dev:
                continue
            child = tuple(edge["package"])
            boundary = boundaries.get((child, edge["context"], scope))
            if boundary == None and scope == "test" and child not in dev_variants:
                boundary = boundaries.get((child, edge["context"], "build"))
            if boundary != None and boundary != self_ready:
                refs.append(boundary)
        return sorted(_unique(refs))

    # Batched lowering compiles registry packages and Git packages read from
    # their resolution checkout, so path packages that are not members and Git
    # packages that need their submodules checked out take the general path.
    unbatched = any([
        (identity[2].startswith("path+") and not packages_by_id.get(identity, {}).get("workspace_member", False)) or packages_by_id.get(identity, {}).get("_graph_git_has_submodules", False)
        for identity, _ in list(built_units) + list(selected_units)
    ])
    if not args["split_host"] and not all_sources and plan_targets != None and not unbatched:
        return _cargo_graph_fast_lowering(args, answer, plan_targets, packages_by_id, acquisitions_by_id, prepared, selected_units, built_units, host_units, variants, dev_variants, committed, duplicate_counts, boundaries, read_paths_by_id, unit_demands)
    edges, parents = _cargo_graph_scope_edges(selection, prepared, [tuple(consumer["identity"]) for consumer in args["consumers"]], budget)
    consumers = []
    for consumer in args["consumers"]:
        identity = tuple(consumer["identity"])
        package = packages_by_id[identity]
        scoped = _cargo_graph_scoped_promises(consumer, package, host_units, variants, args["split_host"], dev_variants)
        for scope in ["build", "test"]:
            if scoped[scope]:
                consumers.append(dict(consumer, promises = scoped[scope], scope = scope))
    for unit in answer["build_units"]:
        identity = tuple(unit["package"])
        if identity[2].startswith("path+"):
            continue
        context = unit["context"]
        ready = boundaries[(identity, context, "build")].removeprefix("./")
        consumers.append({"identity": list(identity), "name": "", "promises": {ready: "cargo_compile_unit"}, "ready": ready, "unit_context": context, "scope": "build"})
    plan_name = _cargo_graph_name(args["ctx"], ["plan", args["definitions"]]) if plan_targets != None else None
    pkg_index = {_cargo_solver_identity(package): index for index, package in enumerate(args["packages"])} if plan_name != None else None
    acq_index = {tuple(item["identity"]): index for index, item in enumerate(args["acquisitions"])} if plan_name != None else None
    parts = []
    completed = []

    for consumer in consumers:
        scope = consumer["scope"]
        identity = tuple(consumer["identity"])
        descendants = _graph_closure([identity], edges[scope], budget)
        # Incoming contexts and shared features depend on every ancestor of the emitted closure.
        required = _graph_closure(descendants, parents[scope], budget)
        if all_sources:
            acquisitions = args["acquisitions"]
        else:
            acquisitions = [acquisitions_by_id[req] for req in sorted(required) if req in acquisitions_by_id and (acquisitions_by_id[req].get("git_subdir") == None or req in descendants)]
        read = {}
        for item in acquisitions:
            producer_ref = "./" + item["producer"]
            item_paths = read_paths_by_id[tuple(item["identity"])]
            if producer_ref in read:
                read[producer_ref] = sorted(_unique(read[producer_ref] + item_paths))
            else:
                read[producer_ref] = item_paths
        if plan_name != None:
            read["./" + plan_name] = ["plan.json"]
        source = identity[2]
        if source.startswith("path+"):
            source = "path+" + _cargo_workspace_relative_root(args["ctx"], source.removeprefix("path+"))
        unit_context = consumer.get("unit_context", "target")
        gate_extra = [scope] if consumer["name"] and scope == "build" else ([unit_context] if unit_context != "target" else [])
        gate = _cargo_graph_name(args["ctx"], ["lower", [identity[0], identity[1], source]] + gate_extra)
        completed.append(gate)
        promises = dict(consumer["promises"])
        promises[gate] = "cargo_graph_definitions"
        demands_by_name = {}
        build_deps = {}
        if "ready" in consumer:
            refs = unit_demands(identity, unit_context, scope, True, False, "./" + consumer["ready"])
            if refs:
                demands_by_name[consumer["ready"]] = refs
                build_deps[consumer["ready"]] = refs
        else:
            has_build_script = _cargo_build_script_target(prepared[identity]) != None
            is_proc_macro = prepared[identity].get("proc_macro", False)
            primary_context = "host" if is_proc_macro or (identity, "target") not in host_units[scope] else "target"
            target_demands = unit_demands(identity, primary_context, scope, has_build_script, scope == "test")
            host_demands = unit_demands(identity, "host", scope, has_build_script, False)
            for name in consumer["promises"]:
                is_host = name.endswith("-host") or name.endswith("-host-dev")
                refs = host_demands if is_host else target_demands
                if refs:
                    demands_by_name[name] = refs
                all_refs = refs + committed.get(name, [])
                if all_refs:
                    build_deps[name] = all_refs
        emit_list = [pkg_index[item_id] for item_id in sorted(descendants) if item_id in pkg_index] if plan_name != None else [list(item_id) for item_id in sorted(descendants)]
        parts.append({"read": read, "promises": promises, "build_deps": build_deps, "record": {"emit": emit_list, "consumer": consumer["name"], "scope": scope, "gate": gate, "ready": consumer.get("ready"), "unit_identity": consumer["identity"], "unit_context": unit_context, "demands": demands_by_name, "acquisitions": acquisitions, "required": required, "promises": consumer["promises"]}})
    # Each part waits only on the archives its own slice reads. Parts that wait
    # on the same archives share one lowering, which solves the graph once and
    # emits each of their slices.
    def name(records):
        gates = sorted([record["gate"] for record in records])
        return gates[0] if len(gates) == 1 else _cargo_graph_name(args["ctx"], ["lower", gates])

    # A build settles the definitions of its libraries and binaries, and of
    # every test part that reads only archives those already read, without
    # downloading what only tests need. Tests settle the rest, and only a fully
    # settled graph replays for read-only queries.
    built = {producer: True for part in parts if part["record"]["scope"] == "build" for producer in part["read"]}
    settled = [part["record"]["gate"] for part in parts if part["record"]["scope"] == "build" or all([producer in built for producer in part["read"]])]
    build_definitions = args["definitions"] if len(settled) == len(parts) else _cargo_graph_name(args["ctx"], ["definitions", "build"])

    raw_files = args["ctx"].get("files") or {}
    manifest_profile = args["ctx"].get("_cargo_manifest_profile")
    if manifest_profile == None:
        manifest_text = raw_files.get(_rust_attr(args["ctx"], "manifest", "Cargo.toml"))
        manifest_profile = (toml_decode(manifest_text).get("profile") or {}) if manifest_text != None else {}
    config_files = {path: raw_files[path] for path in _CARGO_CONFIG_PATHS if path in raw_files}
    lowering_ctx = {key: value for key, value in args["ctx"].items() if key not in ("files", "_cargo_cache_root", "requested_targets")}
    lowering_ctx["files"] = config_files
    lowering_ctx["_cargo_manifest_profile"] = manifest_profile
    if all_sources:
        # Mappings may name packages that only other platforms compile, which a
        # lowering skips. Its own packages cannot tell those from a wrong name.
        lowering_ctx["locked_packages"] = [{"name": package["name"], "version": package["version"], "source": None if package["source"].startswith("path+") else package["source"]} for package in selection]
    lowering_ctx = freeze(lowering_ctx)
    local = args.get("local")
    lowering_local = freeze({
        "root": local["root"],
        "manifest_inputs": local["manifest_inputs"],
        "default_members": local["default_members"],
    }) if local != None else None
    external_local = freeze({
        "root": local["root"],
        "manifest_inputs": [],
        "default_members": [],
    }) if local != None else None
    frozen_roots = [freeze(root) for root in (args.get("roots") or [])]
    frozen_resolver = freeze(args.get("resolver"))
    frozen_host = freeze(args.get("host"))
    frozen_target = freeze(args.get("target"))
    frozen_all_packages = freeze(args["packages"]) if all_sources else None
    frozen_all_selection = freeze(answer["selection"]) if all_sources else None

    if plan_name != None:
        plan_selection = [selection_by_id.get(_cargo_solver_identity(package)) for package in args["packages"]]
        plan_data = {
            "ctx": lowering_ctx,
            "local": lowering_local,
            "external_local": external_local,
            "packages": args["packages"],
            "selection": plan_selection,
            "roots": args.get("roots") or [],
            "resolver": args.get("resolver"),
            "host": args.get("host"),
            "target": args.get("target"),
            "split_host": args["split_host"],
            "definitions": args["definitions"],
            "build_definitions": build_definitions,
            "duplicate_counts": duplicate_counts,
            "dev_variants": [list(item_id) for item_id in sorted(dev_variants)],
            "acquisitions": args["acquisitions"],
            "all_sources": bool(all_sources),
        }
        plan_targets.append({"name": plan_name, "kind": "cargo_graph_definitions", "attrs": {"plan": _cargo_encode_plan(plan_data)}})

    def lowering_args(records):
        needs_test = any([record["scope"] != "build" for record in records])
        group_committed = {target_name: committed[target_name] for record in records for target_name in record["promises"] if target_name in committed}
        if plan_name != None:
            if all_sources:
                req_indices = None
                acq_indices = None
            else:
                group_required = {}
                for record in records:
                    for req in record["required"]:
                        if req in pkg_index:
                            group_required[pkg_index[req]] = True
                req_indices = sorted(group_required)
                group_acqs = {}
                for record in records:
                    for item in record["acquisitions"]:
                        group_acqs[acq_index[tuple(item["identity"])]] = True
                acq_indices = sorted(group_acqs)
            return _cargo_pack_args({
                "plan_producer": plan_name,
                "required": req_indices,
                "acquisitions": acq_indices,
                "committed": group_committed,
                "lowerings": [{field: value for field, value in record.items() if field not in ("acquisitions", "required", "promises")} for record in records],
            })
        acquisitions = {item["producer"]: item for record in records for item in record["acquisitions"]}
        if all_sources:
            group_packages = frozen_all_packages
            group_selection = frozen_all_selection
            group_roots = frozen_roots
            group_duplicate_counts = duplicate_counts
            group_dev_variants = [list(identity) for identity in sorted(dev_variants)] if needs_test else []
            slice_local = lowering_local
        else:
            group_required = {}
            for record in records:
                for req in record["required"]:
                    group_required[req] = True
            sorted_required = sorted(group_required)
            group_packages = [packages_by_id[req] for req in sorted_required if req in packages_by_id]
            group_selection = {"packages": [selection_by_id[req] for req in sorted_required if req in selection_by_id]}
            root_keys = {(req[0], req[2]): True for req in sorted_required}
            group_roots = [root for root in frozen_roots if (root["name"], root["source"]) in root_keys]
            group_names = {pkg["name"]: True for pkg in group_packages}
            group_duplicate_counts = {crate_name: duplicate_counts[crate_name] for crate_name in sorted(group_names) if crate_name in duplicate_counts}
            group_dev_variants = [list(identity) for identity in sorted(dev_variants) if identity in group_required] if needs_test else []
            has_members = any([pkg.get("workspace_member", False) for pkg in group_packages])
            slice_local = lowering_local if has_members else external_local
        return _cargo_pack_args({
            "ctx": lowering_ctx,
            "local": slice_local,
            "packages": group_packages,
            "selection": group_selection,
            "roots": group_roots,
            "resolver": frozen_resolver,
            "host": frozen_host,
            "target": frozen_target,
            "split_host": args["split_host"],
            "definitions": args["definitions"],
            "build_definitions": build_definitions,
            "duplicate_counts": group_duplicate_counts,
            "sliced": not all_sources,
            "committed": group_committed,
            "dev_variants": group_dev_variants,
            "acquisitions": [acquisitions[producer] for producer in sorted(acquisitions)],
            "lowerings": [{field: value for field, value in record.items() if field not in ("acquisitions", "required", "promises")} for record in records],
        })

    deferred = _defer_graph_parts(parts, "cargo_graph_lower", name, lowering_args)
    joins = {args["definitions"]: completed}
    for join, gates in sorted(joins.items()):
        deferred.append(defer_graph(key = join, after = sorted(["./" + gate for gate in gates]), implementation = "cargo_graph_definitions_complete", promises = {join: "cargo_graph_definitions"}, args = {"definitions": join}))
    return deferred

def _cargo_fast_encode_source(source):
    return "r" if source == _CARGO_CRATES_IO_SOURCES[0] else source

def _cargo_fast_decode_source(source):
    return _CARGO_CRATES_IO_SOURCES[0] if source == "r" else source

def _cargo_fast_encode_node(package, unit, dep_index, host_only):
    edges = {}
    for edge in unit["dependencies"]:
        dependency = package["dependencies"][edge["slot"]]
        child = tuple(edge["package"])
        idx = dep_index.get(child)
        if idx == None:
            continue
        rename = (dependency.get("rename") or "").replace("-", "_")
        kind = dependency.get("cargo_kind")
        bit = 2 if kind == "build" else (4 if kind == "dev" else 1)
        edges[(idx, rename)] = edges.get((idx, rename), 0) | bit
    return [
        unit["features"],
        1 if host_only else 0,
        [[idx, rename, bits] for (idx, rename), bits in sorted(edges.items())],
    ]

def _cargo_fast_decode_node(pkg_id, encoded, dep_ids):
    deps = []
    for edge in encoded[2]:
        idx, rename, bits = edge[0], edge[1], edge[2]
        kinds = []
        if bits & 1:
            kinds.append({"kind": None, "target": None})
        if bits & 2:
            kinds.append({"kind": "build", "target": None})
        if bits & 4:
            kinds.append({"kind": "dev", "target": None})
        deps.append({"name": rename, "pkg": pkg_id if idx < 0 else dep_ids[idx], "dep_kinds": kinds})
    return {
        "id": pkg_id,
        "features": encoded[0],
        "_graph_host_only": bool(encoded[1]),
        "deps": deps,
    }

_CARGO_FAST_BATCH_MIN_EXT = 64

def _cargo_fast_reachability_groups(ext_ids, scope, scoped_units, prepared, members_by_id):
    if len(ext_ids) < _CARGO_FAST_BATCH_MIN_EXT:
        return [[identity] for identity in sorted(ext_ids)]
    member_list = sorted(members_by_id)
    n_words = (len(member_list) + 29) // 30
    if n_words < 1:
        n_words = 1
    adj = {}
    indeg = {}
    nodes = {}
    for (identity, _), unit in scoped_units.items():
        nodes[identity] = True
        edges = adj.get(identity)
        if edges == None:
            edges = {}
            adj[identity] = edges
        prep = prepared[identity]
        for edge in unit.get("dependencies", []):
            if scope == "build" and prep["dependencies"][edge["slot"]].get("cargo_kind") == "dev":
                continue
            child = tuple(edge["package"])
            if child != identity:
                nodes[child] = True
                edges[child] = True
    for node in nodes:
        indeg[node] = 0
    for parent, children in adj.items():
        for child in children:
            indeg[child] = indeg.get(child, 0) + 1
    masks = {node: [0] * n_words for node in nodes}
    for idx, member in enumerate(member_list):
        if member in masks:
            masks[member][idx // 30] |= 1 << (idx % 30)
    queue = [node for node in sorted(nodes) if indeg[node] == 0]
    order = []
    head = 0
    for _ in range(len(nodes)):
        if head >= len(queue):
            break
        cur = queue[head]
        head += 1
        order.append(cur)
        cur_mask = masks[cur]
        for child in adj.get(cur, {}):
            child_mask = masks[child]
            for w in range(n_words):
                child_mask[w] |= cur_mask[w]
            indeg[child] -= 1
            if indeg[child] == 0:
                queue.append(child)
    if len(order) < len(nodes):
        remaining = [node for node in sorted(nodes) if indeg[node] > 0]
        for _ in range(len(remaining)):
            changed = False
            for cur in remaining:
                cur_mask = masks[cur]
                for child in adj.get(cur, {}):
                    child_mask = masks[child]
                    for w in range(n_words):
                        merged = child_mask[w] | cur_mask[w]
                        if merged != child_mask[w]:
                            child_mask[w] = merged
                            changed = True
            if not changed:
                break
    ext_indeg = {node: 0 for node in ext_ids}
    for parent in ext_ids:
        for child in adj.get(parent, {}):
            if child in ext_indeg:
                ext_indeg[child] += 1
    ext_queue = [node for node in sorted(ext_ids) if ext_indeg[node] == 0]
    ext_order = []
    ext_head = 0
    for _ in range(len(ext_ids)):
        if ext_head >= len(ext_queue):
            break
        cur = ext_queue[ext_head]
        ext_head += 1
        ext_order.append(cur)
        for child in adj.get(cur, {}):
            if child in ext_indeg:
                ext_indeg[child] -= 1
                if ext_indeg[child] == 0:
                    ext_queue.append(child)
    topo_pos = {node: len(ext_order) - 1 - idx for idx, node in enumerate(ext_order)}
    by_mask = {}
    for identity in sorted(ext_ids):
        key = tuple(masks.get(identity, [0] * n_words))
        by_mask.setdefault(key, []).append(identity)
    groups = []
    for members_in_group in by_mask.values():
        groups.append(sorted(members_in_group, key = lambda item: (topo_pos.get(item, 0), item)))
    return sorted(groups, key = lambda group: group[0])

def _cargo_graph_fast_lowering(args, answer, plan_targets, packages_by_id, acquisitions_by_id, prepared, selected_units, built_units, host_units, variants, dev_variants, committed, duplicate_counts, boundaries, read_paths_by_id, unit_demands):
    original_ctx = args["ctx"]
    raw_files = original_ctx.get("files") or {}
    manifest_profile = original_ctx.get("_cargo_manifest_profile")
    if manifest_profile == None:
        manifest_text = raw_files.get(_rust_attr(original_ctx, "manifest", "Cargo.toml"))
        manifest_profile = (toml_decode(manifest_text).get("profile") or {}) if manifest_text != None else {}
    config_files = {path: raw_files[path] for path in _CARGO_CONFIG_PATHS if path in raw_files}
    lowering_ctx = {key: value for key, value in original_ctx.items() if key not in ("files", "_cargo_cache_root", "requested_targets")}
    lowering_ctx["files"] = config_files
    lowering_ctx["_cargo_manifest_profile"] = manifest_profile
    local = args.get("local")
    lowering_local = {
        "root": local["root"],
        "manifest_inputs": local["manifest_inputs"],
        "default_members": local["default_members"],
    } if local != None else None
    external_local = {
        "root": local["root"],
        "manifest_inputs": [],
        "default_members": [],
    } if local != None else None

    members_by_id = {_cargo_solver_identity(package): package for package in args["packages"] if package.get("workspace_member", False)}

    def gate_source(identity):
        source = identity[2]
        if source.startswith("path+"):
            source = "path+" + _cargo_workspace_relative_root(original_ctx, source.removeprefix("path+"))
        return source

    built_ext_ids = {}
    for identity, _ in built_units:
        if identity not in members_by_id:
            built_ext_ids[identity] = True
    test_ext_ids = {}
    for identity, _ in selected_units:
        if identity not in members_by_id and (identity not in built_ext_ids or identity in dev_variants):
            test_ext_ids[identity] = True

    has_test_only_archives = any([identity not in built_ext_ids and identity in acquisitions_by_id for identity in test_ext_ids])
    build_definitions = args["definitions"] if not has_test_only_archives else _cargo_graph_name(original_ctx, ["definitions", "build"])

    plan_name = _cargo_graph_name(original_ctx, ["plan", args["definitions"]])
    plan_ref = "./" + plan_name
    pkg_id_list = sorted(packages_by_id)
    pkg_table_index = {identity: idx for idx, identity in enumerate(pkg_id_list)}

    built_batches = _cargo_fast_reachability_groups(built_ext_ids, "build", built_units, prepared, members_by_id)
    test_batches = _cargo_fast_reachability_groups(test_ext_ids, "test", selected_units, prepared, members_by_id)
    ext_build_gate = {}
    batch_ready_by_gate = {}
    fast_boundaries = {}
    for batch in built_batches:
        first = batch[0]
        g = _cargo_graph_name(original_ctx, ["lower", [first[0], first[1], gate_source(first)]]) if len(batch) == 1 else _cargo_graph_name(original_ctx, ["batch", "build", [first[0], first[1], gate_source(first)], len(batch)])
        b_ready = _cargo_graph_name(original_ctx, ["compile-batch", [first[0], first[1], gate_source(first)], len(batch)]) if len(batch) > 1 else None
        if b_ready != None:
            batch_ready_by_gate[g] = b_ready
        for identity in batch:
            ext_build_gate[identity] = g
            for context in ["target", "host"]:
                if (identity, context) in built_units:
                    if b_ready != None:
                        fast_boundaries[(identity, context, "build")] = "./" + b_ready
                    elif (identity, context, "build") in boundaries:
                        fast_boundaries[(identity, context, "build")] = boundaries[(identity, context, "build")]
    ext_test_gate = {}
    for batch in test_batches:
        first = batch[0]
        g = _cargo_graph_name(original_ctx, ["lower", [first[0], first[1], gate_source(first)], "test"]) if len(batch) == 1 else _cargo_graph_name(original_ctx, ["batch", "test", [first[0], first[1], gate_source(first)], len(batch)])
        for identity in batch:
            ext_test_gate[identity] = g

    boundary_names = sorted(_unique([ref.removeprefix("./") for ref in fast_boundaries.values()]))
    boundary_code = {"./" + name: idx for idx, name in enumerate(boundary_names)}
    scoped_units = {"test": selected_units, "build": built_units}

    def fast_unit_demands(identity, context, scope, allow_build, allow_dev, self_ready = None):
        unit = scoped_units[scope].get((identity, context))
        if unit == None:
            return []
        refs = []
        for edge in unit.get("dependencies", []):
            dependency = prepared[identity]["dependencies"][edge["slot"]]
            kind = dependency.get("cargo_kind")
            if kind == "build" and not allow_build:
                continue
            if kind == "dev" and not allow_dev:
                continue
            child = tuple(edge["package"])
            boundary = fast_boundaries.get((child, edge["context"], scope))
            if boundary == None and scope == "test" and child not in dev_variants:
                boundary = fast_boundaries.get((child, edge["context"], "build"))
            if boundary != None and boundary != self_ready:
                refs.append(boundary)
        return sorted(_unique(refs))

    pkg_table = []
    for idx, identity in enumerate(pkg_id_list):
        pkg = packages_by_id[identity]
        is_member = identity in members_by_id
        entry = [pkg["name"], pkg["version"], _cargo_fast_encode_source(identity[2]), pkg.get("links")]
        if is_member:
            lib_target = _cargo_workspace_library_target(pkg)
            entry.append([lib_target.get("name", pkg["name"]) if lib_target != None else None, pkg["manifest_path"]])
        pkg_table.append(entry)
    plan_data = {
        "ctx": lowering_ctx,
        "local": lowering_local,
        "external_local": external_local,
        "definitions": args["definitions"],
        "build_definitions": build_definitions,
        "pkgs": pkg_table,
        "boundaries": boundary_names,
    }
    plan_targets.append({"name": plan_name, "kind": "cargo_graph_definitions", "attrs": {"plan": _cargo_encode_plan(plan_data)}})

    member_build_gate = {}
    member_dev_gate = {}
    member_test_gate = {}
    consumer_scopes = []
    for consumer in args["consumers"]:
        identity = tuple(consumer["identity"])
        package = packages_by_id[identity]
        scoped = _cargo_graph_scoped_promises(consumer, package, host_units, variants, False, dev_variants)
        build_promises = scoped["build"]
        dev_promises = {}
        test_promises = {}
        examples = _cargo_example_names([package])
        in_build = (identity, "target") in built_units or (identity, "host") in built_units
        for name, kind in scoped["test"].items():
            if (name.endswith("-dev") or not in_build) and kind != "rust_test" and name not in examples:
                dev_promises[name] = kind
            else:
                test_promises[name] = kind
        if build_promises:
            member_build_gate[identity] = _cargo_graph_name(original_ctx, ["lower", [identity[0], identity[1], gate_source(identity)], "build"])
        if dev_promises:
            member_dev_gate[identity] = _cargo_graph_name(original_ctx, ["lower", [identity[0], identity[1], gate_source(identity)], "dev"])
        if test_promises:
            member_test_gate[identity] = _cargo_graph_name(original_ctx, ["lower", [identity[0], identity[1], gate_source(identity)], "test"])
        consumer_scopes.append((consumer, identity, package, build_promises, dev_promises, test_promises))

    def dep_gate(child, scope):
        if scope == "build":
            return member_build_gate.get(child) or ext_build_gate.get(child)
        if child in members_by_id:
            return member_dev_gate.get(child) or member_build_gate.get(child)
        return ext_test_gate.get(child) or ext_build_gate.get(child)

    def encode_dep_stub(child, scope, used_in_host, pm_gate):
        child_pkg = packages_by_id[child]
        is_member = child in members_by_id
        scoped = built_units if scope == "build" else selected_units
        var_set = variants["build"] if scope == "build" else variants["test"]
        share_host = not used_in_host or (child not in var_set)
        member_host = is_member and (child in var_set) and (child, "host") in scoped and not child_pkg.get("proc_macro", False)
        is_dev = scope != "build" and child in dev_variants
        flags = (1 if is_member else 0) | (2 if child_pkg.get("proc_macro", False) else 0) | (4 if share_host else 0) | (8 if member_host else 0) | (16 if is_dev else 0)
        entry = [pkg_table_index[child], flags]
        if not is_member and pm_gate != None:
            entry.append(pm_gate)
        return entry, share_host, is_member, child_pkg.get("proc_macro", False)

    def strip_package(identity, package, acquired):
        if identity in members_by_id:
            return pkg_table_index[identity]
        if acquired:
            out = [pkg_table_index[identity]]
            if package.get("checksum") != None or package.get("_graph_directory") or package.get("_graph_git_subdir") != None:
                out.append(package.get("checksum"))
                if package.get("_graph_directory") or package.get("_graph_git_subdir") != None:
                    out.append([package["_graph_directory_checksum"], package["_graph_directory_manifest"]] if package.get("_graph_directory") else 0)
                    if package.get("_graph_git_subdir") != None:
                        out.append(package.get("_graph_git_subdir"))
            return out
        return {key: value for key, value in package.items() if key not in ("dependencies", "features")}

    pending_defs = []
    completed = []

    def build_unit_spec(identity, scope, consumer_name, promises, gate, allow_dev, readies, demands_by_name, nested_members = []):
        scoped = built_units if scope == "build" else selected_units
        var_set = variants["build"] if scope == "build" else variants["test"]
        package = packages_by_id[identity]
        prep = prepared[identity]
        target_u = scoped.get((identity, "target"))
        host_u = scoped.get((identity, "host"))
        primary_u = target_u or host_u
        if primary_u == None:
            return None
        direct_deps = {}
        host_used = {}
        for u in ([target_u] if target_u != None else []) + ([host_u] if host_u != None else []):
            for edge in u["dependencies"]:
                kind = prep["dependencies"][edge["slot"]].get("cargo_kind")
                if kind == "dev" and not allow_dev:
                    continue
                child = tuple(edge["package"])
                if child == identity:
                    continue
                direct_deps[child] = True
                if edge["context"] == "host" or kind == "build":
                    host_used[child] = True
        acq = acquisitions_by_id.get(identity)
        needs_archive = acq != None and (acq.get("git_subdir") == None or not package.get("_graph_source_root"))
        after = []
        read = {}
        if needs_archive:
            prod_ref = "./" + acq["producer"]
            after.append(prod_ref)
            read[prod_ref] = read_paths_by_id[identity]
        dep_list = sorted(direct_deps)
        dep_index = {child: idx for idx, child in enumerate(dep_list)}
        dep_index[identity] = -1
        dep_stubs = []
        for child in dep_list:
            child_gate = dep_gate(child, "build" if scope == "build" else "test")
            if child_gate != None and child_gate != gate:
                after.append("./" + child_gate)
            child_pkg = packages_by_id[child]
            is_member = child in members_by_id
            share_host = (child not in host_used) or (child not in var_set)
            pm_gate = None
            if not share_host and not is_member and not child_pkg.get("proc_macro", False) and child_gate != None and child_gate != gate:
                read["./" + child_gate] = ["plan.json"]
                pm_gate = child_gate
            stub, _, _, _ = encode_dep_stub(child, "build" if scope == "build" else "test", child in host_used, pm_gate)
            dep_stubs.append(stub)
        if scope == "test" and consumer_name:
            if identity in member_build_gate:
                after.append("./" + member_build_gate[identity])
            if identity in member_dev_gate:
                after.append("./" + member_dev_gate[identity])
        publish_proc_macro = (not consumer_name) and ((identity in variants["build"]) or (identity in variants["test"])) and not package.get("proc_macro", False)
        target_node = _cargo_fast_encode_node(prep, primary_u, dep_index, target_u == None)
        host_node = _cargo_fast_encode_node(prep, host_u, dep_index, False) if host_u != None else None
        if host_node == target_node:
            host_node = None
        needs_host = (identity in var_set) and (host_u != None) and (target_u != None) and not package.get("proc_macro", False)
        local_dup = {}
        for item_id in [identity] + dep_list:
            crate_name = packages_by_id[item_id]["name"]
            if crate_name in duplicate_counts:
                local_dup[crate_name] = duplicate_counts[crate_name]
        group_committed = {target_name: committed[target_name] for target_name in promises if target_name in committed}
        payload = {
            "k": strip_package(identity, package, needs_archive and (acq.get("git_subdir") == None)),
            "tn": target_node,
        }
        # A member's metadata travels with its own lowering rather than the
        # shared plan, so editing one member leaves the others' steps cached.
        if identity in members_by_id:
            payload["mp"] = {key: value for key, value in package.items() if key not in ("dependencies", "features")}
        if dep_stubs:
            payload["ds"] = dep_stubs
        if needs_archive:
            payload["a"] = [acq["producer"], acq.get("git_subdir")] if acq.get("git_subdir") != None else [acq["producer"]]
        elif acq != None or package.get("_graph_producer"):
            payload["pr"] = acq["producer"] if acq != None else package.get("_graph_producer")
        if nested_members:
            payload["nm"] = nested_members
        if host_node != None:
            payload["hn"] = host_node
        if needs_host:
            payload["nh"] = 1
        if local_dup:
            payload["dc"] = local_dup
        if scope != "build":
            payload["sc"] = scope
            if identity in dev_variants:
                payload["sd"] = 1
        if consumer_name:
            payload["cn"] = consumer_name
        if readies:
            payload["rd"] = [[r["name"], r["context"]] for r in readies]
        if demands_by_name:
            payload["dm"] = {key: [boundary_code[ref] for ref in refs] for key, refs in demands_by_name.items()}
        if group_committed:
            payload["cm"] = group_committed
        if consumer_name and promises:
            payload["at"] = sorted(promises)
        return (payload, after, read, publish_proc_macro)

    def emit_unit_deferred(identity, scope, consumer_name, promises, gate, allow_dev, readies, demands_by_name, build_deps_map, nested_members = []):
        spec = build_unit_spec(identity, scope, consumer_name, promises, gate, allow_dev, readies, demands_by_name, nested_members)
        if spec == None:
            return
        payload, after, read, publish_proc_macro = spec
        after = sorted(_unique([plan_ref] + after))
        read[plan_ref] = ["plan.json"]
        unit_promises = dict(promises)
        unit_promises[gate] = "cargo_graph_definitions"
        completed.append(gate)
        payload["p"] = plan_name
        payload["g"] = gate
        if publish_proc_macro:
            payload["pm"] = 1
        pending_defs.append((gate, after, read, unit_promises, build_deps_map, payload))

    def emit_batch_deferred(batch, scope, gate):
        batch_promises = {}
        batch_ready = batch_ready_by_gate.get(gate) if scope == "build" else None
        if batch_ready != None:
            batch_promises[batch_ready] = "cargo_compile_unit"
        unit_payloads = []
        all_after = [plan_ref]
        all_read = {plan_ref: ["plan.json"]}
        batch_demands = []
        any_pm = False
        for identity in batch:
            if batch_ready != None:
                for context in ["target", "host"]:
                    if (identity, context) in built_units:
                        batch_demands.extend(fast_unit_demands(identity, context, "build", True, False, "./" + batch_ready))
            spec = build_unit_spec(identity, scope, "", {}, gate, False, [], {})
            if spec == None:
                continue
            payload, after, read, publish_pm = spec
            unit_payloads.append(payload)
            all_after.extend(after)
            for ref, paths in read.items():
                if ref in all_read:
                    all_read[ref] = sorted(_unique(all_read[ref] + paths))
                else:
                    all_read[ref] = paths
            if publish_pm:
                any_pm = True
        if not unit_payloads:
            return
        batch_demands = sorted(_unique(batch_demands))
        all_build_deps = {batch_ready: batch_demands} if (batch_ready != None and batch_demands) else {}
        batch_promises[gate] = "cargo_graph_definitions"
        completed.append(gate)
        batch_payload = {"p": plan_name, "g": gate, "u": unit_payloads}
        if batch_ready != None:
            batch_payload["br"] = batch_ready
            if batch_demands:
                batch_payload["bd"] = [boundary_code[ref] for ref in batch_demands]
        if any_pm:
            batch_payload["pm"] = 1
        pending_defs.append((gate, sorted(_unique(all_after)), all_read, batch_promises, all_build_deps, batch_payload))

    for batch in built_batches:
        gate = ext_build_gate[batch[0]]
        if len(batch) == 1:
            identity = batch[0]
            promises = {}
            readies = []
            demands_by_name = {}
            build_deps_map = {}
            for context in ["target", "host"]:
                if (identity, context) not in built_units:
                    continue
                ready = fast_boundaries[(identity, context, "build")].removeprefix("./")
                promises[ready] = "cargo_compile_unit"
                refs = fast_unit_demands(identity, context, "build", True, False, "./" + ready)
                if refs:
                    demands_by_name[ready] = refs
                    build_deps_map[ready] = refs
                readies.append({"name": ready, "context": context})
            emit_unit_deferred(identity, "build", "", promises, gate, False, readies, demands_by_name, build_deps_map)
        else:
            emit_batch_deferred(batch, "build", gate)

    for batch in test_batches:
        gate = ext_test_gate[batch[0]]
        if len(batch) == 1:
            emit_unit_deferred(batch[0], "test", "", {}, gate, False, [], {}, {})
        else:
            emit_batch_deferred(batch, "test", gate)

    member_dirs = {identity: _parent_dir(pkg["manifest_path"]) for identity, pkg in members_by_id.items()}
    for consumer, identity, package, build_promises, dev_promises, test_promises in consumer_scopes:
        my_dir = member_dirs[identity]
        nested = [[members_by_id[other_id]["name"], members_by_id[other_id]["version"], members_by_id[other_id]["manifest_path"]] for other_id, other_dir in sorted(member_dirs.items()) if other_id != identity and _cargo_path_within(other_dir, my_dir)]
        has_build_script = _cargo_build_script_target(prepared[identity]) != None
        is_proc_macro = prepared[identity].get("proc_macro", False)
        if build_promises:
            gate = member_build_gate[identity]
            build_context = "host" if is_proc_macro or (identity, "target") not in built_units else "target"
            target_demands = fast_unit_demands(identity, build_context, "build", has_build_script, False)
            host_demands = fast_unit_demands(identity, "host", "build", has_build_script, False)
            demands_by_name = {}
            build_deps_map = {}
            for name in build_promises:
                refs = host_demands if name.endswith("-host") else target_demands
                if refs:
                    demands_by_name[name] = refs
                all_refs = refs + committed.get(name, [])
                if all_refs:
                    build_deps_map[name] = all_refs
            emit_unit_deferred(identity, "build", consumer["name"], build_promises, gate, False, [], demands_by_name, build_deps_map, nested)
        if dev_promises:
            gate = member_dev_gate[identity]
            dev_context = "host" if is_proc_macro or (identity, "target") not in selected_units else "target"
            target_demands = fast_unit_demands(identity, dev_context, "test", has_build_script, False)
            host_demands = fast_unit_demands(identity, "host", "test", has_build_script, False)
            demands_by_name = {}
            build_deps_map = {}
            for name in dev_promises:
                refs = host_demands if (name.endswith("-host-dev") or name.endswith("-host")) else target_demands
                if refs:
                    demands_by_name[name] = refs
                all_refs = refs + committed.get(name, [])
                if all_refs:
                    build_deps_map[name] = all_refs
            emit_unit_deferred(identity, "dev", consumer["name"], dev_promises, gate, False, [], demands_by_name, build_deps_map, nested)
        if test_promises:
            gate = member_test_gate[identity]
            test_context = "host" if is_proc_macro or (identity, "target") not in selected_units else "target"
            target_demands = fast_unit_demands(identity, test_context, "test", has_build_script, True)
            demands_by_name = {}
            build_deps_map = {}
            for name in test_promises:
                if target_demands:
                    demands_by_name[name] = target_demands
                all_refs = target_demands + committed.get(name, [])
                if all_refs:
                    build_deps_map[name] = all_refs
            emit_unit_deferred(identity, "test", consumer["name"], test_promises, gate, True, [], demands_by_name, build_deps_map, nested)

    gate_refs = ["./" + item[0] for item in pending_defs]
    gate_idx = {ref: idx for idx, ref in enumerate(gate_refs)}
    n_gates = len(gate_refs)
    n_words = (n_gates + 29) // 30
    gate_children = {}
    gate_parents = {ref: [] for ref in gate_refs}
    outdeg = {}
    for gate, after, _, _, _, _ in pending_defs:
        g_ref = "./" + gate
        ch = [r for r in after if r in gate_idx and r != g_ref]
        gate_children[g_ref] = ch
        outdeg[g_ref] = len(ch)
        for c in ch:
            gate_parents[c].append(g_ref)
    topo_q = [ref for ref in gate_refs if outdeg[ref] == 0]
    topo_order = []
    q_head = 0
    for _ in range(n_gates):
        if q_head >= len(topo_q):
            break
        cur = topo_q[q_head]
        q_head += 1
        topo_order.append(cur)
        for p in gate_parents[cur]:
            outdeg[p] -= 1
            if outdeg[p] == 0:
                topo_q.append(p)
    topo_set = {ref: True for ref in topo_order}
    gate_anc = {}
    for ref in topo_order:
        mask = [0] * n_words
        for c in gate_children[ref]:
            c_idx = gate_idx[c]
            mask[c_idx // 30] |= 1 << (c_idx % 30)
            c_mask = gate_anc[c]
            for w in range(n_words):
                mask[w] |= c_mask[w]
        gate_anc[ref] = mask

    deferred = []
    referenced_gates = {}
    for gate, after, read, promises, build_deps_map, payload in pending_defs:
        g_ref = "./" + gate
        if g_ref in topo_set:
            gate_after = [r for r in after if r in topo_set]
            reduced_after = []
            for r in after:
                if r not in topo_set or r in read:
                    reduced_after.append(r)
                    continue
                r_idx = gate_idx[r]
                w = r_idx // 30
                bit = 1 << (r_idx % 30)
                covered = False
                for other in gate_after:
                    if other != r and (gate_anc[other][w] & bit) != 0:
                        covered = True
                        break
                if not covered:
                    reduced_after.append(r)
        else:
            reduced_after = after
        for r in reduced_after:
            if r in gate_idx:
                referenced_gates[r] = True
        deferred.append(defer_graph(
            key = gate,
            after = reduced_after,
            read = read,
            implementation = "cargo_graph_lower_unit",
            promises = promises,
            build_deps = build_deps_map,
            args = _cargo_pack_args(payload),
        ))

    def_after = sorted(["./" + gate for gate in completed if ("./" + gate) not in referenced_gates])
    if not def_after:
        def_after = sorted(["./" + gate for gate in completed])
    deferred.append(defer_graph(key = args["definitions"], after = def_after, implementation = "cargo_graph_definitions_complete", promises = {args["definitions"]: "cargo_graph_definitions"}, args = {"definitions": args["definitions"]}))
    return deferred

def _cargo_lower_single_unit(ctx, plan, original, pkg_table, registries, args, gate_name, pm_gate_cache, local_pm):
    raw_pkg = args["k"]
    pkg_idx = None
    if type(raw_pkg) == "int":
        pkg_idx = raw_pkg
        package = args["mp"]
    elif type(raw_pkg) == "list":
        pkg_idx = raw_pkg[0]
        row = pkg_table[pkg_idx]
        package = {
            "name": row[0],
            "version": row[1],
            "source": _cargo_fast_decode_source(row[2]),
        }
        if len(raw_pkg) > 1 and raw_pkg[1] != None:
            package["checksum"] = raw_pkg[1]
        if len(raw_pkg) > 2 and raw_pkg[2]:
            package["_graph_directory"] = True
            if type(raw_pkg[2]) == "list":
                package["_graph_directory_checksum"] = raw_pkg[2][0]
                package["_graph_directory_manifest"] = raw_pkg[2][1]
        if len(raw_pkg) > 3 and raw_pkg[3] != None:
            package["_graph_git_subdir"] = raw_pkg[3]
    else:
        package = raw_pkg
    acq = args.get("a")
    producer = acq[0] if acq != None else args.get("pr")
    if acq != None:
        output = _cargo_graph_input(ctx, acq[0])
        git_subdir = acq[1] if len(acq) > 1 else None
        if git_subdir != None:
            package = dict(package, _graph_source_root = output["output"] + ("/" + git_subdir if git_subdir else ""), _graph_producer = acq[0])
        else:
            if package.get("_graph_directory"):
                _cargo_directory_validate(output, package)
            document = toml_decode(output["files"]["Cargo.toml"])
            root = _workspace_absolute(output["output"])
            readmes = [name for name in _CARGO_DEFAULT_READMES if name in output["entries"] and host_file_exists(root + "/" + name)]
            manifest = _cargo_manifest_package(document, root, registries = registries, files = readmes)
            if manifest["name"] != package["name"] or manifest["version"] != package["version"]:
                fail("Cargo archive manifest disagrees with its selected registry identity")
            targets = _cargo_manifest_targets(manifest, document, output["entries"])
            package = dict(manifest, source = package["source"], checksum = package.get("checksum"), targets = targets, proc_macro = any(["proc-macro" in target["kind"] for target in targets]), _graph_source_root = output["output"])
    if pkg_idx != None and package.get("proc_macro", False):
        local_pm[pkg_idx] = True
    identity = _cargo_solver_identity(package)
    pkg_id = _json_encode(list(identity))
    is_member = bool(args.get("cn"))
    needs_host = bool(args.get("nh"))
    pkg_entry = dict(
        package,
        id = pkg_id,
        _graph_inventory_source = package["source"],
        source = None if package["source"].startswith("path+") else package["source"],
        _graph_host_source_root = _cargo_package_root(package) if package["source"].startswith("path+") else "",
        _graph_share_host = not needs_host,
        _graph_member_host = is_member and needs_host and not package.get("proc_macro", False),
    )
    dep_stubs = []
    dep_ids = []
    dev_var_ids = {pkg_id: True} if args.get("sd") else {}
    for entry in args.get("ds") or []:
        dep_idx = entry[0]
        row = pkg_table[dep_idx]
        name, version, raw_src, links = row[0], row[1], row[2], row[3]
        flags = entry[1]
        src = _cargo_fast_decode_source(raw_src)
        dep_id = _json_encode([name, version, src])
        dep_ids.append(dep_id)
        is_dep_member = bool(flags & 1)
        is_dep_pm = bool(flags & 2)
        share_host = bool(flags & 4)
        member_host = bool(flags & 8)
        if flags & 16:
            dev_var_ids[dep_id] = True
        if not is_dep_member:
            if len(entry) > 2 and entry[2] != None:
                g_ref = entry[2]
                cached_pm = pm_gate_cache.get(g_ref)
                if cached_pm == None:
                    raw = _cargo_graph_input(ctx, g_ref)["files"]["plan.json"]
                    if raw == "1":
                        cached_pm = True
                    elif raw == "0":
                        cached_pm = False
                    else:
                        cached_pm = {item: True for item in json_decode(raw)}
                    pm_gate_cache[g_ref] = cached_pm
                if cached_pm == True or (type(cached_pm) == "dict" and cached_pm.get(dep_idx, False)):
                    is_dep_pm = True
                    share_host = True
            elif local_pm.get(dep_idx, False):
                is_dep_pm = True
                share_host = True
        stub = {
            "id": dep_id,
            "name": name,
            "version": version,
            "source": None if src.startswith("path+") else src,
            "links": links,
            "workspace_member": is_dep_member,
            "proc_macro": is_dep_pm,
            "_graph_share_host": share_host,
            "_graph_member_host": member_host,
        }
        if is_dep_member:
            extra = row[4]
            stub["targets"] = [{"kind": ["proc-macro" if is_dep_pm else "lib"], "name": extra[0]}] if extra[0] != None else []
            stub["manifest_path"] = extra[1]
        dep_stubs.append(stub)
    nested_members = []
    for nm in args.get("nm") or []:
        nm_id = _json_encode([nm[0], nm[1], "path+" + _parent_dir(nm[2])])
        nested_members.append({"id": nm_id, "name": nm[0], "manifest_path": nm[2], "source": None, "targets": []})
    all_pkgs = [pkg_entry] + dep_stubs + nested_members
    members = ([pkg_id] if is_member else []) + [stub["id"] for stub in dep_stubs if stub.get("workspace_member", False)] + [m["id"] for m in nested_members]
    if not members:
        members = ["__none__"]
    decoded_target = _cargo_fast_decode_node(pkg_id, args["tn"], dep_ids)
    decoded_host = _cargo_fast_decode_node(pkg_id, args["hn"], dep_ids) if args.get("hn") != None else None
    target_nodes = [decoded_target]
    if package.get("proc_macro", False) and decoded_host != None:
        merged_features = sorted(_unique((decoded_target.get("features") or []) + (decoded_host.get("features") or [])))
        merged_deps = {}
        for dep in (decoded_target.get("deps") or []) + (decoded_host.get("deps") or []):
            key = (dep["name"], dep["pkg"])
            merged_deps[key] = merged_deps.get(key, []) + dep["dep_kinds"]
        host_nodes = [{
            "id": pkg_id,
            "features": merged_features,
            "_graph_host_only": decoded_host.get("_graph_host_only", False),
            "deps": [{"name": name, "pkg": child, "dep_kinds": kinds} for (name, child), kinds in sorted(merged_deps.items())],
        }]
    else:
        host_nodes = [decoded_host] if decoded_host != None else [decoded_target]
    if needs_host:
        all_pkgs.append({"id": "__host_root__", "name": "__host_root__", "version": "0.0.0", "source": "synthetic", "targets": []})
        host_trigger = {"id": "__host_root__", "features": [], "_graph_host_only": True, "deps": [{"name": "", "pkg": pkg_id, "dep_kinds": [{"kind": None, "target": None}]}]}
        target_nodes.append(host_trigger)
        host_nodes.append(host_trigger)
    slice_local = plan["local"] if is_member else plan["external_local"]
    default_members = [pkg_id] if is_member and _parent_dir(package["manifest_path"]) in slice_local["default_members"] else []
    duplicate_counts = args.get("dc") or {}
    metadata = {
        "packages": all_pkgs,
        "_struo_workspace_inputs": slice_local["manifest_inputs"],
        "workspace_root": slice_local["root"],
        "workspace_members": members,
        "workspace_default_members": default_members,
        "resolve": {"nodes": target_nodes},
        "_struo_duplicate_counts": duplicate_counts,
    }
    host_metadata = dict(metadata, resolve = {"nodes": host_nodes})
    split_host = needs_host or any([not stub.get("_graph_share_host", True) for stub in dep_stubs])
    emit_package_ids = {pkg_id: True}
    resolution = _cargo_metadata_resolution(dict(original, attrs = dict(original["attrs"], split_host_variants = split_host)), metadata, host_metadata, emit_package_ids = emit_package_ids)
    raw_targets = _cargo_workspace_emit(original, dict(resolution, metadata = metadata, host_metadata = host_metadata, split_host = split_host, emit_package_ids = emit_package_ids))["targets"]
    examples = _cargo_example_names([pkg_entry]) if is_member else {}
    scope = args.get("sc") or "build"
    if scope == "build":
        targets = [target for target in raw_targets if target["kind"] != "rust_test" and target["name"] not in examples]
    else:
        dev_variants = _cargo_dev_variant_keys(all_pkgs, dev_var_ids, _rust_target(original), duplicate_counts)
        renamed = _cargo_dev_variant_targets([], raw_targets, dev_variants, examples)
        if is_member:
            allowed = {name: True for name in (args.get("at") or [])}
            targets = [target for target in renamed if target["name"] in allowed]
        else:
            targets = renamed
    linked = {(_cargo_workspace_name(p["name"]) if p["id"] in members else _cargo_target_name(p, duplicate_counts, _rust_target(original))): True for p in all_pkgs if p.get("links")}
    if not is_member and producer:
        for target in targets:
            target.setdefault("dependencies", {})["source_deps"] = ["./" + producer]
    boundary_table = plan.get("boundaries") or []
    demands = {}
    for d_key, codes in (args.get("dm") or {}).items():
        demands[d_key] = ["./" + boundary_table[code] for code in codes]
    if is_member:
        committed = args.get("cm") or {}
        res_dep = ["./" + gate_name] if scope == "build" and plan["build_definitions"] != plan["definitions"] else ["./" + plan["definitions"]]
        for target in targets:
            target.setdefault("dependencies", {})["resolution_deps"] = res_dep
            if target["name"] in committed:
                target["dependencies"]["acquisition_deps"] = committed[target["name"]]
            if target["name"] in demands:
                target["dependencies"]["readiness_deps"] = demands[target["name"]]
    emitted_names = {target["name"]: True for target in targets}
    readies = args.get("rd") or []
    if readies:
        base = _cargo_target_name(package, duplicate_counts, _rust_target(original))
        host_only = decoded_target.get("_graph_host_only", False)
        for ready in readies:
            ready_name, unit_context = ready[0], ready[1]
            name = (base + "-host") if (unit_context == "host" or host_only) and (base + "-host") in emitted_names else base
            if name not in emitted_names:
                fail("Cargo manifest-ready boundary has no selected compile unit")
            unit_target = {"name": ready_name, "kind": "cargo_compile_unit", "deps": ["./" + name]}
            if ready_name in demands:
                unit_target["dependencies"] = {"readiness_deps": demands[ready_name]}
            targets.append(unit_target)
    return _cargo_split_build_scripts(targets, linked), package.get("proc_macro", False), pkg_idx

def cargo_graph_lower_unit(ctx):
    args = _cargo_unpack_args(ctx["args"])
    plan = _cargo_decode_plan(_cargo_graph_input(ctx, args["p"])["files"]["plan.json"])
    original = plan["ctx"]
    pkg_table = plan["pkgs"]
    registries = {name: value["index"] for name, value in (_cargo_config_document(original).get("registries") or {}).items() if value.get("index")}
    pm_gate_cache = {}
    local_pm = {}
    gate_name = args["g"]
    if "u" in args:
        all_targets = []
        pm_found = []
        for unit_args in args["u"]:
            unit_targets, is_pm, pkg_idx = _cargo_lower_single_unit(ctx, plan, original, pkg_table, registries, unit_args, gate_name, pm_gate_cache, local_pm)
            all_targets.extend(unit_targets)
            if is_pm and pkg_idx != None:
                pm_found.append(pkg_idx)
        batch_ready = args.get("br")
        if batch_ready != None:
            unit_refs = sorted(_unique(["./" + t["name"] for t in all_targets if t["kind"] in ("rust_library", "rust_proc_macro")]))
            unit_target = {"name": batch_ready, "kind": "cargo_compile_unit", "deps": unit_refs}
            batch_bd = args.get("bd")
            if batch_bd:
                boundary_table = plan.get("boundaries") or []
                unit_target["dependencies"] = {"readiness_deps": ["./" + boundary_table[code] for code in batch_bd]}
            all_targets.append(unit_target)
        gate_target = {"name": gate_name, "kind": "cargo_graph_definitions"}
        if args.get("pm"):
            gate_target["attrs"] = {"plan": _json_encode(pm_found)}
        all_targets.append(gate_target)
        return {"targets": all_targets}
    targets, is_pm, _ = _cargo_lower_single_unit(ctx, plan, original, pkg_table, registries, args, gate_name, pm_gate_cache, local_pm)
    gate_target = {"name": gate_name, "kind": "cargo_graph_definitions"}
    if args.get("pm"):
        gate_target["attrs"] = {"plan": "1" if is_pm else "0"}
    targets.append(gate_target)
    return {"targets": targets}

def _cargo_graph_acquire(args, answer):
    if args.get("locking") != None:
        return _cargo_struo_lock_output(args, answer)
    if args.get("publication") != None:
        return _cargo_graph_lock_output(args, answer)
    selected = {_cargo_solver_identity(package): True for package in answer["selection"]["packages"]}
    packages = [_cargo_registry_unpack(package) for package in args["packages"] if _cargo_solver_identity(package) in selected]
    _cargo_bind_validate(args["ctx"], [package["name"] for package in packages])
    targets = []
    acquisitions = []
    emitted_git = {}
    units = {tuple(unit["package"]): True for unit in answer["units"]}
    locked = {_cargo_solver_identity(package): package for package in args["locked"]}
    for package in packages:
        if package.get("workspace_member", False) or package["source"].startswith("path+"):
            continue
        if package["source"].startswith("git+"):
            if package.get("_graph_git_has_submodules") and _cargo_solver_identity(package) in units:
                name = _cargo_graph_name(args["ctx"], ["git-source", package["_graph_git_url"], package["_graph_git_revision"]])
                if name not in emitted_git:
                    targets.append({"name": name, "kind": "cargo_source", "attrs": _cargo_git_source_attrs(args, package["_graph_git_url"], package["_graph_git_revision"], "recursive")})
                    emitted_git[name] = True
                acquisitions.append({"producer": name, "identity": list(_cargo_solver_identity(package)), "git_subdir": package.get("_graph_git_subdir", "")})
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
    args = dict(args, packages = packages, selection = answer["selection"], acquisitions = acquisitions, pinned = None, observed = [], pending = [])
    if args.get("dependency_set"):
        return {"targets": targets, "deferred": [_cargo_graph_set_lowering(args)]}
    deferred = _cargo_graph_consumer_lowering(args, answer, plan_targets = targets)
    return {"targets": targets, "deferred": deferred}

def cargo_graph_lower(ctx):
    args = _cargo_unpack_args(ctx["args"])
    inputs_index = _cargo_graph_inputs_index(ctx)
    if "plan_producer" in args:
        plan = _cargo_decode_plan(_cargo_graph_input_from(inputs_index, args["plan_producer"])["files"]["plan.json"])
        all_packages = plan["packages"]
        all_selection = plan["selection"]
        all_acquisitions = plan["acquisitions"]
        needs_test = any([lowering["scope"] != "build" for lowering in args["lowerings"]])
        if plan["all_sources"]:
            group_packages = all_packages
            group_selection = {"packages": [entry for entry in all_selection if entry != None]}
            group_roots = plan["roots"]
            group_duplicate_counts = plan["duplicate_counts"]
            group_dev_variants = plan["dev_variants"] if needs_test else []
            slice_local = plan["local"]
            group_acquisitions = all_acquisitions
        else:
            req_indices = args["required"]
            group_packages = [all_packages[i] for i in req_indices]
            group_selection = {"packages": [all_selection[i] for i in req_indices if all_selection[i] != None]}
            root_keys = {}
            group_names = {}
            req_ids = {}
            for pkg in group_packages:
                root_keys[(pkg["name"], pkg["source"])] = True
                group_names[pkg["name"]] = True
                req_ids[_cargo_solver_identity(pkg)] = True
            group_roots = [root for root in plan["roots"] if (root["name"], root["source"]) in root_keys]
            group_duplicate_counts = {crate_name: plan["duplicate_counts"][crate_name] for crate_name in sorted(group_names) if crate_name in plan["duplicate_counts"]}
            group_dev_variants = [identity for identity in plan["dev_variants"] if tuple(identity) in req_ids] if needs_test else []
            has_members = any([pkg.get("workspace_member", False) for pkg in group_packages])
            slice_local = plan["local"] if has_members else plan["external_local"]
            group_acquisitions = [all_acquisitions[i] for i in args["acquisitions"]]
        lowerings = [dict(lowering, emit = [list(_cargo_solver_identity(all_packages[i])) for i in lowering["emit"]]) for lowering in args["lowerings"]]
        args = {
            "ctx": plan["ctx"],
            "local": slice_local,
            "packages": group_packages,
            "selection": group_selection,
            "roots": group_roots,
            "resolver": plan["resolver"],
            "host": plan["host"],
            "target": plan["target"],
            "split_host": plan["split_host"],
            "definitions": plan["definitions"],
            "build_definitions": plan["build_definitions"],
            "duplicate_counts": group_duplicate_counts,
            "sliced": not plan["all_sources"],
            "committed": args["committed"],
            "dev_variants": group_dev_variants,
            "acquisitions": group_acquisitions,
            "lowerings": lowerings,
        }
    acquired = {}
    for acquisition in args["acquisitions"]:
        acquired[tuple(acquisition["identity"])] = (_cargo_graph_input_from(inputs_index, acquisition["producer"]), acquisition["producer"], acquisition.get("git_subdir"))
    packages = []
    producers = {_cargo_solver_identity(package): package["_graph_producer"] for package in args["packages"] if package.get("_graph_producer")}
    for package in args["packages"]:
        source = acquired.get(_cargo_solver_identity(package))
        if source != None:
            output, producer, git_subdir = source
            if git_subdir != None:
                package = dict(package, _graph_source_root = output["output"] + ("/" + git_subdir if git_subdir else ""), _graph_producer = producer)
                producers[_cargo_solver_identity(package)] = producer
                packages.append(package)
                continue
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
    lowerings = args.get("lowerings")
    if lowerings == None and args.get("emit") != None:
        lowerings = [{field: args.get(field) for field in ["emit", "consumer", "gate", "ready", "unit_identity", "demands"]}]
    needs_test = lowerings == None or any([lowering.get("scope") != "build" for lowering in lowerings])
    answer = _cargo_graph_contexts(args, packages, include_dev = needs_test)
    active = {tuple(unit["package"]): True for unit in answer["units"]}
    packages = [package for package in packages if _cargo_solver_identity(package) in active]
    ids = {_cargo_solver_identity(package): _json_encode(list(_cargo_solver_identity(package))) for package in packages}
    units = {(tuple(unit["package"]), unit["context"]): unit for unit in answer["units"]}
    built = {(tuple(unit["package"]), unit["context"]): unit for unit in answer["build_units"]}
    members = [ids[_cargo_solver_identity(package)] for package in packages if package.get("workspace_member", False)]
    explicit_duplicates = args.get("duplicate_counts")

    # A scope names host variants from its own units: `cargo build` compiles a
    # package twice only when its build units differ by context, whatever
    # tests add, so build definitions never wait on test-only archives.
    def scoped_metadata(scoped_units):
        variants = _cargo_host_variants(scoped_units, [max(4000000, len(packages) * 32000)])
        metadata = {"packages": [dict(package, id = ids[_cargo_solver_identity(package)], source = None if package["source"].startswith("path+") else package["source"], _graph_host_source_root = _cargo_package_root(package) if package["source"].startswith("path+") else "", _graph_share_host = not args["split_host"] and _cargo_solver_identity(package) not in variants, _graph_member_host = (args["split_host"] or _cargo_solver_identity(package) in variants) and (_cargo_solver_identity(package), "host") in scoped_units and not package.get("proc_macro", False)) for package in packages], "_struo_workspace_inputs": args["local"]["manifest_inputs"], "workspace_root": args["local"]["root"], "workspace_members": members, "workspace_default_members": [ids[_cargo_solver_identity(package)] for package in packages if package.get("workspace_member", False) and _parent_dir(package["manifest_path"]) in args["local"]["default_members"]], "resolve": {"nodes": _cargo_local_nodes(answer["packages"], scoped_units, ids, "target")}}
        if explicit_duplicates != None:
            metadata["_struo_duplicate_counts"] = explicit_duplicates
        return metadata, dict(metadata, resolve = {"nodes": _cargo_local_nodes(answer["packages"], scoped_units, ids, "host")}), args["split_host"] or bool(variants)

    build_metadata, build_host_metadata, build_split_host = scoped_metadata(built)
    if needs_test:
        metadata, host_metadata, split_host = scoped_metadata(units)
    else:
        metadata, host_metadata, split_host = build_metadata, build_host_metadata, build_split_host
    duplicate_counts = explicit_duplicates if explicit_duplicates != None else _cargo_duplicate_counts(metadata["packages"], {member: True for member in members})
    # Every lowering names the same `-dev` variants as the plan that promised
    # them. Re-solving here sees only the archives this lowering acquired, such
    # as which registry packages are procedural macros, so it can disagree.
    dev_variants = _cargo_dev_variant_keys(metadata["packages"], {ids[tuple(identity)]: True for identity in args["dev_variants"] if tuple(identity) in ids}, _rust_target(args["ctx"]), duplicate_counts) if needs_test else {}
    original = args["ctx"]

    # Cargo requires a build script of every package that declares `links`.
    linked = {(_cargo_workspace_name(package["name"]) if package["id"] in members else _cargo_target_name(package, duplicate_counts, _rust_target(original))): True for package in metadata["packages"] if package.get("links")}
    by_name = {_cargo_target_name(package, duplicate_counts, _rust_target(original)): producers.get(_cargo_solver_identity(package)) for package in metadata["packages"] if package.get("source") != None}

    def attach_sources(targets):
        for target in targets:
            producer = by_name.get(target["name"].removesuffix("-dev").removesuffix("-host"))
            if producer:
                target.setdefault("dependencies", {})["source_deps"] = ["./" + producer]

    if args.get("dependency_set"):
        resolution = _cargo_metadata_resolution(dict(original, attrs = dict(original["attrs"], split_host_variants = split_host)), metadata, host_metadata)
        targets = _cargo_resolver_target_specs(original, resolution["specs"])
        attach_sources(targets)
        attrs = _cargo_dependency_set_attrs(resolution)
        dependency_set = {"name": args["dependency_set"], "kind": "cargo_dependency_set", "deps": ["./" + target["name"] for target in targets], "attrs": attrs}
        names = [package["name"] for package in args["packages"] if package.get("workspace_member", False)]
        return {"targets": _cargo_split_build_scripts(targets, linked) + [dependency_set] + _cargo_member_sets(original, names, attrs)}
    emit_package_ids = None
    if lowerings != None:
        emit_package_ids = {}
        for lowering in lowerings:
            emitted_ids = {ids[tuple(identity)]: True for identity in lowering["emit"] if tuple(identity) in ids}
            lowering["_emitted_ids"] = emitted_ids
            for package in metadata["packages"]:
                if (package["id"] in emitted_ids and package["id"] not in members) or (package["id"] in members and package["name"] == lowering["consumer"]):
                    emit_package_ids[package["id"]] = True
    def emit(metadata, host_metadata, split_host, emit_package_ids):
        resolution = _cargo_metadata_resolution(dict(original, attrs = dict(original["attrs"], split_host_variants = split_host)), metadata, host_metadata, emit_package_ids = emit_package_ids)
        return _cargo_workspace_emit(original, dict(resolution, metadata = metadata, host_metadata = host_metadata, split_host = split_host, emit_package_ids = emit_package_ids))["targets"]

    build_ids = {ids[identity]: True for identity, _ in built if identity in ids}

    # Libraries, binaries and the packages they reach take their definitions
    # from the graph `cargo build` selects, in every lowering, so a lowering
    # that also emits tests defines them exactly as a build-only one does.
    # Tests, examples and `-dev` variants come from the graph `cargo test`
    # selects.
    examples = _cargo_example_names(metadata["packages"])
    targets = [target for target in emit(build_metadata, build_host_metadata, build_split_host, {package_id: True for package_id in (build_ids if emit_package_ids == None else emit_package_ids) if package_id in build_ids}) if target["kind"] != "rust_test" and target["name"] not in examples]
    build_names = {target["name"]: True for target in targets}
    if needs_test:
        targets.extend([target for target in _cargo_dev_variant_targets([], emit(metadata, host_metadata, split_host, emit_package_ids), dev_variants, examples) if target["name"] not in build_names])
    attach_sources(targets)
    if lowerings == None:
        return {"targets": _cargo_split_build_scripts(targets, linked)}
    committed = args["committed"] if "committed" in args else _cargo_graph_committed(args)
    package_names = {package["id"]: _cargo_target_name(package, duplicate_counts, _rust_target(original)) for package in metadata["packages"]}
    by_consumer = {}
    for lowering in lowerings:
        by_consumer.setdefault(lowering["consumer"], []).append(lowering)
    selected = {}
    for lowering in lowerings:
        for package_id in lowering["_emitted_ids"]:
            if package_id not in members:
                selected[package_names[package_id]] = True
    emitted = []
    emitted_names = {}
    for target in targets:
        package = target["attrs"].get("cargo_package")
        scope = "build" if target["name"] in build_names else "test"
        # A lowering emits a workspace package's targets only in the scopes it
        # was asked for; records from before scopes existed own both.
        owners = [lowering for lowering in by_consumer.get(package) or [] if lowering.get("scope", scope) == scope] if package != None else None
        if not owners and (package != None or target["name"].removesuffix("-dev").removesuffix("-host") not in selected):
            continue
        if owners:
            if scope == "build" and args.get("build_definitions", args["definitions"]) != args["definitions"]:
                target.setdefault("dependencies", {})["resolution_deps"] = sorted(_unique(["./" + owner["gate"] for owner in owners]))
            else:
                target.setdefault("dependencies", {})["resolution_deps"] = ["./" + args["definitions"]]
            if target["name"] in committed:
                target["dependencies"]["acquisition_deps"] = committed[target["name"]]
            for lowering in owners:
                if target["name"] in lowering["demands"]:
                    target["dependencies"]["readiness_deps"] = lowering["demands"][target["name"]]
        emitted.append(target)
        emitted_names[target["name"]] = True
    targets = emitted
    for lowering in lowerings:
        targets.append({"name": lowering["gate"], "kind": "cargo_graph_definitions"})
        if lowering.get("ready") != None:
            unit_id = tuple(lowering["unit_identity"])
            unit_context = lowering.get("unit_context", "target")
            scoped = built if lowering.get("scope", "build") == "build" else units
            base = package_names[ids[unit_id]]
            host_only = (unit_id, "target") not in scoped and (unit_id, "host") in scoped
            name = (base + "-host") if (unit_context == "host" or host_only) and (base + "-host") in emitted_names else base
            if name not in emitted_names:
                fail("Cargo manifest-ready boundary has no selected compile unit")
            unit_target = {"name": lowering["ready"], "kind": "cargo_compile_unit", "deps": ["./" + name]}
            if lowering["ready"] in lowering["demands"]:
                unit_target["dependencies"] = {"readiness_deps": lowering["demands"][lowering["ready"]]}
            targets.append(unit_target)
    return {"targets": _cargo_split_build_scripts(targets, linked)}

# With `dependency_set`, resolves the external packages of the workspace for
# first-party targets that a manifest declares itself.
def _cargo_graph_resolver(ctx, publish = False, dependency_set = False):
    if not _rust_attr(ctx, "metadata_refresh", "retained-v1").strip():
        _diagnostic_fail("cargo.metadata_refresh", "metadata_refresh", "Cargo metadata_refresh must not be blank", "Set a nonblank observation identity, such as retained-v1 or refresh-v2.")
    locking = struo_lock_request(ctx)
    if _rust_attr(ctx, "metadata_file", "") or _rust_attr(ctx, "vendor_dir", ""):
        if locking != None and dependency_set:
            return {"targets": [_cargo_struo_lock_target(ctx, {}, ["`" + ctx["label"]["id"] + "` takes its versions from metadata_file or vendor_dir, so it has no pins. Remove both to pin it here."])]}
        if locking != None:
            _diagnostic_fail("lock.unsupported", "metadata_file", "`struo lock` cannot pin a Cargo workspace that imports metadata_file or vendor_dir", "Remove metadata_file and vendor_dir so Struo resolves the workspace.")
        return None
    local = _cargo_local_packages(ctx, _package_relative(ctx, _rust_attr(ctx, "manifest", "Cargo.toml")), external = True)
    # Builds apply `[patch]`; lockfile proposals cannot record it yet.
    if local == None or (publish and local["document"].get("patch")):
        fail("Cargo graph patch/replace resolution is not implemented; native resolution will not be invoked")
    packages = local["packages"]
    if not publish and not any([dependency.get("source") and not dependency["source"].startswith("path+") for package in packages for dependency in package["dependencies"] if dependency.get("kind") != "dev" or package["workspace_member"]]):
        return None if locking == None else {"targets": [_cargo_struo_lock_target(ctx, {})]}
    proposal = "cargo_lock_output" if publish else "lock_proposal"
    proposing = publish or locking != None
    roots = _cargo_local_roots(ctx, local)
    ids = {_cargo_solver_identity(package): _json_encode(list(_cargo_solver_identity(package))) for package in packages}
    prepared = _cargo_selection_packages(packages, [max(1000000, len(packages) * 16000)])
    # The seed promises each member's targets before resolution, so it enables
    # the features other members ask of it, as a workspace build would.
    seed_roots = _cargo_member_incoming_roots(packages, roots)
    nodes = [{"id": ids[_cargo_solver_identity(package)], "deps": [], "features": _cargo_feature_closure(package, seed_roots[index]["features"], default_features = seed_roots[index]["default_features"])["features"]} for index, package in enumerate([package for package in prepared if package.get("workspace_member", False)])]
    metadata = {"packages": [dict(package, id = ids[_cargo_solver_identity(package)], source = None) for package in packages], "_struo_workspace_inputs": local["manifest_inputs"], "workspace_root": local["root"], "workspace_members": [ids[_cargo_solver_identity(package)] for package in packages if package["workspace_member"]], "resolve": {"nodes": nodes}}
    probe = _rust_which("rustc")
    sysroot = host_cached_command([probe, "--print", "sysroot"], inputs = []).strip()
    rustc = sysroot + "/bin/" + _host_exe("rustc")
    version = host_cached_command([rustc, "--version", "--verbose"], inputs = [])
    host_triple = _rust_host_triple_from_version(version)
    if not proposing:
        ctx = dict(ctx, _cargo_rustc = [rustc, host_triple])
        ctx = dict(ctx, _cargo_shared_attrs = _cargo_shared_attrs(ctx))
    if proposing or dependency_set:
        name = ctx["label"]["name"] + ("_proposal" if proposing else "_set")
        seed = {"targets": [{"name": name, "kind": proposal if proposing else "cargo_dependency_set", "attrs": {}}], "roots": ["./" + name], "attrs": {} if proposing else {"_cargo_resolved": True}}
        if not proposing:
            names = [package["name"] for package in packages if package["workspace_member"]]
            seed["targets"].extend(_cargo_member_sets(ctx, names))
            seed["dependents"] = _cargo_member_set_dependents(ctx, names)
    else:
        seed = _cargo_workspace_emit(ctx, {"metadata": metadata, "specs": [], "split_host": False})
    host = _cargo_local_platform(rustc, host_triple)
    target_platform = host if not _rust_target(ctx) or _rust_target(ctx) == host_triple else _cargo_local_platform(rustc, _rust_target(ctx))
    document = local["document"]
    resolver = (document.get("workspace") or {}).get("resolver", document.get("package", {}).get("resolver"))
    if resolver == None:
        root_package = [package for package in packages if _parent_dir(package["manifest_path"]) == local["root"]]
        edition = root_package[0]["edition"] if root_package else "2015"
        resolver = "3" if edition == "2024" else ("2" if edition == "2021" else "1")
    reachable_members = None
    if not proposing and not dependency_set and not local.get("git_patches"):
        scoped = _cargo_scope_workspace_selection(ctx, local, packages, prepared, ids, roots, seed["targets"], resolver, host, target_platform)
        if scoped != None:
            roots = scoped["roots"]
            seed = scoped["seed"]
            reachable_members = scoped["members"]
    lock_path = _rust_attr(ctx, "lockfile", "Cargo.lock")
    lock = (ctx.get("files") or {}).get(lock_path)
    raw_files = ctx.get("files") or {}
    config_files = {path: raw_files[path] for path in _CARGO_CONFIG_PATHS if path in raw_files}
    resolver_ctx = dict(
        {key: value for key, value in ctx.items() if key != "requested_targets"},
        files = config_files,
        _cargo_manifest_profile = document.get("profile") or {},
    )
    resolver_local = {"root": local["root"], "manifest_inputs": local["manifest_inputs"], "default_members": local["default_members"]}
    pins = struo_lock_read(ctx, _CARGO_STRUO_LOCK) if not publish else None

    # Skipping a lockfile that the target does not declare would silently
    # upgrade every crate on the first `struo lock`.
    if locking != None and pins == None and lock == None:
        undeclared = workspace_root().rstrip("/") + "/" + _package_relative(ctx, lock_path)
        lock = host_file_read(undeclared) if host_file_exists(undeclared) else None
    locked = _cargo_struo_lock_packages(ctx, pins) if pins != None else (_cargo_lock_packages(toml_decode(lock), retain_replacements = True) if lock != None else [])
    args = {"ctx": resolver_ctx, "local": resolver_local, "packages": packages, "git_patches": local.get("git_patches", []), "roots": roots, "resolver": resolver, "host": host, "target": target_platform, "split_host": _cargo_requires_host_variants(ctx, _rust_target(ctx), host_triple), "rustc_version": version.split(" ")[1], "rust_policy": (_cargo_config_document(ctx).get("resolver") or {}).get("incompatible-rust-versions"), "locked": locked, "seen": {}, "registries": {}, "round": 0, "promises": {target["name"]: target["kind"] for target in seed["targets"]}}
    args["registry_packages"] = []
    args["consumers"] = []
    for package in packages if not dependency_set else []:
        if package["workspace_member"] and (reachable_members == None or package["name"] in reachable_members):
            promises = {target["name"]: target["kind"] for target in seed["targets"] if target["attrs"].get("cargo_package") == package["name"]}
            examples = _cargo_example_names([package])
            args["consumers"].append({"identity": list(_cargo_solver_identity(package)), "name": package["name"], "promises": promises, "tests": sorted([name for name, kind in promises.items() if kind == "rust_test" or name in examples])})
    args["definitions"] = _cargo_graph_name(ctx, ["definitions"])
    if dependency_set:
        args["dependency_set"] = seed["targets"][0]["name"]
    if publish:
        policy = _rust_attr(ctx, "update", "retained")
        if policy not in ["retained", "all"]:
            fail("Cargo lock update must be `retained` or `all`")
        args["publication"] = _cargo_lock_snapshot(ctx, local, lock)
        args["publication_locked"] = args["locked"]
        if policy == "all":
            args["locked"] = []
    else:
        if locking != None:
            args["locking"] = locking
            args["publication_locked"] = locked
            args["lock_mode"] = "check"
            args["imported"] = lock_path if pins == None and lock != None else None
        elif pins != None:
            args["lock_mode"] = "build"
        args["pinned"] = _cargo_graph_pinned(args["locked"])
        if args["pinned"] and _rust_attr(ctx, "metadata_refresh", "retained-v1") == "retained-v1":
            args["ctx"] = dict(resolver_ctx, _cargo_cache_root = _cargo_cache_root())
    if locking != None and locking["update"]:
        args["locked"] = _cargo_struo_lock_update(locked, locking["update"])
        result = _cargo_struo_lock_solve(args)
    else:
        result = _cargo_graph_round(args)
    result["roots"] = seed["roots"]
    result["attrs"] = seed["attrs"]
    if seed.get("dependents"):
        result["dependents"] = seed["dependents"]
    if dependency_set:
        depth = len([part for part in ctx["label"]["package"].split("/") if part])
        result["owner_srcs"] = ["../" * depth + struo_lock_path(ctx, _CARGO_STRUO_LOCK) + "/" + name + ".toml" for name in sorted(pins or {})]
    return result
