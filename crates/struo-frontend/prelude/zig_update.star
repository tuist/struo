def _zig_update_resolver(ctx):
    manifest = ctx["attr"].get("manifest") or "build.zig.zon"
    source = ctx["files"].get(manifest)
    if source == None:
        _diagnostic_fail("zig_update_manifest_required", "srcs", "The native Zig manifest must be supplied to the update resolver", "Add `" + manifest + "` to srcs")
    destination = _zig_normalize_package_path("/".join([part for part in [ctx["label"]["package"], manifest] if part]))
    reads = [{"path": destination, "expected": {"kind": "sha256", "digest": content_digest(source, "sha256")}}]
    package = [part for part in ctx["label"]["package"].split("/") if part]
    preimages = ctx.get("configuration_preimages")
    for end in range(len(package) + 1):
        path = "/".join(package[:end] + ["struo.toml"])
        if preimages == None or path not in preimages:
            _diagnostic_fail("zig_update_configuration_unknown", "manifest", "The parsed configuration preimage is unavailable for `" + path + "`", "Reload the workspace with configuration provenance before proposing source changes")
    for path in sorted(preimages):
        digest = preimages[path]
        reads.append({"path": path, "expected": {"kind": "sha256", "digest": digest} if digest != None else {"kind": "absent"}})
    dependencies = _zig_zon_dependencies(source)
    edits = dict(ctx["attr"].get("updates") or {})
    removed = ctx["attr"].get("remove") or []
    selected = ctx["attr"].get("packages") or []
    refresh = {alias: True for alias in selected}
    if not edits and not removed:
        for alias, dependency in dependencies.items():
            if dependency.get("url") and ((selected and alias in selected) or (not selected and not dependency.get("lazy"))):
                edits[alias] = {}
                refresh[alias] = True
    for alias in selected:
        if alias not in dependencies and alias not in edits:
            _diagnostic_fail("zig_update_alias_unknown", "packages", "Unknown Zig dependency `" + alias + "`", "Select one of " + ", ".join(sorted(dependencies)))
        if alias not in edits:
            edits[alias] = {}
    for alias in removed:
        if alias in edits:
            _diagnostic_fail("zig_update_alias_conflict", "remove", "A Zig dependency cannot be updated and removed together", "Remove `" + alias + "` from either updates or remove")
        edits[alias] = None
    targets = {}
    receipts = {}
    for alias, changes in edits.items():
        if changes == None:
            continue
        if type(changes) != "dict" or any([key not in ["url", "hash", "path", "lazy"] for key in changes]):
            _diagnostic_fail("zig_update_fields_invalid", "updates", "Zig dependency patches accept url, hash, path and lazy", "Use native dependency fields for `" + alias + "`")
        for field in ["url", "hash", "path"]:
            if changes.get(field) != None and (type(changes[field]) != "string" or not changes[field]):
                _diagnostic_fail("zig_update_field_invalid", "updates", "Zig dependency `" + field + "` must be a nonempty string", "Correct the `" + field + "` patch for `" + alias + "`")
        if changes.get("lazy") != None and type(changes["lazy"]) != "bool":
            _diagnostic_fail("zig_update_lazy_invalid", "updates", "Zig dependency lazy must be a bool", "Set the lazy patch for `" + alias + "` to true or false")
        if changes.get("url") != None and changes.get("path") != None:
            _diagnostic_fail("zig_update_location_conflict", "updates", "A Zig dependency cannot have both url and path", "Choose one source location for `" + alias + "`")
        previous = dependencies.get(alias) or {}
        url = changes.get("url") or previous.get("url")
        path = changes.get("path") or (previous.get("path") if not changes.get("url") else None)
        if path or not url or (not refresh.get(alias) and "url" not in changes and "hash" not in changes and previous.get("hash")):
            continue
        if len(url) > 1 and url[1] == ":" and url[0].lower() in "abcdefghijklmnopqrstuvwxyz":
            _diagnostic_fail("zig_update_url_invalid", "updates", "A raw drive path is not a native Zig manifest URL", "Use an explicit slash-separated `file:` URI, such as `file:C:/archive.tar.gz`")
        if not _zig_uri_scheme(url):
            _diagnostic_fail("zig_update_url_invalid", "updates", "A native Zig dependency url requires a URI scheme", "Use `file:" + url + "` for a local archive, or set path instead")
        if _zig_uri_scheme(url) == "file":
            decoded = _zig_file_uri_path(url)
            if "\\" in decoded:
                _diagnostic_fail("zig_update_url_backslash_path", "updates", "Zig archive update URLs cannot contain backslashes", "Use an unambiguous slash-separated archive path; a literal backslash can name a different file than a directory separator")
            if ".." in decoded.split("/"):
                _diagnostic_fail("zig_update_url_parent_path", "updates", "Zig archive update URLs cannot contain parent path components", "Use an unambiguous file URL without `..`; parent traversal can cross symbolic links and select different archive bytes")
        record = {"dependency": {"url": url}, "declared_in": _parent_dir(manifest)}
        location = _zig_fetch_location(ctx, record)
        source_file = None
        if _zig_uri_scheme(url) == "file":
            absolute = workspace_root() + "/" + location[2:] if location.startswith("./") else location
            if host_path_exists(absolute) and not host_file_exists(absolute):
                _diagnostic_fail("zig_update_url_directory", "updates", "A native Zig manifest file URL must name an archive, not a directory", "Use a path dependency for `" + alias + "`")
            if absolute.startswith(workspace_root() + "/"):
                source_file = _zig_normalize_package_path(absolute[len(workspace_root()) + 1:])
        name = "zig-update-source-" + content_digest(_json_encode([ctx["label"]["id"], location, ctx["attr"].get("zig") or ""]), "sha256")[:24]
        inputs = ["../" * len(package) + source_file] if source_file != None else []
        targets[name] = {"name": name, "kind": "zig_package_probe", "srcs": inputs, "attrs": {"url": location, "zig": ctx["attr"].get("zig") or ""}}
        receipts[alias] = {"producer": "/".join([part for part in [ctx["label"]["package"], name] if part]), "expected": changes.get("hash"), "git": url.lower().startswith("git+"), "source_file": source_file, "snapshot": "/source/archive-" + location.split("/")[-1]}
    after = ["./" + name for name in sorted(targets)]
    proposal = ctx["label"]["name"] + "-proposal"
    return {
        "targets": targets.values(),
        "roots": ["./" + proposal],
        "deferred": [defer_graph(
            key = "zig-update-" + ctx["label"]["name"],
            after = after,
            implementation = "zig_expand_update",
            promises = {proposal: "zig_manifest_proposal"},
            args = {"name": proposal, "source": source, "destination": destination, "edits": edits, "receipts": receipts, "reads": reads},
            read = {producer: ["build.zig.zon"] for producer in after},
        )],
    }

def zig_expand_update(ctx):
    args = ctx["args"]
    edits = dict(args["edits"])
    reads = {read["path"]: read["expected"] for read in args["reads"]}
    for alias, receipt in args["receipts"].items():
        native = None
        for tree in ctx["inputs"][receipt["producer"]]:
            if "build.zig.zon" in tree["files"]:
                native = _zig_zon_dependencies(tree["files"]["build.zig.zon"]).get("source")
            if receipt["source_file"] != None and tree["output"].endswith(receipt["snapshot"]):
                expected = {"kind": "sha256", "digest": host_file_sha256(workspace_root() + "/" + tree["output"])}
                path = receipt["source_file"]
                if path in reads and reads[path] != expected:
                    fail("Zig source changed between acquisition snapshots: " + path)
                reads[path] = expected
        if receipt["source_file"] != None and receipt["source_file"] not in reads:
            fail("missing Zig archive acquisition snapshot for `" + alias + "`")
        pin = native.get("hash") if native else None
        if not pin or "/" in pin or "\\" in pin or "\n" in pin or "\r" in pin:
            fail("invalid native Zig hash receipt for `" + alias + "`")
        if receipt["expected"] != None and receipt["expected"] != pin:
            fail("Zig dependency `" + alias + "` has native hash `" + pin + "`, not the requested `" + receipt["expected"] + "`")
        edits[alias] = dict(edits[alias])
        edits[alias]["hash"] = pin
        if receipt["git"]:
            edits[alias]["url"] = native["url"]
    proposed = zig_update_manifest(args["source"], edits)
    return {"targets": [{"name": args["name"], "kind": "zig_manifest_proposal", "deps": ctx["after"], "attrs": {"source": args["source"], "proposed": proposed, "destination": args["destination"], "reads": [{"path": path, "expected": reads[path]} for path in sorted(reads)]}}]}

def _zig_manifest_proposal_impl(ctx):
    proposed = ctx["attr"]["proposed"]
    manifest = declare_output("proposed.zon")
    transaction = declare_output("transaction.json")
    write_path(manifest, proposed)
    write_path(transaction, _json_encode({"reads": ctx["attr"].get("reads") or [], "updates": [{"destination": ctx["attr"]["destination"], "expected": {"kind": "sha256", "digest": content_digest(ctx["attr"]["source"], "sha256")}, "change": {"kind": "output", "path": "proposed.zon", "digest": content_digest(proposed, "blake3")}}]}) + "\n")
    return {"label_id": ctx["label"]["id"], "proposed_manifest": manifest, "transaction": transaction, "artifact_root": ctx["build_dir"], "default_output": transaction}

def _zig_update_impl(ctx):
    proposal = ctx["deps"][0]
    manifest = declare_output("proposed.zon")
    transaction = declare_output("transaction.json")
    copy_path(proposal["proposed_manifest"], manifest)
    copy_path(proposal["transaction"], transaction)
    return {"label_id": ctx["label"]["id"], "artifact_root": ctx["build_dir"], "default_output": transaction}

def _zig_package_probe_impl(ctx):
    return _zig_package_fetch(ctx, "", save = True)

zig_dependency_update = target_kind(
    docs = "Produces a native Zig manifest and a generic source transaction proposal. Each selected URL is acquired independently; no source files are changed.",
    attrs = [
        attr("manifest", "string", default = "build.zig.zon", docs = "Package-relative native manifest supplied in srcs.", configurable = False),
        attr("updates", "map<string,any>", default = "{}", docs = "Dependency aliases mapped to native url, hash, path and lazy field patches. URL hashes are acquired and verified before proposal generation.", configurable = False),
        attr("remove", "list<string>", default = "[]", docs = "Dependency aliases to remove from the native manifest.", configurable = False),
        attr("packages", "list<string>", default = "[]", docs = "Aliases to refresh, including selected lazy packages. Without explicit edits or selections, refresh all eager URL dependencies.", configurable = False),
        attr("zig", "string", docs = "Native Zig compiler used to acquire one specified source at a time.", configurable = False),
    ],
    deps = [dep("deps", ["zig_manifest_proposal"])],
    providers = ["artifact"],
    verbs = [verb("build", ["default"])],
    examples = [example("zig-dependency-update", name = "Native Zig dependency update", use_when = "Generate native dependency changes and a separately applicable source transaction.")],
    resolver = _zig_update_resolver,
    impl = _zig_update_impl,
)

zig_package_probe = target_kind(
    docs = "Acquires one specified Zig source and emits its native hash receipt. Unpinned metadata bypasses action caching and never chooses recursive dependencies.",
    attrs = [attr("url", "string", required = True, docs = "Selected source URL.", configurable = False), attr("zig", "string", docs = "Native Zig compiler used for acquisition.", configurable = False)],
    providers = ["artifact"],
    verbs = [verb("build", ["default"])],
    examples = [example("zig-package-probe", name = "Native Zig hash receipt", use_when = "Acquire the native hash for one explicitly selected source without following its dependencies.")],
    impl = _zig_package_probe_impl,
)

zig_manifest_proposal = target_kind(
    docs = "Emits immutable native Zig manifest bytes and a generic source transaction. Applying the transaction is a separate explicit operation.",
    attrs = [attr("source", "string", required = True, docs = "Exact original native manifest text.", configurable = False), attr("proposed", "string", required = True, docs = "Proposed native manifest text.", configurable = False), attr("destination", "string", required = True, docs = "Workspace-relative manifest destination.", configurable = False), attr("reads", "list<any>", default = "[]", docs = "Semantic input file preconditions for explicit source publication.", configurable = False)],
    deps = [dep("deps", ["artifact"])],
    providers = ["zig_manifest_proposal"],
    verbs = [verb("build", ["default"])],
    examples = [example("zig-manifest-proposal", name = "Immutable Zig source proposal", use_when = "Inspect proposed native bytes and exact source preconditions without applying changes.")],
    impl = _zig_manifest_proposal_impl,
)
