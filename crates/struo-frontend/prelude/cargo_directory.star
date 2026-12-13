def _cargo_directory_path(path):
    if _is_absolute_path(path) or ".." in path.split("/") or "\\" in path:
        fail("Cargo directory source paths must be confined workspace-relative paths: `" + path + "`")
    path = "/".join([part for part in path.split("/") if part not in ["", "."]])
    absolute = _workspace_absolute(path or ".")
    if _cargo_comparison_path(_cargo_local_canonical_path(absolute)) != _cargo_comparison_path(absolute):
        fail("Cargo directory sources cannot traverse symlinks: `" + path + "`")
    return absolute

def _cargo_directory_checksums(root):
    if host_symlink_target(_cargo_local_host_path(root + "/.cargo-checksum.json")):
        fail("Cargo directory checksum metadata cannot be a symlink")
    text = host_file_read(_cargo_local_host_path(root + "/.cargo-checksum.json"))
    checksum = json_decode(text)
    if type(checksum) != "dict" or type(checksum.get("files")) != "dict" or not _cargo_lock_is_hex(checksum.get("package") or "", [64]):
        fail("Cargo directory source requires native package and file checksums")
    if len(checksum["files"]) > 100000:
        fail("Cargo directory source checksum file list exceeds 100000 files")
    for path, digest in checksum["files"].items():
        if _is_absolute_path(path) or "\\" in path or any([part in ["", ".", ".."] for part in path.split("/")]) or type(digest) != "string" or not _cargo_lock_is_hex(digest, [64]):
            fail("invalid Cargo directory source checksum entry: `" + path + "`")
    return text, checksum

def _cargo_directory_metadata_impl(ctx):
    directory = ctx["attr"]["directory"]
    root = _cargo_directory_path(directory)
    entries = host_read_dir(_cargo_local_host_path(root))
    if len(entries) > 10000:
        fail("Cargo directory source exceeds 10000 entries")
    packages = []
    reads = []
    budget = [4000000]
    for entry in entries:
        if entry.startswith("."):
            continue
        relative = (directory + "/" if directory else "") + entry
        if host_symlink_target(_cargo_local_host_path(root + "/" + entry)):
            fail("Cargo directory sources cannot contain symlink package entries")
        if host_file_exists(_cargo_local_host_path(root + "/" + entry)):
            reads.append({"path": relative, "expected": {"kind": "sha256", "digest": host_file_sha256(_cargo_local_host_path(root + "/" + entry))}})
            continue
        path = root + "/" + entry + "/Cargo.toml"
        if not host_file_exists(_cargo_local_host_path(path)):
            reads.append({"path": relative + "/Cargo.toml", "expected": {"kind": "absent"}})
            continue
        _cargo_directory_path(relative)
        if host_symlink_target(_cargo_local_host_path(path)):
            fail("Cargo directory manifest cannot be a symlink")
        text = host_file_read(_cargo_local_host_path(path))
        _cargo_manifest_spend(budget, len(text))
        reads.append({"path": relative + "/Cargo.toml", "expected": _cargo_lock_state(text)})
        document = toml_decode(text)
        if (document.get("package") or {}).get("name") != ctx["attr"]["package_name"]:
            continue
        checksum_text, checksum = _cargo_directory_checksums(root + "/" + entry)
        _cargo_manifest_spend(budget, len(checksum_text))
        if checksum["files"].get("Cargo.toml", content_sha256(text)) != content_sha256(text):
            fail("Cargo directory source checksum mismatch for `" + relative + "/Cargo.toml`")
        reads.append({"path": relative + "/.cargo-checksum.json", "expected": _cargo_lock_state(checksum_text)})
        packages.append({"directory": relative, "manifest": text, "checksum": checksum["package"], "checksum_digest": content_sha256(checksum_text), "files": _cargo_local_layout_files(root + "/" + entry)})
    output = declare_output("response")
    write_path(output + "/body", _json_encode({"packages": packages, "reads": reads, "directories": [{"path": directory or ".", "entries": entries}]}))
    return {}

def _cargo_directory_source_impl(ctx, output):
    directory = ctx["attr"]["directory"]
    _cargo_directory_path(directory)
    copy_path(source = directory, destination = output, kind = "tree")
    return {"source_root": output}

def _cargo_directory_validate(output, package):
    root = _workspace_absolute(output["output"])
    pending = [root]
    budget = [100000]
    for _ in range(100001):
        if not pending:
            break
        directory = pending.pop()
        for name in host_read_dir(_cargo_local_host_path(directory)):
            _cargo_manifest_spend(budget, 1)
            path = directory + "/" + name
            if host_symlink_target(_cargo_local_host_path(path)):
                fail("Cargo directory source cannot contain symlinks: `" + name + "`")
            if not host_file_exists(_cargo_local_host_path(path)):
                pending.append(path)
    checksum_text, checksum = _cargo_directory_checksums(root)
    if checksum["package"] != package["checksum"] or content_sha256(checksum_text) != package["_graph_directory_checksum"] or content_sha256(output["files"]["Cargo.toml"]) != package["_graph_directory_manifest"]:
        fail("Cargo directory source changed after dependency selection")
    for path in sorted(checksum["files"]):
        absolute = _cargo_local_host_path(root + "/" + path)
        if host_file_exists(absolute) and host_file_sha256(absolute) != checksum["files"][path]:
            fail("Cargo directory source checksum mismatch for `" + path + "`")

def _cargo_directory_round(args, request, directory):
    _cargo_directory_path(directory)
    directory = "/".join([part for part in directory.split("/") if part not in ["", "."]])
    name = _cargo_graph_name(args["ctx"], ["directory", request["source"], request["name"], directory])
    target = {"name": name, "kind": "cargo_registry_metadata", "attrs": {"url": "", "directory": directory, "package_name": request["name"]}}
    return {"targets": [target], "deferred": [defer_graph(key = name + "_ready", after = ["./" + name], read = {"./" + name: ["body"]}, implementation = "cargo_directory_metadata", promises = args["promises"], build_deps = _cargo_graph_committed(args), args = _cargo_pack_args(dict(args, directory_request = request, directory_producer = name)))]}

def cargo_directory_metadata(ctx):
    args = _cargo_unpack_args(ctx["args"])
    request = args["directory_request"]
    observed = json_decode(_cargo_graph_input(ctx, args["directory_producer"])["files"]["body"])
    packages = list(args["packages"])
    identities = {}
    registries = {name: value["index"] for name, value in (_cargo_config_document(args["ctx"]).get("registries") or {}).items() if value.get("index")}
    for record in observed["packages"]:
        document = toml_decode(record["manifest"])
        root = _workspace_absolute(record["directory"])
        package = _cargo_manifest_package(document, root, registries = registries, files = record["files"])
        dependencies = [dict(dependency, path = None, source = request["source"]) if dependency.get("path") != None else (dict(dependency, source = _cargo_registry_source(dependency["source"])) if not dependency["source"].startswith("git+") else dependency) for dependency in package["dependencies"]]
        targets = _cargo_manifest_targets(package, document, record["files"])
        package = dict(package, source = request["source"], dependencies = dependencies, targets = targets, checksum = record["checksum"], workspace_member = False, proc_macro = any(["proc-macro" in target["kind"] for target in targets]), _graph_directory = record["directory"], _graph_directory_manifest = content_sha256(record["manifest"]), _graph_directory_checksum = record["checksum_digest"])
        identity = _cargo_solver_identity(package)
        if identity in identities:
            fail("Cargo directory source repeats a package identity")
        identities[identity] = True
        packages.append(package)
    if args.get("publication") != None:
        args["publication"]["reads"].extend(observed["reads"])
        args["publication"].setdefault("directories", []).extend(observed["directories"])
    args["seen"][_json_encode([request["source"], ""])] = True
    args["seen"][_json_encode([request["source"], request["name"]])] = True
    return _cargo_graph_round(dict(args, packages = packages))
