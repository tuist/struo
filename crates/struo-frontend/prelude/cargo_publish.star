def _cargo_lock_state(text):
    return {"kind": "absent"} if text == None else {"kind": "sha256", "digest": content_sha256(text)}

def _cargo_lock_workspace_path(path):
    root = workspace_root().rstrip("/") + "/"
    if not path.startswith(root):
        fail("Cargo lock publication requires inputs inside the Struo workspace")
    return path.removeprefix(root)

def _cargo_lock_literal_path(path):
    parts = []
    for part in path.split("/"):
        if part in ["", "."]:
            continue
        if part == "..":
            if not parts:
                fail("Cargo lock input escapes the filesystem root")
            parts.pop()
            continue
        parts.append(part)
        prefix = "/" + "/".join(parts)
        if host_path_exists(prefix) and host_path_canonicalize(prefix) != prefix:
            fail("Cargo lock publication does not support symlink traversal")
    return "/" + "/".join(parts)

def _cargo_lock_snapshot(ctx, local, previous):
    workspace = local["document"].get("workspace") or {}
    for field in ["members", "exclude", "default-members"]:
        for member in workspace.get(field, []):
            if any([character in member for character in ["*", "?", "["]]):
                fail("Cargo lock publication does not yet support workspace membership globs")
            path = _cargo_manifest_path(local["root"], member)
            _cargo_lock_literal_path(path)
    manifest = _cargo_manifest_path(workspace_root(), _package_relative(ctx, _rust_attr(ctx, "manifest", "Cargo.toml")))
    _cargo_lock_literal_path(manifest)
    for package in local["packages"]:
        for dependency in package["dependencies"]:
            if dependency.get("path") != None:
                _cargo_lock_literal_path(dependency["path"])
    reads = {_cargo_lock_workspace_path(path): _cargo_lock_state(text) for path, text in local["documents"].items()}
    for path in _CARGO_CONFIG_PATHS:
        relative = _cargo_manifest_path(ctx["label"]["package"], path)
        absolute = _workspace_absolute(relative)
        text = (ctx.get("files") or {}).get(path)
        if text == None and host_file_exists(absolute):
            fail("Cargo lock publication requires `" + path + "` in resolver inputs")
        reads[relative] = _cargo_lock_state(text)
    declarations = _workspace_absolute("struo.star")
    reads["struo.star"] = _cargo_lock_state(host_file_read(declarations) if host_file_exists(declarations) else None)
    destination = _cargo_manifest_path(ctx["label"]["package"], _rust_attr(ctx, "lockfile", "Cargo.lock"))
    destination = _cargo_lock_workspace_path(_cargo_lock_literal_path(_workspace_absolute(destination)))
    reads[destination] = _cargo_lock_state(previous)
    return {"destination": destination, "previous": previous, "reads": [{"path": path, "expected": reads[path]} for path in sorted(reads)]}

def _cargo_graph_lock_output(args, answer):
    original = {_cargo_solver_identity(package): package for package in args["packages"]}
    identities = {_cargo_solver_identity(package): _json_encode(list(_cargo_solver_identity(package))) for package in answer["selection"]["packages"]}
    pins = {_cargo_solver_identity(package): package for package in args["publication_locked"]}
    packages = []
    for package in answer["selection"]["packages"]:
        identity = _cargo_solver_identity(package)
        checksum = original[identity].get("checksum")
        pin = pins.get(identity)
        if pin != None and pin.get("checksum") != None and pin["checksum"] != checksum:
            fail("Cargo registry checksum disagrees with Cargo.lock for `" + package["name"] + "@" + package["version"] + "`")
        packages.append(dict(package, id = identities[identity], source = "" if package["source"].startswith("path+") else package["source"], checksum = checksum, dependencies = [identities[tuple(dependency)] for dependency in package["dependencies"]]))
    snapshot = args["publication"]
    text = _cargo_lock_encode(packages, previous = snapshot["previous"])
    proposal = {"updates": [{"destination": snapshot["destination"], "expected": _cargo_lock_state(snapshot["previous"]), "change": {"kind": "output", "path": "Cargo.lock", "digest": content_digest(text, "blake3")}}], "reads": snapshot["reads"]}
    if snapshot.get("directories"):
        proposal["directories"] = snapshot["directories"]
    return {"targets": [{"name": args["ctx"]["label"]["name"] + "_proposal", "kind": "cargo_lock_output", "attrs": {"content": text, "proposal": _json_encode(proposal)}}]}

def _cargo_lock_output_impl(ctx):
    write_path(declare_output("Cargo.lock"), ctx["attr"]["content"])
    write_path(declare_output("proposal.json"), ctx["attr"]["proposal"])
    return {}

cargo_lock_output = target_kind(
    docs = "Immutable native Cargo lockfile and guarded source-publication proposal.",
    attrs = [attr("content", "string", required = True, configurable = False), attr("proposal", "string", required = True, configurable = False)],
    providers = ["cargo_lock_output"],
    verbs = [verb("build", [])],
    examples = [example("cargo-native-lockfile", name = "Native Cargo lockfile proposal", use_when = "Materialize the immutable native lockfile and guarded proposal produced by Cargo resolution.")],
    impl = _cargo_lock_output_impl,
)

def _cargo_lockfile_resolver(ctx):
    _cargo_require_resolver_file(ctx, "manifest", "Cargo.toml")
    files = dict(ctx.get("files") or {})
    for path in _CARGO_CONFIG_PATHS + [_rust_attr(ctx, "lockfile", "Cargo.lock")]:
        absolute = _workspace_absolute(_cargo_manifest_path(ctx["label"]["package"], path))
        if path not in files and host_file_exists(absolute):
            files[path] = host_file_read(absolute)
    return _cargo_graph_resolver(dict(ctx, files = files), publish = True)

def _cargo_lockfile_impl(ctx):
    return {}

cargo_lockfile = target_kind(
    docs = "Proposes a native Cargo.lock without compiling crates or modifying sources. Apply explicitly with struo edit sources. Workspace membership globs and symlinked manifests/path dependencies are not yet supported for publication.",
    attrs = [
        attr("manifest", "string", default = "Cargo.toml", configurable = False),
        attr("lockfile", "string", default = "Cargo.lock", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[]", configurable = False),
        attr("update", "string", default = "retained", docs = "retained keeps compatible native pins; all reselects every package. Neither policy writes sources implicitly.", configurable = False),
        attr("metadata_refresh", "string", default = "retained-v1", docs = "Explicit metadata observation identity. Change it to request fresh registry observations.", configurable = False),
    ],
    resolver = _cargo_lockfile_resolver,
    deps = [dep("deps", ["cargo_lock_output"], "Immutable lockfile proposal.")],
    providers = ["cargo_lockfile"],
    verbs = [verb("build", [])],
    examples = [example("cargo-native-lockfile", name = "Native Cargo lockfile proposal", use_when = "Generate and explicitly apply a native lockfile for a Cargo workspace.")],
    impl = _cargo_lockfile_impl,
)
