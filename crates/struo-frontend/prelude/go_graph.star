def _go_graph_checksum(records, path, version, required = True):
    selected = ""
    for line in records:
        name, revision, checksum = _go_state_sum_record(line, "Go dependency checksum")
        if name == path and revision == version and checksum.startswith("h1:"):
            if selected and selected != checksum:
                fail("Conflicting Go checksums for " + path + " " + version)
            selected = checksum
    if not selected and required:
        fail("Missing supported Go checksum for " + path + " " + version + "; run go mod download " + path + "@" + version.split("/")[0])
    return path + " " + version + " " + selected + "\n" if selected else ""

def _go_metadata_pattern(pattern, text):
    tokens = []
    i = 0
    for _ in range(len(pattern)):
        if i >= len(pattern):
            break
        char = pattern[i]
        i += 1
        if char == "\\":
            if i == len(pattern):
                fail("Invalid Go privacy pattern: trailing escape")
            tokens.append(("literal", pattern[i]))
            i += 1
        elif char == "[":
            negate = i < len(pattern) and pattern[i] == "^"
            i += 1 if negate else 0
            ranges = []
            closed = False
            for _ in range(len(pattern)):
                if i < len(pattern) and pattern[i] == "]" and ranges:
                    i += 1
                    closed = True
                    break
                pair = []
                for end in [False, True]:
                    if i >= len(pattern) or pattern[i] in ["]", "-"]:
                        fail("Invalid Go privacy character class")
                    if pattern[i] == "\\":
                        i += 1
                        if i >= len(pattern):
                            fail("Invalid Go privacy character class escape")
                    pair.append(pattern[i])
                    i += 1
                    if end or i >= len(pattern) or pattern[i] != "-":
                        break
                    i += 1
                ranges.append((pair[0], pair[-1]))
            if not closed:
                fail("Invalid Go privacy character class")
            tokens.append(("class", ranges, negate))
        elif char in ["*", "?"]:
            tokens.append((char,))
        else:
            tokens.append(("literal", char))
    states = {0: True}
    if len(tokens) * (len(text) + 1) > 1000000:
        fail("Go privacy pattern exceeds the bounded matching budget")
    for token in tokens:
        following = {}
        for offset in states:
            if token[0] == "*":
                for next_offset in range(offset, len(text) + 1):
                    following[next_offset] = True
                    if next_offset < len(text) and text[next_offset] == "/":
                        break
            elif offset < len(text):
                char = text[offset]
                if token[0] == "literal":
                    matched = char == token[1]
                elif token[0] == "?":
                    matched = char != "/"
                else:
                    matched = char != "/" and (any([low <= char and char <= high for low, high in token[1]]) != token[2])
                if matched:
                    following[offset + 1] = True
        states = following
    return len(text) in states

def _go_metadata_private(path, patterns):
    parts = path.split("/")
    if len(patterns) > 65536:
        fail("Go privacy patterns exceed 64 KiB")
    for pattern in patterns.split(","):
        pattern = pattern.rstrip("/")
        count = len(pattern.split("/"))
        if pattern and count <= len(parts) and _go_metadata_pattern(pattern, "/".join(parts[:count])):
            return True
    return False

def _go_metadata_routes(path, policy):
    if _go_metadata_private(path, policy.get("GONOPROXY", policy.get("GOPRIVATE", ""))):
        return [{"proxy": "direct", "any_error": False}]
    proxies = policy.get("GOPROXY") or "https://proxy.golang.org,direct"
    if len(proxies) > 65536:
        fail("Go proxy configuration exceeds 64 KiB")
    routes = []
    start = 0
    for i in range(len(proxies) + 1):
        if i == len(proxies) or proxies[i] in [",", "|"]:
            proxy = proxies[start:i].strip()
            start = i + 1
            if not proxy:
                continue
            routes.append({"proxy": proxy.rstrip("/"), "any_error": i < len(proxies) and proxies[i] == "|"})
            if proxy in ["direct", "off"]:
                break
    if not routes or len(routes) > 64:
        fail("Go metadata requires between one and 64 proxy routes")
    return routes

def _go_metadata_route(path, policy, attempt):
    if _go_metadata_private(path, policy.get("GOINSECURE", "")):
        _diagnostic_fail("go_metadata_transport_unsupported", None, "Go metadata does not support GOINSECURE for " + path, "Use a trusted HTTPS module proxy or a local file proxy.")
    routes = _go_metadata_routes(path, policy)
    if attempt >= len(routes):
        _diagnostic_fail("go_metadata_not_found", None, "Go module metadata was not found in the configured proxies: " + path, "Publish the required .mod file or correct GOPROXY.")
    route = routes[attempt]
    if route["proxy"] in ["direct", "off"]:
        _diagnostic_fail("go_metadata_transport_unsupported", None, "Go metadata acquisition reached " + route["proxy"] + " for " + path, "Configure a supported module proxy serving this module; direct VCS metadata transport is not implemented.")
    if not route["proxy"].startswith(("https://", "http://", "file://")) or "?" in route["proxy"] or "#" in route["proxy"]:
        _diagnostic_fail("go_metadata_transport_unsupported", None, "Go metadata needs an HTTP(S) or absolute file proxy without query or fragment", "Configure a supported GOPROXY URL.")
    return route

def _go_metadata_checksum(text):
    record = content_digest(text, "sha256") + "  go.mod\n"
    return "h1:" + content_digest(record, "sha256", output_encoding = "base64")

def _go_graph_metadata_impl(ctx):
    out = declare_output("module.mod")
    local = ctx["attr"].get("local") or ""
    if local:
        source = _go_native_join(local, "go.mod")
        _go_native_relative(workspace_root(), workspace_root() + "/" + source, "Go local replacement manifest")
        copy_path(source, out)
    else:
        path = ctx["attr"]["module_path"]
        version = ctx["attr"]["version"]
        if not path or "@" in path or path.startswith("-"):
            _diagnostic_fail("go_metadata_module_path", "module_path", "Go module metadata requires a module path without a selector: " + repr(path), "Set the bare module path, and put the exact module version in version.")
        _, error = _go_state_parse_semver(version)
        if error or _go_state_canonical_version(version, "Go module metadata") != version or not _go_state_matches_path_major(path, version, "Go module metadata"):
            _diagnostic_fail("go_metadata_version", "version", "Go module metadata requires a canonical exact version matching the module path: " + repr(version), "Use a full module version such as v1.2.3 or a canonical pseudoversion with a matching module path major.")
        if not ctx["attr"].get("source_checksum"):
            route = _go_metadata_route(path, ctx["attr"].get("_go_download_policy") or _go_download_policy(ctx, _go_toolchain(ctx)), ctx["attr"].get("proxy_attempt", 0))
            response = declare_output("response")
            fetch_response(
                url = route["proxy"] + "/" + _go_escape_module(path) + "/@v/" + _go_escape_module(version) + ".mod",
                destination = response,
                trust_identity = "struo.go.module-metadata.v1:" + path + "@" + version + ":" + _json_encode(ctx["attr"]["checksums"]),
                refresh_identity = ctx["attr"].get("metadata_refresh") or "declared-pins-v1",
                max_bytes = 8 * 1024 * 1024,
                allow_not_found = True,
                capture_errors = True,
                follow_redirects = True,
            )
            copy_path(response + "/body", out)
            return {"go_metadata": True, "manifest": out}
        scratch = ctx["scratch_dir"] + "/metadata"
        manifest = scratch + "/go.mod"
        sums = scratch + "/go.sum"
        write_path(manifest, "module struo.invalid/metadata\n\ngo 1.17\n")
        write_path(sums, "\n".join(ctx["attr"]["checksums"]) + "\n")
        cache = scratch + "/cache"
        cached = cache + "/cache/download/" + _go_escape_module(path) + "/@v/" + _go_escape_module(version) + ".mod"
        toolchain = _go_toolchain(ctx)
        env = _go_download_environment(ctx, toolchain, scratch, cache)
        response = declare_output("module.json")
        run_action(
            argv = [toolchain["go"], "mod", "download", "-json", path + "@" + version],
            cwd = scratch,
            inputs = [manifest, sums],
            outputs = [cached, response],
            stdout = response,
            clean_paths = [cache],
            create_dirs = [cache, scratch + "/home"],
            env = env,
            network = "unrestricted",
            toolchain_identity = toolchain["identity"],
        )
        copy_path(cached, out)
    return {"go_metadata": True, "manifest": out}

def _go_graph_result_impl(ctx):
    out = declare_output("resolution.json")
    write_path(out, ctx["attr"]["resolution"] + "\n")
    proposed = ctx["attr"].get("proposed_files", {})
    if proposed:
        directory = declare_output("proposed")
        prepare_path(directory, kind = "remove")
        for path, text in proposed.items():
            write_path(directory + "/" + path, text)
        guards = json_decode(ctx["attr"]["source_guards"])
        updates = []
        for path, text in proposed.items():
            expected = guards[path]
            if expected == {"kind": "sha256", "digest": content_digest(text, "sha256")}:
                continue
            updates.append({"destination": path, "expected": expected, "change": {"kind": "output", "path": "proposed/" + path, "digest": content_digest(text, "blake3")}})
        write_path(declare_output("transaction.json"), _json_encode({"reads": [{"path": path, "expected": guards[path]} for path in sorted(guards)], "directories": json_decode(ctx["attr"].get("source_directories", "[]")), "updates": updates}))
    return {"go_resolution": True, "resolution": out}

def _go_graph_request_name(key):
    return "go_metadata_" + _go_safe_name(key)

def _go_graph_promises(args):
    promises = dict((args.get("packages") or {}).get("promises", {}))
    promises[args["result"]] = "go_resolved_graph"
    return promises

def _go_graph_member_versions(state, resolved):
    pending = [(entry["path"], entry["version"]) for entry in state["requires"]]
    versions = {}
    visited = {}
    cursor = 0
    for _ in range(10001):
        if cursor == len(pending):
            return versions
        path, required = pending[cursor]
        cursor += 1
        version = resolved["selected"].get(path)
        if not version:
            continue
        versions[path] = version
        for revision in _unique([required, version]):
            key = _go_resolution_key(path, revision)
            if key not in visited:
                visited[key] = True
                pending.extend([(entry["path"], entry["version"]) for entry in resolved["edges"].get(key, [])])
    fail("Go member requirement proposal exceeds the bounded metadata work limit")

def _go_graph_round(args):
    args = dict(args)
    reconciled = False
    for _ in range(10001):
        resolved = _go_resolve_versions(args.get("update_loader_roots", args["roots"]), args["summaries"], args["workspace"])
        if not args.get("propose_updates") or not resolved["settled"] or args.get("operation") == "tidy":
            reconciled = True
            break
        if args.get("upgrade_original_graph"):
            state = args["roots"][0]
            versions = {path: version for path, version in resolved["selected"].items() if version}
            versions.update(args["upgrades"])
            updated = _go_state_parse(_go_state_require_versions(state, versions, indirect = True), state["_path"], mode = "module")
            updated["root"] = state["root"]
            args["roots"] = [_go_graph_local_state(updated, workspace_root())]
            args["upgrade_original_graph"] = False
            continue
        roots = []
        changed = False
        for state in args["roots"]:
            versions = _go_graph_member_versions(state, resolved) if args["workspace"] else {path: version for path, version in resolved["selected"].items() if version}
            text = _go_state_require_versions(state, versions, indirect = True)
            changed = changed or text != state["text"]
            updated = _go_state_parse(text, state["_path"], mode = "module")
            updated["root"] = state["root"]
            roots.append(_go_graph_local_state(updated, workspace_root()))
        if not changed:
            reconciled = True
            break
        args["roots"] = roots
    if not reconciled:
        fail("Go requirement proposal exceeds the bounded metadata work limit")
    if resolved["settled"]:
        for path, version in args.get("upgrades", {}).items():
            if resolved["selected"].get(path) != version:
                _diagnostic_fail("go_upgrade_conflict", "upgrade_versions", "Requested Go upgrade " + path + "@" + version + " conflicts with the selected dependency graph", "Choose a compatible exact version; downgrading reverse dependencies is not supported.")
    metadata_requests = dict(resolved["requests"])
    source_requests = {}
    if resolved["settled"] and args.get("propose_updates"):
        sources = resolved["sources"]
        if args.get("operation") == "tidy":
            mains = {state["module"]: state for state in args["roots"]}
            policies = _go_resolution_policies(args["roots"], args["workspace"], mains)
            sources = {_go_resolution_key(path, version): _go_resolution_source(path, version, policies, mains, args["workspace"]) for path, version in resolved["selected"].items()}
            for path in args.get("update_manifests", []):
                source = sources.get(_go_resolution_key(path, resolved["selected"].get(path, "")))
                if source:
                    key = "local:" + source["local"] if source["local"] else _go_resolution_key(source["path"], source["version"])
                    if key not in args["summaries"]:
                        metadata_requests[key] = source
        for key, source in sources.items():
            path, version = key.rsplit("@", 1)
            if args.get("operation") == "tidy" and not any([path in candidates for candidates in args.get("update_candidates", {}).values()]):
                continue
            if version == resolved["selected"].get(path) and source["version"] and any([not _go_graph_checksum(args["checksums"], source["path"], source["version"] + suffix, required = False) for suffix in ["", "/go.mod"]]):
                source_requests[_go_resolution_key(source["path"], source["version"])] = source
    if resolved["settled"] and not source_requests and not metadata_requests:
        if args.get("operation") == "tidy":
            return _go_update_seed(args, resolved)
        if not args["workspace"] and _go_prunes_graph(args["roots"][0]):
            for entry in args["roots"][0]["requires"]:
                selected = resolved["selected"][entry["path"]]
                if selected and selected != entry["version"]:
                    _diagnostic_fail("go_requirements_need_update", None, "Go requirements need updating before resolving a pruned graph: " + entry["path"] + " selects " + selected, "Run go mod tidy to update go.mod and go.sum, then retry.")
        if args.get("packages") != None:
            return _go_package_seed(args, resolved)
        proposed = dict(args.get("native_files") or {}) if args.get("propose_updates") else {}
        if proposed:
            for state in args["roots"]:
                if args["workspace"] and proposed[state["_path"]] != state["text"]:
                    records = []
                    for path, version in _go_graph_member_versions(state, resolved).items():
                        source = resolved["sources"].get(_go_resolution_key(path, version))
                        if source and source["version"]:
                            for suffix in ["", "/go.mod"]:
                                records.append(_go_graph_checksum(args["checksums"], source["path"], source["version"] + suffix).strip())
                    member_sum_path = _go_native_join(state["root"], "go.sum")
                    member_sums = _go_state_update_sums(proposed.get(member_sum_path, ""), records)
                    if member_sums:
                        proposed[member_sum_path] = member_sums
                proposed[state["_path"]] = state["text"]
            sum_path = args["workspace"]["_path"] + ".sum" if args["workspace"] else _go_native_join(args["roots"][0]["root"], "go.sum")
            sums = _go_state_update_sums(proposed.get(sum_path, ""), args.get("acquired_checksums", []))
            if sums:
                proposed[sum_path] = sums
        return {"targets": [{"name": args["result"], "kind": "go_resolved_graph", "attrs": {"resolution": _json_encode(resolved), "proposed_files": proposed, "source_guards": _json_encode(args["source_guards"])}}]}
    targets = []
    after = []
    read = {}
    pending = {}
    for key, source in (source_requests or metadata_requests).items():
        attempt = args.get("metadata_attempts", {}).get(key, 0)
        name = args["result"] + "-" + _go_graph_request_name(key) + ("-source-sum" if source_requests else "-proxy-" + str(attempt))
        target = "./" + name
        attrs = {
            "module_path": source["path"],
            "version": source["version"],
            "local": source["local"],
            "checksums": [line.strip() for line in [_go_graph_checksum(args["checksums"], source["path"], source["version"] + suffix, required = not args.get("propose_updates") and suffix == "/go.mod") for suffix in ["", "/go.mod"]] if line] if source["version"] else [],
            "source_checksum": bool(source_requests),
            "proxy_attempt": attempt,
            "metadata_refresh": args.get("metadata_refresh") or "declared-pins-v1",
            "go": args["go"],
            "_go_toolchain": args["toolchain"],
            "_go_download_policy": args["download_policy"],
        }
        targets.append({"name": name, "kind": "go_module_metadata", "srcs": [_go_native_from_package(args["package"], _go_native_join(source["local"], "go.mod"))] if source["local"] else [], "attrs": attrs})
        after.append(target)
        read[target] = ["module.mod", "module.json" if source_requests else "response.json"] if source["version"] else ["module.mod"]
        pending[name] = key
    next_args = dict(args)
    next_args["pending"] = pending
    next_args["round"] += 1
    return {
        "targets": targets,
        "deferred": [defer_graph(
            key = args["result"] + "-round-" + str(next_args["round"]),
            after = after,
            implementation = "go_resolve_graph",
            promises = _go_graph_promises(args),
            selectors = {prefix: "./" + args["result"] for prefix in ["go_", "go-module-"]} if args.get("packages") != None else {},
            args = next_args,
            read = read,
        )],
    }

def go_resolve_graph(ctx):
    args = dict(ctx["args"])
    args["source_guards"] = dict(args["source_guards"])
    summaries = dict(args["summaries"])
    args["metadata_attempts"] = dict(args.get("metadata_attempts", {}))
    acquired = list(args.get("acquired_checksums", []))
    for producer, outputs in ctx["inputs"].items():
        name = producer.split("/")[-1]
        key = args["pending"].get(name)
        if key == None:
            fail("Unexpected Go metadata producer: " + producer)
        manifests = [tree["files"]["module.mod"] for tree in outputs if "module.mod" in tree["files"]]
        if len(manifests) != 1:
            fail("Go metadata producer must emit exactly one module.mod: " + producer)
        responses = [json_decode(tree["files"]["response.json"]) for tree in outputs if "response.json" in tree["files"]]
        if responses:
            if len(responses) != 1 or key.startswith("local:"):
                fail("Go proxy metadata producer must emit one response record")
            response = responses[0]
            path, version = key.rsplit("@", 1)
            if response.get("version") != 1 or response.get("status") not in ["found", "not_found", "error"]:
                fail("Go metadata proxy returned an unsupported response record")
            if response["status"] != "found":
                attempt = args["metadata_attempts"].get(key, 0)
                route = _go_metadata_route(path, args["download_policy"], attempt)
                if response["status"] != "not_found" and not route["any_error"]:
                    _diagnostic_fail("go_metadata_transport_failed", None, "Go proxy metadata request failed for " + key + ": " + str(response.get("http_status") or response.get("error_kind")), "Repair the configured proxy; comma-separated proxies only advance after a missing response.")
                args["metadata_attempts"][key] = attempt + 1
                continue
            checksum = _go_metadata_checksum(manifests[0])
            declared = _go_graph_checksum(args["checksums"], path, version + "/go.mod", required = not args.get("propose_updates"))
            if declared and declared.strip() != path + " " + version + "/go.mod " + checksum:
                fail("Go module metadata checksum mismatch: " + key)
            summaries[key] = _go_state_parse(manifests[0], key, mode = "dependency")
            continue
        if not key.startswith("local:") and len([tree for tree in outputs if "module.json" in tree["files"]]) != 1:
            fail("Go metadata producer must emit exactly one module.json: " + producer)
        if key.startswith("local:"):
            path = _go_native_join(key[6:], "go.mod")
            expected = {"kind": "sha256", "digest": content_digest(manifests[0], "sha256")}
            if path in args["source_guards"] and args["source_guards"][path] != expected:
                _diagnostic_fail("go_inputs_changed", None, path + " changed during Go resolution", "Retry resolution against a stable set of native manifests.")
            args["source_guards"][path] = expected
        summaries[key] = _go_state_parse(manifests[0], key, mode = "dependency")
        for tree in outputs:
            if "module.json" not in tree["files"]:
                continue
            response = json_decode(tree["files"]["module.json"])
            path, version = key.rsplit("@", 1)
            if response.get("Path") != path or response.get("Version") != version or response.get("Error"):
                fail("Go exact-version acquisition returned a different module: " + key)
            for field, suffix in [("Sum", ""), ("GoModSum", "/go.mod")]:
                declared = _go_graph_checksum(args["checksums"], path, version + suffix, required = False)
                if response.get(field) and (declared or args.get("propose_updates")):
                    if declared and declared.strip() != path + " " + version + suffix + " " + response[field]:
                        fail("Go acquired checksum disagrees with declared pin: " + key + suffix)
                    acquired.append(path + " " + version + suffix + " " + response[field])
    args["summaries"] = summaries
    args["acquired_checksums"] = _unique(acquired)
    args["checksums"] = _go_state_update_sums("", args["checksums"] + args["acquired_checksums"]).split("\n")[:-1]
    return _go_graph_round(args)

def _go_graph_local_state(state, root):
    uses = []
    for path in state["uses"]:
        if path.startswith("/"):
            normalized = "/" + _go_resolution_local("", path[1:])
            path = _go_native_from_package(state["root"], _go_native_relative(root, normalized, "Go workspace member")) or "."
        uses.append(path)
    state["uses"] = uses
    for entry in state["replacements"]:
        path = entry["replacement_path"]
        if not entry["replacement_version"] and path.startswith("/"):
            absolute = _go_resolution_local("", path[1:], allow_outside = True)
            relative = _go_native_from_package(root[1:], absolute)
            entry["replacement_path"] = _go_native_from_package(state["root"], relative) or "."
    return state

def _go_graph_native_read(ctx, path, guards, optional = False):
    root = workspace_root()
    _go_native_relative(root, root + "/" + path, "Go native input")
    relative = _go_native_from_package(ctx["label"]["package"], path)
    text = (ctx.get("files") or {}).get(relative)
    if text == None:
        if optional and not host_file_exists(root + "/" + path):
            guards[path] = {"kind": "absent"}
            return None
        text = host_file_read(root + "/" + path)
    guards[path] = {"kind": "sha256", "digest": content_digest(text, "sha256")}
    return text

def _go_graph_seed(ctx, packages = None):
    attrs = ctx.get("attrs") or {}
    refresh = attrs.get("metadata_refresh", "declared-pins-v1")
    if not refresh.strip():
        _diagnostic_fail("go_metadata_refresh", "metadata_refresh", "Go metadata_refresh must not be blank", "Set a nonblank value, such as refresh-v2, or remove the attribute.")
    package = ctx["label"]["package"]
    root = workspace_root()
    manifest = _go_resolution_local(package, attrs.get("manifest") or "go.mod")
    work_path = _go_resolution_local(package, attrs["workspace_file"]) if attrs.get("workspace_file") else ""
    _go_native_relative(root, root + "/" + manifest, "Go module manifest")
    if work_path:
        _go_native_relative(root, root + "/" + work_path, "Go workspace manifest")
    guards = {}
    if attrs.get("propose_updates"):
        preimages = ctx.get("configuration_preimages")
        if preimages == None:
            fail("Go source proposals require original parsed configuration preimages")
        guards = {path: {"kind": "sha256", "digest": digest} if digest != None else {"kind": "absent"} for path, digest in preimages.items()}
    work = _go_state_parse(_go_graph_native_read(ctx, work_path, guards), work_path, mode = "workspace") if work_path else None
    roots = []
    sum_files = []
    if work:
        work["root"] = _parent_dir(work_path)
        work = _go_graph_local_state(work, root)
        sum_files.append(work_path + ".sum")
        for member in work["uses"]:
            path = _go_resolution_local(work["root"], member)
            _go_native_relative(root, root + "/" + _go_native_join(path, "go.mod"), "Go workspace member manifest")
            member_path = _go_native_join(path, "go.mod")
            member_manifest = _go_state_parse(_go_graph_native_read(ctx, member_path, guards), member_path, mode = "module")
            member_manifest["root"] = path
            roots.append(_go_graph_local_state(member_manifest, root))
            sum_files.append(_go_native_join(path, "go.sum"))
    else:
        state = _go_state_parse(_go_graph_native_read(ctx, manifest, guards), manifest, mode = "module")
        state["root"] = _parent_dir(manifest)
        roots.append(_go_graph_local_state(state, root))
        sum_files.append(_go_native_join(state["root"], "go.sum"))
    native_files = {state["_path"]: state["text"] for state in roots} if attrs.get("propose_updates") else {}
    if native_files and work:
        native_files[work_path] = work["text"]
    records = []
    for path in sum_files:
        _go_native_relative(root, root + "/" + path, "Go checksum file")
        content = _go_graph_native_read(ctx, path, guards, optional = True)
        if content != None:
            records.extend([line for line in content.split("\n") if line.strip()])
            if attrs.get("propose_updates"):
                native_files[path] = content
    upgrades = attrs.get("upgrade_versions") or {}
    operation = attrs.get("operation") or "reconcile"
    if operation not in ["reconcile", "tidy"]:
        _diagnostic_fail("go_update_operation", "operation", "Unsupported Go update operation: " + operation, "Use operation = 'reconcile' or operation = 'tidy'.")
    if operation == "tidy":
        if not attrs.get("propose_updates") or work or upgrades or _go_language_key(roots[0]["go"]) < _go_language_key("1.18"):
            _diagnostic_fail("go_tidy_unsupported", "operation", "Go tidy currently requires a standalone Go 1.18+ module, propose_updates = true and no upgrade_versions", "Use a standalone module with propose_updates = true; legacy compatibility and workspace import reconciliation are not implemented.")
        for line in roots[0]["text"].split("\n"):
            tokens, _ = _go_state_tokens(line, manifest)
            if tokens and tokens[0][0] in ["tool", "ignore"]:
                _diagnostic_fail("go_tidy_unsupported", "operation", "Go tidy does not yet support tool or ignore directives", "Reconcile declared requirements without operation = 'tidy' until these import roots are supported.")
        packages = {"cgo": False}
    if upgrades:
        if not attrs.get("propose_updates") or work:
            _diagnostic_fail("go_upgrade_unsupported", "upgrade_versions", "Go exact upgrades require a standalone module and propose_updates = true", "Use a standalone go_module_resolution target with propose_updates = true; workspace get operations are not supported.")
        state = roots[0]
        declared = {entry["path"]: entry["version"] for entry in state["requires"]}
        for path, version in upgrades.items():
            if path not in declared:
                _diagnostic_fail("go_upgrade_undeclared", "upgrade_versions", "Go upgrade requires an already declared module: " + path, "Declare the requirement in go.mod first; import-driven dependency addition is not supported.")
            _, error = _go_state_parse_semver(version)
            if error or version != _go_state_canonical_version(version, manifest) or not _go_state_matches_path_major(path, version, manifest):
                _diagnostic_fail("go_upgrade_version", "upgrade_versions", "Go upgrades require canonical exact versions matching the module path: " + path + "@" + version, "Specify a full module version such as v1.2.3 with a matching module path major; version queries are not supported.")
            if _go_version_greater(declared[path], version):
                _diagnostic_fail("go_upgrade_downgrade", "upgrade_versions", "Go requirement downgrade is not supported: " + path + "@" + version, "Choose the declared version or an upgrade; reverse-dependency downgrades require a separate operation.")
        if _go_prunes_graph(state):
            updated = _go_state_parse(_go_state_require_versions(state, upgrades), manifest, mode = "module")
            updated["root"] = state["root"]
            roots[0] = _go_graph_local_state(updated, root)
    tool_ctx = {"label": ctx["label"], "attr": attrs}
    toolchain = _go_toolchain(tool_ctx)
    toolchain["identity"] += "\x00" + host_file_sha256(toolchain["go"])
    download_policy = _go_download_policy(tool_ctx, toolchain)
    if packages != None:
        packages = dict(packages)
        local_roots = {state["root"]: True for state in roots}
        vendor = packages.get("vendor") or ""
        if vendor:
            local_roots[vendor] = True
            vendor_manifest = vendor + "/modules.txt"
            packages["vendor_manifest"] = vendor_manifest if host_file_exists(root + "/" + vendor_manifest) else ""
            if packages["vendor_manifest"]:
                _go_native_relative(root, root + "/" + vendor_manifest, "Go vendor manifest")
            packages["vendor_modules"] = _go_vendor_modules(host_file_read(root + "/" + vendor_manifest)) if packages["vendor_manifest"] else []
        policies = [] if vendor else _go_resolution_policies(roots, work, {state["module"]: state for state in roots})
        for policy in policies:
            for source in policy.values():
                path = source["local"]
                if path and not path.startswith("../") and host_path_exists(root + "/" + path):
                    _go_native_relative(root, root + "/" + path, "Go local replacement")
                    local_roots[path] = True
        inventory = []
        for path in local_roots:
            relative = _go_native_from_package(package, path)
            inventory.extend(glob([_go_native_join(relative or ".", "**/*")], exclude = [_go_native_join(relative or ".", name) for name in [".git/**", ".struo/**", ".xdg-cache/**"]]))
        if work_path:
            inventory.extend([path for path in [work_path, work_path + ".sum"] if host_file_exists(root + "/" + path)])
        packages["inventory"] = sorted(_unique(inventory))
        runtime_reads = {}
        cgo_includes = {}
        for path in packages["inventory"]:
            if not path.endswith(".go") or not host_file_exists(root + "/" + path):
                continue
            text = host_file_read(root + "/" + path, capture_errors = True)["value"]
            if text == None:
                continue
            source = {path: text}
            directory = _parent_dir(path) or "."
            reads = _go_native_relative_reads(source, [path], directory)
            if reads:
                runtime_reads[path] = reads
            includes = _go_native_cgo_includes(source, [path], directory)
            if includes:
                cgo_includes[path] = includes
        packages["runtime_reads"] = runtime_reads
        packages["cgo_includes"] = cgo_includes
    args = {
        "roots": roots,
        "workspace": work,
        "summaries": {},
        "checksums": records,
        "go": attrs.get("go") or "",
        "round": 0,
        "result": ctx["label"]["name"] + "-ready",
        "package": package,
        "packages": packages,
        "operation": operation,
        "propose_updates": attrs.get("propose_updates") or False,
        "metadata_refresh": refresh,
        "upgrades": upgrades,
        "upgrade_original_graph": bool(upgrades) and not _go_prunes_graph(roots[0]),
        "native_files": native_files,
        "source_guards": guards,
        "toolchain": toolchain,
        "download_policy": download_policy,
    }
    if operation == "tidy":
        args["update_roots"] = [entry["path"] for entry in roots[0]["requires"]]
        _go_update_observe(args)
    if packages != None and packages.get("vendor"):
        selected = {state["module"]: "" for state in roots}
        mains = dict(selected)
        for entry in [entry for state in roots for entry in state["requires"]] + packages["vendor_modules"]:
            path = entry["path"]
            if path not in mains and entry["version"] and _go_version_greater(entry["version"], selected.get(path, "")):
                selected[path] = entry["version"]
        result = _go_package_seed(args, {"selected": selected, "settled": True, "vendor": packages["vendor"]})
    else:
        result = _go_graph_round(args)
    result["roots"] = ["./" + ctx["label"]["name"] + "-ready"]
    return result

_GO_GRAPH_EXAMPLES = [
    example(
        "go-module-resolution",
        name = "Offline Go module resolution and package metadata",
        use_when = "Inspect the graph-owned metadata, settled resolution, offline package probe and consumer cache for a module without remote dependencies.",
    ),
]

go_module_metadata = target_kind(
    docs = "Resolver-owned authenticated metadata for one explicitly selected Go module version or local replacement.",
    attrs = [
        attr("module_path", "string", required = True),
        attr("version", "string", default = "\"\""),
        attr("local", "string", default = "\"\""),
        attr("checksums", "list<string>", default = "[]"),
        attr("source_checksum", "bool", default = "false"),
        attr("proxy_attempt", "int", default = "0"),
        attr("metadata_refresh", "string", default = "\"declared-pins-v1\"", docs = "Nonblank metadata observation identity. Change it to request module metadata again instead of reusing saved answers."),
        attr("go", "string"),
        attr("_go_toolchain", "map<string,string>", default = "{}"),
        attr("_go_download_policy", "map<string,string>", default = "{}"),
    ],
    providers = ["go_metadata"],
    verbs = [verb("build", ["default"])],
    tools = [_GO_TOOL],
    examples = _GO_GRAPH_EXAMPLES,
    impl = _go_graph_metadata_impl,
)

go_resolved_graph = target_kind(
    docs = "Resolver-owned settled Go module graph. Provisional version choices never produce this target.",
    attrs = [attr("resolution", "string", required = True), attr("proposed_files", "map<string,string>", default = "{}"), attr("source_guards", "string", default = "\"{}\""), attr("source_directories", "string", default = "\"[]\""), attr("_default_test_roots", "list<string>", default = "[]")],
    deps = [dep("deps", ["go_package", "go_resolution"])],
    providers = ["go_resolution"],
    verbs = [verb("build", ["default"])],
    examples = _GO_GRAPH_EXAMPLES,
    impl = _go_graph_result_impl,
)

go_module_resolution = target_kind(
    docs = "Resolve native Go module manifests through Starlark MVS and typed deferred metadata actions, without native graph selection.",
    attrs = [
        attr("manifest", "string", default = "\"go.mod\""),
        attr("workspace_file", "string"),
        attr("go", "string"),
        attr("metadata_refresh", "string", default = "\"declared-pins-v1\"", docs = "Nonblank metadata observation identity. Change it to request module metadata again instead of reusing saved answers."),
        attr("propose_updates", "bool", default = "false", docs = "Emit native module/workspace requirement and checksum proposals, plus an explicitly applicable source transaction. Native requests acquire and verify exact versions; Starlark owns selection. Builds never apply source changes."),
        attr("operation", "string", default = "\"reconcile\"", docs = "Reconcile declared requirements, or tidy known import providers for a standalone Go 1.18+ module. Tidy requires propose_updates and does not support tool/ignore directives, version discovery or workspace sync yet."),
        attr("upgrade_versions", "map<string,string>", default = "{}", docs = "Canonical exact upgrades of already declared standalone module requirements. Requires propose_updates; rejects downgrades, version queries, workspace operations and graphs that select a different requested version."),
    ],
    deps = [dep("deps", ["go_resolution"])],
    providers = ["go_resolution"],
    verbs = [verb("build", [])],
    examples = _GO_GRAPH_EXAMPLES,
    resolver = _go_graph_seed,
    impl = _go_workspace_impl,
)
