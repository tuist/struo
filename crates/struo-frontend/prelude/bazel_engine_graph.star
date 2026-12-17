# Pure-Starlark Bazel workspace resolver, external repository materializer,
# and Struo action/test/run lowering engine (zero `bazel` binary required).

def _bazel_engine_host_tools():
    probes = {
        "cc": ["cc", "clang", "gcc"],
        "cxx": ["c++", "clang++", "g++"],
        "ar": ["ar"],
        "strip": ["strip"],
        "bash": ["bash"],
        "python3": ["python3"],
        "go": ["go"],
        "rustc": ["rustc"],
        "protoc": ["protoc"],
        "javac": ["javac"],
        "jar": ["jar"],
        "java": ["java"],
        "swiftc": ["swiftc"],
        "d8": ["d8"],
        "aapt2": ["aapt2"],
        "timeout": ["timeout", "gtimeout"],
    }
    found = {}
    for key, names in probes.items():
        for name in names:
            resolved = host_which_optional(name)
            if resolved:
                found[key] = resolved
                break
    return found

def _bazel_engine_host_config(rc_opts):
    os_name = host_os()
    arch_name = host_arch()
    if os_name == "macos":
        os_constraint = "@@platforms//os:macos"
        default_cpu = "darwin_arm64" if arch_name in ["aarch64", "arm64"] else "darwin_x86_64"
    elif os_name == "windows":
        os_constraint = "@@platforms//os:windows"
        default_cpu = "x64_windows"
    else:
        os_constraint = "@@platforms//os:linux"
        default_cpu = "aarch64" if arch_name in ["aarch64", "arm64"] else "k8"
    cpu_constraint = "@@platforms//cpu:aarch64" if arch_name in ["aarch64", "arm64"] else "@@platforms//cpu:x86_64"
    target_cpu = "aarch64" if arch_name in ["aarch64", "arm64"] else "x86_64"
    tools = _bazel_engine_host_tools()
    return {
        "os": os_name,
        "arch": arch_name,
        "cpu": rc_opts.get("cpu") or default_cpu,
        "target_cpu": target_cpu,
        "compilation_mode": rc_opts.get("compilation_mode") or "fastbuild",
        "constraints": [os_constraint, cpu_constraint],
        "copts": list(rc_opts.get("copts") or []),
        "cxxopts": list(rc_opts.get("cxxopts") or []),
        "conlyopts": list(rc_opts.get("conlyopts") or []),
        "linkopts": list(rc_opts.get("linkopts") or []),
        "defines": dict(rc_opts.get("defines") or {}),
        "features": list(rc_opts.get("features") or []),
        "disabled_features": list(rc_opts.get("disabled_features") or []),
        "platforms": list(rc_opts.get("platforms") or []),
        "extra_toolchains": list(rc_opts.get("extra_toolchains") or []),
        "build_settings": dict(rc_opts.get("build_settings") or {}),
        "tools": tools,
        "target_triplet": target_cpu + ("-apple-darwin" if os_name == "macos" else "-unknown-linux-gnu"),
    }

def _bazel_engine_ignored(rel_path, ignored_prefixes):
    for prefix in ignored_prefixes:
        if rel_path == prefix or rel_path.startswith(prefix + "/"):
            return True
    return False

def _bazel_engine_scan_repo_packages(all_files, repo_name, ignored_prefixes):
    """Partitions `all_files` into Bazel packages respecting subpackage and subrepository boundaries."""
    subrepo_prefixes = []
    for rel in sorted(all_files):
        if _bazel_engine_ignored(rel, ignored_prefixes):
            continue
        if "/" in rel:
            parent, base = rel.rsplit("/", 1)
            if base in ["REPO.bazel", "MODULE.bazel", "WORKSPACE", "WORKSPACE.bazel"]:
                if parent not in subrepo_prefixes:
                    subrepo_prefixes.append(parent)
    effective_ignored = list(ignored_prefixes) + subrepo_prefixes
    build_by_pkg = {}
    for rel in sorted(all_files):
        if _bazel_engine_ignored(rel, effective_ignored):
            continue
        base = rel.rsplit("/", 1)[-1]
        if base in ["BUILD.bazel", "BUILD"]:
            pkg = rel.rsplit("/", 1)[0] if "/" in rel else ""
            # BUILD.bazel takes precedence over BUILD in Bazel.
            if pkg not in build_by_pkg or base == "BUILD.bazel":
                build_by_pkg[pkg] = base
    pkg_set = {pkg: True for pkg in build_by_pkg}
    pkg_files = {pkg: [] for pkg in build_by_pkg}
    for rel in sorted(all_files):
        if _bazel_engine_ignored(rel, effective_ignored):
            continue
        # Walk up parent directories to find the nearest enclosing Bazel package.
        cur = rel.rsplit("/", 1)[0] if "/" in rel else ""
        found_pkg = None
        for _ in range(64):
            if cur in pkg_set:
                found_pkg = cur
                break
            if not cur:
                break
            cur = cur.rsplit("/", 1)[0] if "/" in cur else ""
        if found_pkg != None:
            sub_rel = rel[len(found_pkg) + 1:] if found_pkg else rel
            pkg_files[found_pkg].append(sub_rel)
    # Compute direct subpackages for each package
    pkg_subpackages = {pkg: [] for pkg in build_by_pkg}
    for pkg in sorted(build_by_pkg.keys()):
        if not pkg:
            continue
        parent = pkg.rsplit("/", 1)[0] if "/" in pkg else ""
        for _ in range(64):
            if parent in pkg_set:
                sub = pkg[len(parent) + 1:] if parent else pkg
                pkg_subpackages[parent].append(sub)
                break
            if not parent:
                break
            parent = parent.rsplit("/", 1)[0] if "/" in parent else ""
    packages = {}
    for pkg, build_name in build_by_pkg.items():
        key = "@@" + repo_name + "//" + pkg
        packages[key] = {
            "files": sorted(pkg_files[pkg]),
            "subpackages": sorted(pkg_subpackages[pkg]),
            "build_file": build_name,
        }
    return packages

def _bazel_engine_read_file_in_repo(repo, rel_path, workspace_abs, mounted_repos):
    if repo == "":
        p = workspace_abs + "/" + rel_path
        return host_file_read(p) if host_file_exists(p) else None
    if repo in mounted_repos:
        vfiles = mounted_repos[repo].get("virtual_files")
        if vfiles != None and rel_path in vfiles:
            return vfiles[rel_path]
        if mounted_repos[repo].get("is_local") and mounted_repos[repo].get("root"):
            root = mounted_repos[repo]["root"]
            p = root + "/" + rel_path
            content = host_file_read(p) if host_file_exists(p) else None
            if content != None:
                return content
    if _bazel_virtual_is_shim_override(repo, rel_path):
        return _bazel_virtual_file_read(repo, rel_path)
    if repo in mounted_repos and mounted_repos[repo].get("root"):
        root = mounted_repos[repo]["root"]
        p = root + "/" + rel_path
        content = host_file_read(p) if host_file_exists(p) else None
        if content != None:
            return content
    return _bazel_virtual_file_read(repo, rel_path)

def _bazel_engine_load_package(pkg_key, workspace_abs, mounted_repos, files, packages, all_packages = None):
    # pkg_key: "@@repo//pkg"
    rest = pkg_key[2:]
    idx = rest.find("//")
    repo = rest[:idx]
    pkg = rest[idx + 2:]
    if pkg_key not in packages and all_packages != None and pkg_key in all_packages:
        packages[pkg_key] = all_packages[pkg_key]
    if pkg_key in packages:
        build_name = packages[pkg_key].get("build_file") or "BUILD.bazel"
        rel = (pkg + "/" + build_name) if pkg else build_name
        mod_lbl = pkg_key + ":" + build_name
        if mod_lbl not in files:
            src = _bazel_engine_read_file_in_repo(repo, rel, workspace_abs, mounted_repos)
            if src != None:
                files[mod_lbl] = src
                return True
        return mod_lbl in files
    # Package not in pre-scanned map; try virtual repo or mounted repo on disk
    for candidate in ["BUILD.bazel", "BUILD"]:
        rel = (pkg + "/" + candidate) if pkg else candidate
        src = _bazel_engine_read_file_in_repo(repo, rel, workspace_abs, mounted_repos)
        if src != None:
            files[pkg_key + ":" + candidate] = src
            pkg_file_list = [candidate]
            if repo in mounted_repos and mounted_repos[repo].get("virtual_files") != None:
                vfiles = mounted_repos[repo]["virtual_files"]
                prefix = (pkg + "/") if pkg else ""
                for k in vfiles:
                    if k.startswith(prefix) and "/" not in k[len(prefix):]:
                        if k[len(prefix):] not in pkg_file_list:
                            pkg_file_list.append(k[len(prefix):])
            vkey = _bazel_virtual_repo_key(repo)
            if vkey != None:
                vtable = _BAZEL_VIRTUAL_REPO_TABLES[vkey]
                prefix = (pkg + "/") if pkg else ""
                for k in vtable:
                    if k.startswith(prefix) and "/" not in k[len(prefix):]:
                        if k[len(prefix):] not in pkg_file_list:
                            pkg_file_list.append(k[len(prefix):])
            packages[pkg_key] = {"files": sorted(pkg_file_list), "subpackages": [], "build_file": candidate}
            return True
    return False

def _bazel_engine_build_repo_mappings(root_mapping, extra_repos, remote_catalog = None):
    # Builds canonical repo visibility maps for all repos.
    base_visible = {
        "": "",
        "bazel_tools": "bazel_tools",
        "platforms": "platforms",
        "rules_cc": "rules_cc",
        "rules_shell": "rules_shell",
        "rules_python": "rules_python",
        "rules_go": "rules_go",
        "io_bazel_rules_go": "io_bazel_rules_go",
        "rules_rust": "rules_rust",
        "rules_proto": "rules_proto",
        "protobuf": "protobuf",
        "com_google_protobuf": "com_google_protobuf",
        "rules_java": "rules_java",
        "rules_swift": "rules_swift",
        "build_bazel_rules_swift": "build_bazel_rules_swift",
        "rules_android": "rules_android",
        "build_bazel_rules_android": "build_bazel_rules_android",
        "bazel_features": "bazel_features",
        "apple_support": "apple_support",
    }
    main_map = dict(base_visible)
    main_map.update(root_mapping)
    for canonical in extra_repos:
        if canonical not in main_map:
            main_map[canonical] = canonical
    for canonical in (remote_catalog or {}):
        if canonical not in main_map:
            main_map[canonical] = canonical
    repos = {"": {"mapping": main_map}}
    all_canonicals = {}
    for canonical in main_map.values():
        if canonical:
            all_canonicals[canonical] = True
    for canonical in extra_repos:
        if canonical:
            all_canonicals[canonical] = True
    for canonical in (remote_catalog or {}):
        if canonical:
            all_canonicals[canonical] = True
    for canonical in all_canonicals:
        rmap = {"": canonical, canonical: canonical}
        extra_map = extra_repos.get(canonical, {}).get("mapping") or {}
        rmap.update(extra_map)
        repos[canonical] = {"mapping": rmap, "fallback": ""}
    return repos

def _bazel_engine_resolve_all_closures(files, packages, repos, config, workspace_abs, mounted_repos, workspace_name, repo_defaults, registered_toolchains, requests = None, include_graph = True, all_packages = None, remote_catalog = None, scope_packages = None):
    # Iteratively supplies missing .bzl modules and BUILD packages until closure completes
    # or reports any unfetched remote repositories that must be materialized first.
    catalog = remote_catalog or {}
    for _ in range(128):
        result = _bazel_engine_evaluate(
            files,
            packages,
            repos,
            config,
            requests = requests,
            workspace_name = workspace_name,
            repo_defaults = repo_defaults,
            registered_toolchains = registered_toolchains,
            include_graph = include_graph,
            scope_packages = scope_packages,
        )
        if "missing_modules" in result:
            progress = False
            missing_remote = {}
            for mod_lbl in result["missing_modules"]:
                repo, pkg, name = _bazel_engine_split(mod_lbl)
                rel = (pkg + "/" + name) if pkg else name
                src = _bazel_engine_read_file_in_repo(repo, rel, workspace_abs, mounted_repos)
                if src == None:
                    if repo and repo in catalog and repo not in mounted_repos:
                        missing_remote[repo] = True
                        continue
                    fail("Bazel Starlark module not found: " + mod_lbl + " (resolved path: " + rel + ")")
                files[mod_lbl] = src
                progress = True
            if missing_remote:
                return {"missing_remote_repos": sorted(missing_remote.keys())}
            if not progress:
                fail("Bazel module closure stalled on: " + ", ".join(result["missing_modules"]))
            continue
        if "missing_packages" in result:
            progress = False
            missing_remote = {}
            for pkg_key in result["missing_packages"]:
                rest = pkg_key[2:]
                repo = rest[:rest.find("//")]
                if _bazel_engine_load_package(pkg_key, workspace_abs, mounted_repos, files, packages, all_packages = all_packages):
                    progress = True
                elif repo and repo in catalog and repo not in mounted_repos:
                    missing_remote[repo] = True
                else:
                    fail("Bazel package not found: " + pkg_key)
            if missing_remote:
                return {"missing_remote_repos": sorted(missing_remote.keys())}
            if not progress:
                fail("Bazel package closure stalled on: " + ", ".join(result["missing_packages"]))
            continue
        return result
    fail("Bazel loading closure exceeded maximum iterations")

def _bazel_engine_toolchain_identity_for_actions(ctx, actions, host_tools):
    # Automatically computes a deterministic toolchain identity from any explicit
    # `toolchain_inputs` PLUS the actual host tool executables referenced by spawn actions.
    explicit = sorted(ctx["attr"].get("toolchain_inputs") or [])
    tool_paths = {}
    for p in explicit:
        tool_paths[p] = True
    for action in actions:
        if action.get("kind") == "spawn" and action.get("arguments"):
            prog = action["arguments"][0]
            if prog.startswith("/") and host_file_exists(prog):
                tool_paths[prog] = True
            elif prog in host_tools and host_file_exists(host_tools[prog]):
                tool_paths[host_tools[prog]] = True
    entries = [["libc", _struo_host_libc()], ["os", host_os()], ["arch", host_arch()]]
    for path in sorted(tool_paths.keys()):
        digest = host_file_sha256(path) if host_file_exists(path) else host_tree_sha256(path)
        entries.append([path, digest])
    return "struo.bazel.engine.v1\x00" + content_sha256(_json_encode(entries))

def _bazel_engine_inventory(ctx, catalog, mounted_repos):
    records = {}
    for name, repository in catalog.items():
        kind = repository["kind"]
        if kind == "bcr":
            records[name] = _dependency_inventory_record(ctx, "bazel.v1", "bazel", repository["name"], repository["version"], source = _json_encode(["https://bcr.bazel.build", repository.get("patches", []), repository.get("patch_strip", 0)]))
        elif kind == "cargo_crate":
            source = repository.get("source") or ""
            public = source in ["registry+https://github.com/rust-lang/crates.io-index", "sparse+https://index.crates.io/"] and bool(repository.get("checksum"))
            records[name] = _dependency_inventory_record(ctx, "bazel.v1", "cargo", repository["name"], repository["version"], source = "https://crates.io" if public else _dependency_inventory_url(source) + ":" + (repository.get("checksum") or ""), revision = source.partition("#")[2] if source.startswith("git+") else "", osv_ecosystem = "crates.io" if public else "")
        elif kind in ["archive", "git", "http_archive", "http_file", "http_jar", "git_repository", "new_git_repository"]:
            spec = repository.get("override") or repository.get("attrs") or {}
            urls = spec.get("urls") or ([spec["url"]] if spec.get("url") else [])
            remote = spec.get("remote") or ""
            identity = _json_encode([[_dependency_inventory_url(url) for url in urls], _dependency_inventory_url(remote), spec.get("sha256", ""), spec.get("integrity", ""), spec.get("commit", ""), spec.get("tag", ""), spec.get("patches", [])])
            records[name] = _dependency_inventory_record(ctx, "bazel.v1", "bazel-repository", name, source = identity, revision = spec.get("commit") or "", complete = False)
        else:
            records[name] = _dependency_inventory_record(ctx, "bazel.v1", "bazel-repository", name, source = _json_encode(repository), complete = False)
    for name, repository in mounted_repos.items():
        if name not in records and repository.get("is_local") and repository.get("root"):
            records[name] = _dependency_inventory_record(ctx, "bazel.v1", "bazel-repository", name, source = "local:" + repository["root"], complete = False)
    return records

def _bazel_engine_emit_targets(workspace_name, package_prefix, workspace_abs, attrs, rc_opts, config, analysis, mounted_repos, repo_producers, inventory_repositories = {}):
    """Materializes Struo graph targets (`bazel_target`, `bazel_binary`, `bazel_test`) with cross-target action sharing."""
    graph_data = analysis["graph"]
    query_expr = _bazel_query_expression({"attr": attrs})
    matched_canonicals = _bazel_query_evaluate(query_expr, graph_data)
    test_matched = None
    if attrs.get("test_query"):
        test_matched = {lbl: True for lbl in _bazel_query_evaluate(attrs["test_query"], graph_data)}

    targets_by_label = {t["label"]: t for t in analysis["targets"]}
    all_actions = analysis["actions"]
    repo_roots = {r: info["struo_root"] for r, info in mounted_repos.items() if info.get("struo_root")}

    # Precompute action producer index, direct action-to-action deps, direct
    # first-party source files, and external repo inputs ONCE across the workspace.
    producers = {}
    tree_producers = {}
    for idx in range(len(all_actions)):
        act = all_actions[idx]
        is_tree = act.get("kind") in ["symlink_tree", "runfiles_tree"]
        dir_set = {d: True for d in (act.get("dir_outputs") or [])}
        for out in act["outputs"]:
            producers[out] = idx
            if is_tree or out.endswith(".runfiles") or out in dir_set:
                tree_producers[out] = idx
    has_trees = bool(tree_producers)
    action_deps = []
    action_srcs = []
    action_ext_repos = []
    for idx in range(len(all_actions)):
        act = all_actions[idx]
        deps_set = {}
        srcs_list = []
        ext_set = {}
        for p in act["inputs"]:
            prod = producers.get(p)
            if prod == None and has_trees:
                prod = _bazel_input_producer(p, tree_producers)
            if prod != None:
                deps_set[prod] = True
            elif p.startswith("external/"):
                rname = p[len("external/"):].partition("/")[0]
                if rname:
                    ext_set[rname] = True
            elif not p.startswith("bazel-out/"):
                srcs_list.append(p)
        action_deps.append(sorted(deps_set.keys()))
        action_srcs.append(srcs_list)
        action_ext_repos.append(sorted(ext_set.keys()))

    # 1. Identify matched first-party targets and the full reachable action closure.
    matched_first_party = []
    matched_set = {}
    incompatible_first_party = []
    all_needed_actions = {}
    bfs_queue = []
    for canonical in matched_canonicals:
        if not canonical.startswith("@@//"):
            continue
        t_info = graph_data["targets"].get(canonical)
        if t_info == None or t_info["kind"] != "rule":
            continue
        rule_kind = t_info["rule_kind"]
        if rule_kind in ["package_group", "constraint_setting", "constraint_value", "platform", "toolchain_type", "toolchain", "config_setting"]:
            continue
        target_summary = targets_by_label.get(canonical)
        if target_summary == None:
            continue
        if target_summary.get("incompatible"):
            incompatible_first_party.append((canonical, rule_kind))
            continue
        matched_first_party.append(canonical)
        matched_set[canonical] = True
        outputs = list(target_summary.get("outputs") or [])
        if target_summary.get("executable") and target_summary["executable"] not in outputs:
            outputs.append(target_summary["executable"])
        if target_summary.get("runfiles") and target_summary["runfiles"] not in outputs:
            outputs.append(target_summary["runfiles"])
        for out_p in outputs:
            prod = producers.get(out_p)
            if prod == None and has_trees:
                prod = _bazel_input_producer(out_p, tree_producers)
            if prod != None and prod not in all_needed_actions:
                all_needed_actions[prod] = True
                bfs_queue.append(prod)

    for _ in range(len(all_actions) + 1):
        if not bfs_queue:
            break
        nxt = []
        for a_idx in bfs_queue:
            for d_idx in action_deps[a_idx]:
                if d_idx not in all_needed_actions:
                    all_needed_actions[d_idx] = True
                    nxt.append(d_idx)
        bfs_queue = nxt

    # 2. Partition reachable actions by owning Bazel target so libraries, proc-macros,
    #    and build scripts compile ONCE and are reused across all dependent targets.
    owner_actions = {}
    for a_idx in sorted(all_needed_actions.keys()):
        owner = all_actions[a_idx].get("owner") or ""
        if owner:
            owner_actions.setdefault(owner, []).append(a_idx)

    active_owners = list(matched_first_party)
    active_set = dict(matched_set)
    for owner in sorted(owner_actions.keys()):
        if owner not in active_set:
            active_set[owner] = True
            active_owners.append(owner)

    # Assign collision-free deterministic Struo target names.
    owner_names = {}
    seen_names = {}
    for canonical in active_owners:
        if canonical.startswith("@@//"):
            name = _bazel_target_name(canonical[2:])
            if name in seen_names:
                fail("Bazel labels collide at graph target " + name)
        else:
            raw = canonical[2:] if canonical.startswith("@@") else canonical
            name = "bz_ext_" + _bazel_sanitize(raw)
            if name in seen_names:
                name = name + "_" + content_sha256(canonical)[:8]
        seen_names[name] = True
        owner_names[canonical] = name

    # Compute owner-to-owner direct dependency edges from action inputs and target outputs.
    owner_direct_deps = {o: {} for o in active_owners}
    for owner in active_owners:
        for a_idx in (owner_actions.get(owner) or []):
            for d_idx in action_deps[a_idx]:
                dep_owner = all_actions[d_idx].get("owner") or ""
                if dep_owner and dep_owner != owner and dep_owner in active_set:
                    owner_direct_deps[owner][dep_owner] = True
        ts = targets_by_label.get(owner)
        if ts != None:
            outs = list(ts.get("outputs") or [])
            if ts.get("executable") and ts["executable"] not in outs:
                outs.append(ts["executable"])
            if ts.get("runfiles") and ts["runfiles"] not in outs:
                outs.append(ts["runfiles"])
            for out_p in outs:
                prod = producers.get(out_p)
                if prod == None and has_trees:
                    prod = _bazel_input_producer(out_p, tree_producers)
                if prod != None:
                    dep_owner = all_actions[prod].get("owner") or ""
                    if dep_owner and dep_owner != owner and dep_owner in active_set:
                        owner_direct_deps[owner][dep_owner] = True

    # Verify the owner graph is acyclic (Kahn's algorithm); fall back to inlining for any cyclic owner.
    remaining = {o: len(owner_direct_deps[o]) for o in active_owners}
    rev_edges = {o: [] for o in active_owners}
    for o, deps_map in owner_direct_deps.items():
        for d in deps_map:
            rev_edges[d].append(o)
    zero_q = [o for o in active_owners if remaining[o] == 0]
    acyclic = {}
    for _ in range(len(active_owners) + 1):
        if not zero_q:
            break
        nxt_q = []
        for o in zero_q:
            acyclic[o] = True
            for parent in rev_edges[o]:
                remaining[parent] = remaining[parent] - 1
                if remaining[parent] == 0:
                    nxt_q.append(parent)
        zero_q = nxt_q

    all_repo_deps = sorted(repo_producers.values())
    targets = []
    builds = []
    tests = []

    for canonical in active_owners:
        is_matched = canonical in matched_set
        t_info = graph_data["targets"].get(canonical)
        rule_kind = t_info["rule_kind"] if t_info != None else "bazel_target"
        display_label = canonical[2:] if canonical.startswith("@@//") else canonical
        name = owner_names[canonical]
        manual = bool(t_info.get("manual")) if t_info != None else True
        target_summary = targets_by_label.get(canonical)
        if target_summary == None:
            own_outs = []
            for a_idx in (owner_actions.get(canonical) or []):
                for op in all_actions[a_idx]["outputs"]:
                    if op not in own_outs:
                        own_outs.append(op)
            target_summary = {
                "label": canonical,
                "kind": rule_kind,
                "outputs": own_outs,
                "executable": None,
                "runfiles": None,
                "tags": [],
                "args": [],
            }

        if canonical in acyclic:
            needed_indices = owner_actions.get(canonical) or []
            dep_targets = ["./" + owner_names[d] for d in sorted(owner_direct_deps[canonical].keys())]
        else:
            # Defensive cycle fallback: inline transitive action closure for this owner only.
            needed = {}
            q = list(owner_actions.get(canonical) or [])
            for a_idx in q:
                needed[a_idx] = True
            for _ in range(len(all_actions) + 1):
                if not q:
                    break
                nxt = []
                for a_idx in q:
                    for d_idx in action_deps[a_idx]:
                        if d_idx not in needed:
                            needed[d_idx] = True
                            nxt.append(d_idx)
                q = nxt
            needed_indices = sorted(needed.keys())
            dep_targets = []

        req_actions = [all_actions[i] for i in needed_indices]
        src_map = {}
        needed_repos = {}
        for i in needed_indices:
            for p in action_srcs[i]:
                src_map[p] = True
            for r in action_ext_repos[i]:
                if r in repo_producers:
                    needed_repos[repo_producers[r]] = True
        sources = sorted(src_map.keys())
        target_deps = sorted(needed_repos.keys()) + dep_targets if canonical in acyclic else list(all_repo_deps)

        if is_matched and rule_kind == "test_suite":
            targets.append(_bazel_test_suite(canonical, name, target_summary, targets_by_label, graph_data))
            continue
        struo_kind = _bazel_kind_for_rule(rule_kind) if is_matched else "bazel_target"
        if is_matched and rule_kind == "genrule" and target_summary.get("executable"):
            struo_kind = "bazel_binary"
        if is_matched and not manual:
            builds.append("./" + name)
        if is_matched and struo_kind == "bazel_test" and ((test_matched != None and canonical in test_matched) or (test_matched == None and not manual)):
            tests.append(name)

        t_attrs = {key: value for key, value in attrs.items() if key in ["env", "toolchain_inputs", "test_env", "coverage_per_test", "coverage_sources"]}
        t_attrs.update({
            "bazel_label": display_label,
            "bazel_rule_kind": rule_kind,
            "_bazel_resolved": True,
            "_dependency_inventories": _bazel_dependency_inventories({"label": {"id": package_prefix + "/" + name}}, req_actions, inventory_repositories, outputs = target_summary["outputs"]),
            "_engine_plan": _json_encode({
                "actions": req_actions,
                "target": target_summary,
                "workspace_name": workspace_name,
                "rc_test_env": rc_opts.get("test_env") or {},
                "rc_test_args": rc_opts.get("test_args") or [],
                "rc_action_env": rc_opts.get("action_env") or {},
                "tools": config.get("tools") or {},
            }),
            "_graph_repositories": repo_roots,
        })
        emitted_target = {
            "name": name,
            "kind": struo_kind,
            "deps": target_deps,
            "srcs": sources,
            "attrs": t_attrs,
        }
        hidden = target_summary.get("visibility_error")
        if hidden:
            emitted_target["diagnostics"] = [{
                "code": "dependency_not_visible",
                "message": "target `" + display_label + "` cannot depend on `" + hidden[2:] + "` because the dependency is not visible to it",
                "attribute": "visibility",
                "repairs": ["Add `//" + canonical[2:].partition(":")[0][2:] + ":__pkg__` to the visibility of `" + hidden[2:] + "`, or remove the dependency"],
            }]
        targets.append(emitted_target)

    targets.extend(_bazel_incompatible_targets(incompatible_first_party, targets_by_label, seen_names))
    return {"targets": targets, "builds": builds, "tests": tests}

# A Bazel test_suite as Struo's test_suite, so `struo test` on it runs its
# tests. An empty `tests` names every test rule of the package that is not
# tagged `manual`, and the suite's `tags` filter the tests it holds directly,
# as in Bazel.
def _bazel_test_suite(canonical, name, summary, targets_by_label, graph_data):
    tests = list(summary.get("tests") or [])
    if not tests:
        package = canonical.partition(":")[0]
        for label, info in sorted(graph_data["targets"].items()):
            if label.partition(":")[0] != package or info.get("kind") != "rule" or info.get("manual"):
                continue
            if info.get("rule_kind", "").endswith("_test"):
                tests.append(label)
    filters = list(summary.get("tags") or [])
    if filters:
        tests = [label for label in tests if _bazel_suite_keeps(graph_data["targets"].get(label), filters)]
    refs = ["./" + _bazel_target_name(label[2:]) for label in tests if label.startswith("@@//")]
    return {
        "name": name,
        "kind": "test_suite",
        "dependencies": {"tests": refs},
        "attrs": {"tests": refs},
    }

# Targets the configuration leaves incompatible, without actions, so Struo
# skips them when it picks targets and explains why when one is named. A
# target incompatible through a dependency names that dependency when it is
# emitted too, so the chain shows; otherwise it carries the constraints its
# chain does not satisfy.
def _bazel_incompatible_targets(incompatible, targets_by_label, seen_names):
    names = {}
    for canonical, _ in incompatible:
        name = _bazel_target_name(canonical[2:])
        if name not in seen_names:
            names[canonical] = name
    out = []
    for canonical, rule_kind in incompatible:
        if canonical not in names:
            continue
        summary = targets_by_label[canonical]
        deps = []
        unmet = list(summary.get("unmet") or [])
        through = summary.get("incompatible_through")
        if not unmet and through in names:
            deps = ["./" + names[through]]
        else:
            seen = {}
            for _ in range(len(targets_by_label) + 1):
                if unmet or through == None or through in seen:
                    break
                seen[through] = True
                next_summary = targets_by_label.get(through) or {}
                unmet = list(next_summary.get("unmet") or [])
                through = next_summary.get("incompatible_through")
            if not unmet:
                unmet = ["incompatible"]
        unmet = [label[2:] if label.startswith("@@//") else label[1:] if label.startswith("@@") else label for label in unmet]
        attrs = {
            "bazel_label": canonical[2:],
            "bazel_rule_kind": rule_kind,
            "_bazel_resolved": True,
        }
        if not deps:
            attrs["_compatibility_repair"] = "Bazel decides compatibility from its own platform, so `--config` does not change it. Pick a platform that has " + ", ".join(["`" + label + "`" for label in unmet]) + " on the workspace seed, as in `bazel_workspace(native_flags = [\"--platforms=//pkg:platform\"])`, or change the target_compatible_with of `" + canonical[2:] + "`"
        out.append({
            "name": names[canonical],
            "kind": _bazel_kind_for_rule(rule_kind),
            "deps": deps,
            "unmet_compatibility": unmet,
            "attrs": attrs,
        })
    return out

def _bazel_engine_parse_module_with_includes(root_source, workspace_abs, files_map):
    # Supports Bazel 7/8/9 `include("//path:foo.MODULE.bazel")` directives by
    # splicing included module segments into the root MODULE.bazel source.
    lines = root_source.replace("\r\n", "\n").split("\n")
    out = []
    for line in lines:
        stripped = line.strip()
        if stripped.startswith("include(") and stripped.endswith(")"):
            inner = stripped[len("include("):-1].strip()
            if (inner.startswith('"') and inner.endswith('"')) or (inner.startswith("'") and inner.endswith("'")):
                lbl = inner[1:-1]
                rel = lbl[2:].replace(":", "/") if lbl.startswith("//") else lbl.lstrip(":")
                inc_src = files_map.get(rel)
                if inc_src == None:
                    inc_path = workspace_abs + "/" + rel
                    inc_src = host_file_read(inc_path) if host_file_exists(inc_path) else None
                if inc_src == None:
                    fail("MODULE.bazel include() file not found: " + lbl)
                out.append(inc_src)
                continue
        out.append(line)
    return "\n".join(out) + "\n"

def _bazel_engine_query_scope_packages(query_expr, all_packages):
    """Returns the initial root packages needed for `query_expr`, or `None` for full-workspace scan."""
    q = (query_expr or "").strip()
    if not q or "//..." in q:
        return None
    # Extract all `//pkg...` / `//pkg:...` / `//:target` patterns mentioned in the query.
    scoped = {}
    idx = 0
    n = len(q)
    for _ in range(n + 1):
        pos = q.find("//", idx)
        if pos < 0:
            break
        end = pos + 2
        for _ in range(n - end + 1):
            if end >= n or q[end] in [" ", "\t", "\n", "'", '"', ")", "(", ",", ";"]:
                break
            end += 1
        token = q[pos:end]
        idx = end
        if token == "//...":
            return None
        if token.endswith("/..."):
            prefix = token[2:-4]
            for pk in all_packages:
                if pk.startswith("@@//"):
                    rpkg = pk[4:]
                    if rpkg == prefix or rpkg.startswith(prefix + "/"):
                        scoped[pk] = True
        else:
            pkg_part = token[2:].partition(":")[0]
            pk = "@@//" + pkg_part
            if pk in all_packages:
                scoped[pk] = True
    return scoped if scoped else None

def _bazel_engine_step(ctx_name, package, workspace_abs, workspace_name, attrs, rc_opts, config, files, packages, all_packages, root_mapping, mounted_repos, repo_defaults, registered_toolchains, remote_catalog, cargo_lock_indices, fetched_repos, round_idx, is_deferred, scope_packages = None):
    analysis = None
    for _ in range(8):
        repos = _bazel_engine_build_repo_mappings(root_mapping, mounted_repos, remote_catalog = remote_catalog)
        analysis = _bazel_engine_resolve_all_closures(
            files,
            packages,
            repos,
            config,
            workspace_abs,
            mounted_repos,
            workspace_name,
            repo_defaults,
            registered_toolchains,
            requests = None,
            include_graph = True,
            all_packages = all_packages,
            remote_catalog = remote_catalog,
            scope_packages = scope_packages,
        )
        if "missing_remote_repos" not in analysis:
            break
        resolved_in_memory = False
        remaining_remote = []
        for rname in analysis["missing_remote_repos"]:
            rspec = remote_catalog.get(rname) or {}
            if rspec.get("kind") == "starlark_repo_rule" and "ops" not in rspec:
                vfiles = _bazel_eval_starlark_repo_rule(
                    rspec["bzl"],
                    rspec["rule_name"],
                    rname,
                    rspec.get("attrs") or {},
                    workspace_abs,
                    mounted_repos,
                    config["os"],
                    config["arch"],
                    config["tools"],
                )
                if vfiles != None and "_repo_rule_ops" not in vfiles:
                    mounted_repos[rname] = {"virtual_files": vfiles, "is_local": True}
                    for k, v in _bazel_engine_scan_repo_packages(list(vfiles.keys()), rname, []).items():
                        all_packages[k] = v
                    resolved_in_memory = True
                    continue
                if vfiles != None and "_repo_rule_ops" in vfiles:
                    updated = dict(rspec)
                    updated["ops"] = vfiles["_repo_rule_ops"]
                    updated["files"] = vfiles.get("_repo_rule_files") or {}
                    remote_catalog[rname] = updated
            remaining_remote.append(rname)
        if resolved_in_memory and not remaining_remote:
            continue
        analysis["missing_remote_repos"] = remaining_remote
        break
    if "missing_remote_repos" in analysis and analysis["missing_remote_repos"]:
        if round_idx >= 12:
            fail("Bazel lazy repository resolution exceeded maximum rounds on: " + ", ".join(analysis["missing_remote_repos"]))
        acq_targets = []
        acq_deps = []
        acq_read = {}
        acq_specs = {}
        for rname in analysis["missing_remote_repos"]:
            rspec = dict(remote_catalog[rname])
            if rspec.get("kind") == "cargo_crate":
                # Only resolve the few direct dep names needed by THIS crate (not the full 1,000-crate map!)
                hub_idx = cargo_lock_indices.get(rspec["hub_name"]) or {}
                local_idx = {}
                for ds in (rspec.get("lock_deps") or []):
                    dn = ds.split(" ")[0]
                    if dn in hub_idx:
                        local_idx[dn] = hub_idx[dn]
                rspec["lock_index"] = local_idx
            tname = ctx_name + "_r" + str(round_idx) + "_" + _bazel_sanitize(rname)
            acq_targets.append({
                "name": tname,
                "kind": "bazel_module_metadata",
                "attrs": {
                    "_phase": "engine_repo_fetch",
                    "_engine_repo_spec": _json_encode(rspec),
                    "_native_repository": rname,
                },
            })
            acq_deps.append("./" + tname)
            acq_read["./" + tname] = ["manifest.json"]
            acq_specs[rname] = "./" + tname
        next_key = ctx_name + "_engine_ready_r" + str(round_idx)
        deferred = [defer_graph(
            key = next_key,
            after = acq_deps,
            implementation = "bazel_engine_workspace_ready",
            promises = {ctx_name + "_ready": "bazel_resolved_graph"},
            selectors = {"bz_": "./" + ctx_name + "_ready"},
            args = {
                "name": ctx_name,
                "package": package,
                "workspace_abs": workspace_abs,
                "attrs": attrs,
                "fetched_repos": fetched_repos,
                "acq_specs": acq_specs,
                "round_idx": round_idx + 1,
            },
            read = acq_read,
        )]
        if is_deferred:
            return {"targets": acq_targets, "deferred": deferred}
        return {
            "targets": acq_targets,
            "deferred": deferred,
            "roots": ["./" + ctx_name + "_ready"],
            "attrs": {
                "_bazel_resolved": True,
                "_bazel_version": "struo-bazel-engine-9.3.3",
                "_default_test_roots": [ctx_name + "_ready"],
            },
        }

    repo_producers = {r: info["producer"] for r, info in fetched_repos.items() if info.get("producer")}
    emitted = _bazel_engine_emit_targets(
        workspace_name,
        package,
        workspace_abs,
        attrs,
        rc_opts,
        config,
        analysis,
        mounted_repos,
        repo_producers,
        _bazel_engine_inventory({"label": {"id": package + "/" + ctx_name}}, remote_catalog, mounted_repos),
    )
    targets = list(emitted["targets"])
    # A target that fails analysis, such as one depending on a target it may
    # not see, fails when it is built, as in Bazel; leaving it out of the
    # ready graph keeps it from failing builds of other targets.
    failing = {"./" + target["name"]: True for target in targets if target.get("diagnostics")}
    targets.append({
        "name": ctx_name + "_ready",
        "kind": "bazel_resolved_graph",
        "deps": [build for build in emitted["builds"] if build not in failing],
        "attrs": {"_default_test_roots": emitted["tests"]},
    })
    if is_deferred:
        return {"targets": targets, "deferred": []}
    return {
        "targets": targets,
        "roots": emitted["builds"],
        "attrs": {
            "_bazel_resolved": True,
            "_bazel_version": "struo-bazel-engine-9.3.3",
            "_default_test_roots": emitted["tests"],
        },
    }

def _bazel_engine_run_round(ctx_name, package, workspace_abs, attrs, ctx_files, fetched_repos, round_idx, is_deferred):
    """Evaluates a Bazel workspace round (initial or deferred after lazy repo fetches)."""
    os_name = host_os()
    rc_opts = _bazel_rc_load_full(
        workspace_abs,
        command = "build",
        active_configs = [],
        platform_os = os_name,
        extra_flags = attrs.get("native_flags") or [],
    )
    config = _bazel_engine_host_config(rc_opts)
    ignored = _bazel_parse_bazelignore(workspace_abs)
    repo_defaults = {}
    root_repo_defaults = _bazel_eval_repo_bazel(workspace_abs)
    if root_repo_defaults:
        repo_defaults[""] = root_repo_defaults

    prefix = (package + "/") if package else ""
    excluded_paths = list(ignored)
    ws_files = {}
    for path in walk_workspace_files(package or "", excluded_paths = excluded_paths, excluded_names = [".git", ".struo", "bazel-bin", "bazel-out", "bazel-testlogs"]):
        if path.startswith("bazel-") or "/bazel-" in path:
            continue
        rel = path[len(prefix):] if prefix and path.startswith(prefix) else path
        ws_files[rel] = True
    for rel in ctx_files:
        ws_files[rel] = True

    all_packages = _bazel_engine_scan_repo_packages(list(ws_files.keys()), "", ignored)
    workspace_name = "_main"
    root_mapping = {}
    mounted_repos = {}
    registered_toolchains = []
    remote_catalog = {}
    cargo_lock_indices = {}

    if "MODULE.bazel" in ctx_files or host_file_exists(workspace_abs + "/MODULE.bazel"):
        mod_src = ctx_files.get("MODULE.bazel")
        if mod_src == None:
            mod_src = host_file_read(workspace_abs + "/MODULE.bazel")
        for _ in range(8):
            next_src = _bazel_engine_parse_module_with_includes(mod_src, workspace_abs, ctx_files)
            if next_src == mod_src:
                break
            mod_src = next_src
        root_mod = _bazel_evaluate_module(mod_src, evaluate_starlark, "9.3.3", is_root = True, isolated_extensions = True)
        if root_mod.get("name"):
            root_mapping[root_mod["name"]] = ""
        if root_mod.get("repo_name"):
            root_mapping[root_mod["repo_name"]] = ""
        if not root_mod.get("name"):
            ws_fallback = _bazel_eval_workspace_file(workspace_abs)
            if ws_fallback != None and ws_fallback.get("workspace_name") and ws_fallback["workspace_name"] != "_main":
                root_mapping[ws_fallback["workspace_name"]] = ""
        overrides = root_mod.get("overrides") or {}
        for dep in root_mod.get("deps", []):
            dname = dep["name"]
            rname = dep.get("repo_name") or dname
            root_mapping[rname] = dname
            if dname not in _BAZEL_VIRTUAL_REPO_TABLES and dname not in overrides:
                remote_catalog[dname] = {"kind": "bcr", "name": dname, "version": dep.get("version", ""), "repo_name": rname}
        for oname, ov in overrides.items():
            okind = ov["kind"]
            root_mapping[oname] = oname
            if okind == "local_path_override":
                lpath = ov["path"]
                abs_lpath = lpath if lpath.startswith("/") else (workspace_abs + "/" + lpath)
                rel_lpath = (prefix + lpath) if not lpath.startswith("/") else None
                mounted_repos[oname] = {"root": abs_lpath, "struo_root": rel_lpath, "is_local": True}
                if rel_lpath != None:
                    local_glob_prefix = lpath.strip("/") + "/" if lpath.strip("/") else ""
                    lfiles = [f[len(local_glob_prefix):] for f in ws_files if f.startswith(local_glob_prefix)]
                    for k, v in _bazel_engine_scan_repo_packages(lfiles, oname, []).items():
                        all_packages[k] = v
                    lp_clean = lpath.strip("/")
                    for root_pk in list(all_packages.keys()):
                        if root_pk.startswith("@@//"):
                            rpkg = root_pk[4:]
                            if rpkg == lp_clean or rpkg.startswith(lp_clean + "/"):
                                all_packages.pop(root_pk)
            elif okind == "single_version_override":
                ov_ver = ov.get("version") or ""
                if not ov_ver:
                    for dep in root_mod.get("deps", []):
                        if dep["name"] == oname:
                            ov_ver = dep.get("version", "")
                            break
                if oname not in _BAZEL_VIRTUAL_REPO_TABLES:
                    remote_catalog[oname] = {
                        "kind": "bcr",
                        "name": oname,
                        "version": ov_ver,
                        "patches": ov.get("patches") or [],
                        "patch_strip": ov.get("patch_strip") or 0,
                        "workspace_abs": workspace_abs,
                    }
            elif okind == "archive_override":
                remote_catalog[oname] = {"kind": "archive", "name": oname, "override": ov, "workspace_abs": workspace_abs}
            elif okind == "git_override":
                remote_catalog[oname] = {"kind": "git", "name": oname, "override": ov}

        ext_usages = {}
        repo_rules = {}
        for ext_call in root_mod.get("extensions", []):
            ekind = ext_call.get("kind")
            eattrs = ext_call.get("attrs") or {}
            if ekind == "register_toolchains":
                for tc_pat in eattrs.get("patterns", []):
                    registered_toolchains.append(tc_pat)
            elif ekind == "use_extension":
                uid = eattrs.get("usage")
                ext_usages[uid] = {
                    "bzl": eattrs.get("extension_bzl_file") or "",
                    "name": eattrs.get("extension_name") or "",
                    "tags": [],
                    "repos": {},
                }
            elif ekind == "extension_tag":
                uid = eattrs.get("usage")
                if uid in ext_usages:
                    ext_usages[uid]["tags"].append({
                        "tag": eattrs.get("tag") or eattrs.get("tag_name") or eattrs.get("name") or "",
                        "attrs": eattrs.get("values") or eattrs.get("attrs") or eattrs,
                    })
            elif ekind == "use_repo":
                uid = eattrs.get("usage")
                imports = {}
                for r in (eattrs.get("imports") or eattrs.get("repos") or []):
                    imports[r] = r
                for k, v in (eattrs.get("renamed") or {}).items():
                    imports[k] = v
                for k, v in (eattrs.get("kwargs") or {}).items():
                    imports[k] = v
                for app_name, orig_name in imports.items():
                    root_mapping[app_name] = orig_name
                    if uid in ext_usages:
                        ext_usages[uid]["repos"][app_name] = orig_name
            elif ekind == "use_repo_rule":
                uid = eattrs.get("usage")
                repo_rules[uid] = {
                    "bzl": eattrs.get("repo_rule_bzl_file") or "",
                    "name": eattrs.get("repo_rule_name") or "",
                }
            elif ekind == "repository_rule":
                rname_kind = eattrs.get("repo_rule_name") or ""
                rbzl_file = eattrs.get("repo_rule_bzl_file") or ""
                if not rname_kind:
                    uid = eattrs.get("usage")
                    rinfo = repo_rules.get(uid) or {}
                    rname_kind = rinfo.get("name") or ""
                    rbzl_file = rbzl_file or rinfo.get("bzl") or ""
                rattrs = eattrs.get("values") or eattrs.get("attrs") or eattrs
                repo_name = rattrs.get("name")
                if repo_name:
                    root_mapping[repo_name] = repo_name
                    if rname_kind in ["local_repository", "new_local_repository"]:
                        lpath = rattrs.get("path") or ""
                        abs_lpath = lpath if lpath.startswith("/") else (workspace_abs + "/" + lpath)
                        rel_lpath = (prefix + lpath) if (lpath and not lpath.startswith("/")) else None
                        mounted_repos[repo_name] = {"root": abs_lpath, "struo_root": rel_lpath, "is_local": True, "overlay_build": rattrs.get("build_file_content")}
                    elif rname_kind in ["http_archive", "http_file", "http_jar", "git_repository", "new_git_repository"]:
                        remote_catalog[repo_name] = {"kind": rname_kind, "name": repo_name, "attrs": rattrs, "workspace_abs": workspace_abs}
                    elif rbzl_file and rname_kind:
                        # Defer evaluation until a requested target actually references this repository
                        # (matching Bazel's lazy repository_rule semantics).
                        remote_catalog[repo_name] = {
                            "kind": "starlark_repo_rule",
                            "name": repo_name,
                            "bzl": rbzl_file,
                            "rule_name": rname_kind,
                            "attrs": rattrs,
                            "workspace_abs": workspace_abs,
                        }
            elif ekind in ["override_repo", "inject_repo"]:
                for r in (eattrs.get("imports") or []):
                    root_mapping[r] = r
                for k, v in (eattrs.get("renamed") or eattrs.get("overrides") or eattrs.get("kwargs") or {}).items():
                    root_mapping[k] = v

        # Extract default Rust edition from `rust.toolchain(edition = ...)` tags (rules_rust / rules_rs)
        for uid, uinfo in ext_usages.items():
            if uinfo["name"] == "rust":
                for t in uinfo["tags"]:
                    if t["tag"] == "toolchain" and t["attrs"].get("edition"):
                        config["rust_default_edition"] = str(t["attrs"]["edition"])

        # Materialize pure-Starlark Cargo crate extensions (rules_rs / rules_rust `crate.from_cargo`)
        for uid, uinfo in ext_usages.items():
            if uinfo["name"] == "crate" or (uinfo["bzl"].endswith(":extensions.bzl") and any([t["tag"] == "from_cargo" for t in uinfo["tags"]])):
                for t in uinfo["tags"]:
                    if t["tag"] != "from_cargo":
                        continue
                    tattrs = t["attrs"]
                    hub_name = tattrs.get("name") or "crates"
                    c_toml = tattrs.get("cargo_toml")
                    c_lock = tattrs.get("cargo_lock")
                    if not c_toml or not c_lock:
                        continue
                    cargo_plan = _bazel_cargo_eval_from_cargo(
                        workspace_abs,
                        hub_name,
                        c_toml,
                        c_lock,
                        os_name,
                        config["arch"],
                    )
                    root_mapping[hub_name] = hub_name
                    mounted_repos[hub_name] = {"virtual_files": cargo_plan["hub_files"], "is_local": True}
                    all_packages["@@" + hub_name + "//"] = {
                        "files": sorted(cargo_plan["hub_files"].keys()),
                        "subpackages": [],
                        "build_file": "BUILD.bazel",
                    }
                    lock_index = {}
                    for cr_repo, cr_spec in cargo_plan["ext_crates"].items():
                        if cr_spec["name"] not in lock_index:
                            lock_index[cr_spec["name"]] = cr_repo
                    cargo_lock_indices[hub_name] = lock_index
                    for cr_repo, cr_spec in cargo_plan["ext_crates"].items():
                        root_mapping[cr_repo] = cr_repo
                        remote_catalog[cr_repo] = {
                            "kind": "cargo_crate",
                            "name": cr_spec["name"],
                            "repo_name": cr_repo,
                            "version": cr_spec["version"],
                            "checksum": cr_spec["checksum"],
                            "source": cr_spec["source"],
                            "features": cr_spec["features"],
                            "default_features": cr_spec["default_features"],
                            "lock_deps": cr_spec["lock_deps"],
                            "hub_name": hub_name,
                        }
    else:
        host_info = {"os_name": os_name, "arch": config["arch"], "env": {}, "tools": config["tools"]}
        ws_eval = _bazel_eval_workspace_file(workspace_abs, host_info = host_info)
        if ws_eval != None:
            if ws_eval.get("workspace_name"):
                workspace_name = ws_eval["workspace_name"]
            for tc_pat in ws_eval.get("registered_toolchains", []):
                registered_toolchains.append(tc_pat)
            for rname, rinfo in ws_eval.get("repos", {}).items():
                root_mapping[rname] = rname
                rkind = rinfo["kind"]
                rattrs = rinfo["attrs"]
                if rkind in ["local_repository", "new_local_repository"]:
                    lpath = rattrs["path"]
                    abs_lpath = lpath if lpath.startswith("/") else (workspace_abs + "/" + lpath)
                    rel_lpath = (prefix + lpath) if not lpath.startswith("/") else None
                    mounted_repos[rname] = {"root": abs_lpath, "struo_root": rel_lpath, "is_local": True, "overlay_build": rattrs.get("build_file_content")}
                elif rkind in ["http_archive", "http_file", "http_jar", "git_repository", "new_git_repository"]:
                    remote_catalog[rname] = {"kind": rkind, "name": rname, "attrs": rattrs, "workspace_abs": workspace_abs}

    # Mount any remote repos already fetched in earlier deferred rounds and
    # propagate transitive Cargo feature requirements (Cargo feature unification).
    fetched_manifests = {}
    for rname, rinfo in fetched_repos.items():
        manifest_abs = workspace_root() + "/" + rinfo["manifest_rel"]
        if host_file_exists(manifest_abs):
            manifest = json_decode(host_file_read(manifest_abs))
            fetched_manifests[rname] = manifest
            for dep_repo, dreq in (manifest.get("dep_features") or {}).items():
                if dep_repo in remote_catalog and remote_catalog[dep_repo].get("kind") == "cargo_crate":
                    cur = dict(remote_catalog[dep_repo])
                    merged_f = {f: True for f in (cur.get("features") or [])}
                    for f in (dreq.get("features") or []):
                        merged_f[f] = True
                    cur["features"] = sorted(merged_f.keys())
                    if dreq.get("default_features"):
                        cur["default_features"] = True
                    remote_catalog[dep_repo] = cur
    for rname, rinfo in fetched_repos.items():
        manifest = fetched_manifests.get(rname)
        if manifest != None and rname in remote_catalog and remote_catalog[rname].get("kind") == "cargo_crate":
            applied = {f: True for f in (manifest.get("applied_features") or [])}
            applied_df = bool(manifest.get("applied_default_features", True))
            wanted = remote_catalog[rname].get("features") or []
            wanted_df = bool(remote_catalog[rname].get("default_features", True))
            needs_resynth = (wanted_df and not applied_df) or any([f not in applied for f in wanted])
            if needs_resynth:
                continue
        mounted_repos[rname] = {"root": rinfo["root"], "struo_root": rinfo["struo_root"]}
        if manifest != None:
            for k, v in _bazel_engine_scan_repo_packages(manifest.get("files", []), rname, []).items():
                all_packages[k] = v

    query_expr = _bazel_query_expression({"attr": attrs})
    scoped_keys = _bazel_engine_query_scope_packages(query_expr, all_packages)
    packages = {}
    files = {}
    for pkg_key, pkg_info in all_packages.items():
        if not pkg_key.startswith("@@//"):
            continue
        if scoped_keys != None and pkg_key not in scoped_keys:
            continue
        packages[pkg_key] = pkg_info
        pkg = pkg_key[4:]
        bname = pkg_info["build_file"]
        rel = (pkg + "/" + bname) if pkg else bname
        src = ctx_files.get(rel)
        if src == None:
            build_abs = workspace_abs + "/" + rel
            src = host_file_read(build_abs) if host_file_exists(build_abs) else None
        if src != None:
            files[pkg_key + ":" + bname] = src

    return _bazel_engine_step(
        ctx_name,
        package,
        workspace_abs,
        workspace_name,
        attrs,
        rc_opts,
        config,
        files,
        packages,
        all_packages,
        root_mapping,
        mounted_repos,
        repo_defaults,
        registered_toolchains,
        remote_catalog,
        cargo_lock_indices,
        fetched_repos,
        round_idx,
        is_deferred,
        scope_packages = sorted(scoped_keys.keys()) if scoped_keys != None else None,
    )

def _bazel_engine_graph_resolver(ctx):
    """Zero-Bazel pure-Starlark resolver for MODULE.bazel and WORKSPACE workspaces."""
    return _bazel_engine_run_round(
        ctx["label"]["name"],
        ctx["label"]["package"],
        _bazel_workspace_absolute_dir(ctx),
        ctx["attr"],
        ctx["files"],
        {},
        0,
        False,
    )

def bazel_engine_workspace_ready(ctx):
    state = ctx["args"]
    fetched_repos = dict(state.get("fetched_repos") or {})
    for rname, producer in state["acq_specs"].items():
        manifest = json_decode(_bazel_graph_file(ctx, producer, "manifest.json"))
        tree_rel = manifest["tree"]
        manifest_rel = tree_rel[:-len("/tree")] + "/manifest.json" if tree_rel.endswith("/tree") else (tree_rel + "/../manifest.json")
        fetched_repos[rname] = {
            "root": workspace_root() + "/" + tree_rel,
            "struo_root": tree_rel,
            "manifest_rel": manifest_rel,
            "producer": producer,
        }
    return _bazel_engine_run_round(
        state["name"],
        state["package"],
        state["workspace_abs"],
        state["attrs"],
        {},
        fetched_repos,
        state.get("round_idx") or 1,
        True,
    )

def _bazel_archive_format_from_url(url):
    low = url.lower().partition("?")[0]
    if low.endswith(".zip") or low.endswith(".jar") or low.endswith(".whl"):
        return "zip"
    if low.endswith(".tar"):
        return "tar"
    return "tar.gz"

def _bazel_strip_components_count(strip_prefix):
    s = (strip_prefix or "").strip("/")
    if not s:
        return 0
    return len(s.split("/"))

def _bazel_engine_fetch_repo_impl(ctx):
    """Materializes an external Bazel repository (BCR, crates.io, http_archive, git_repository, archive_override) using Struo actions."""
    spec = json_decode(ctx["attr"]["_engine_repo_spec"])
    kind = spec["kind"]
    staging = ctx["scratch_dir"] + "/staging"
    prepare_path(staging, kind = "remove")
    prepare_path(staging, kind = "directory")
    py = _bazel_engine_host_tools().get("python3") or "/usr/bin/python3"
    tree_out = declare_output("tree")
    manifest_out = declare_output("manifest.json")

    if kind == "cargo_crate":
        cname = spec["name"]
        cver = spec["version"]
        checksum = spec.get("checksum") or ""
        source = spec.get("source") or ""
        if source.startswith("git+"):
            raw_git = source[4:]
            url_q, _, rev = raw_git.partition("#")
            git_url = url_q.partition("?")[0]
            git_acquire(
                url = git_url,
                revision = rev,
                destination = staging,
                submodules = "reject",
            )
            source_id = source
        else:
            url = "https://static.crates.io/crates/" + cname + "/" + cname + "-" + cver + ".crate"
            download(
                urls = [url],
                destination = staging,
                integrity = {"sha256": checksum},
                extract = "tar.gz",
                strip_components = 1,
            )
            source_id = checksum
        # Synthesize BUILD.bazel from Cargo.toml + Cargo.lock spec and write tree + manifest.json
        synth_py = (
            "import json, os, shutil, sys, tomllib\n"
            + "staging, tree_out, manifest_out = sys.argv[1:4]\n"
            + "spec = json.loads(sys.argv[4])\n"
            + "cname = spec['name']\n"
            + "src_root = staging\n"
            + "root_toml = os.path.join(staging, 'Cargo.toml')\n"
            + "found_pkg = False\n"
            + "if os.path.exists(root_toml):\n"
            + "    try:\n"
            + "        if (tomllib.load(open(root_toml, 'rb')).get('package') or {}).get('name') == cname:\n"
            + "            found_pkg = True\n"
            + "    except Exception:\n"
            + "        pass\n"
            + "if not found_pkg:\n"
            + "    for dp, _, fns in os.walk(staging):\n"
            + "        if 'Cargo.toml' in fns:\n"
            + "            try:\n"
            + "                d = tomllib.load(open(os.path.join(dp, 'Cargo.toml'), 'rb'))\n"
            + "                if (d.get('package') or {}).get('name') == cname:\n"
            + "                    src_root = dp\n"
            + "                    break\n"
            + "            except Exception:\n"
            + "                pass\n"
            + "if os.path.exists(tree_out): shutil.rmtree(tree_out)\n"
            + "shutil.copytree(src_root, tree_out, ignore=shutil.ignore_patterns('.git'))\n"
            + "toml_p = os.path.join(tree_out, 'Cargo.toml')\n"
            + "ct = tomllib.load(open(toml_p, 'rb')) if os.path.exists(toml_p) else {}\n"
            + "pkg = ct.get('package') or {}\n"
            + "cver = spec['version']\n"
            + "hub = spec['hub_name']\n"
            + "ed_raw = pkg.get('edition') or '2015'\n"
            + "edition = str(ed_raw) if not isinstance(ed_raw, dict) else '2021'\n"
            + "lib = ct.get('lib') or {}\n"
            + "is_pm = bool(lib.get('proc-macro') or lib.get('proc_macro'))\n"
            + "lib_name = (lib.get('name') or cname).replace('-', '_')\n"
            + "lib_path = lib.get('path') or 'src/lib.rs'\n"
            + "build_cfg = pkg.get('build')\n"
            + "has_bs = False\n"
            + "bs_rel = 'build.rs'\n"
            + "if build_cfg is False: has_bs = False\n"
            + "elif isinstance(build_cfg, str) and os.path.exists(os.path.join(tree_out, build_cfg)): has_bs, bs_rel = True, build_cfg\n"
            + "elif os.path.exists(os.path.join(tree_out, 'build.rs')): has_bs = True\n"
            + "ft = ct.get('features') or {}\n"
            + "enabled, opt_deps, dep_slash_feats = {}, {}, {}\n"
            + "q = (['default'] if (spec.get('default_features', True) and 'default' in ft) else []) + list(spec.get('features') or [])\n"
            + "while q:\n"
            + "    f = q.pop(0)\n"
            + "    if f in enabled: continue\n"
            + "    enabled[f] = True\n"
            + "    if f.startswith('dep:'): opt_deps[f[4:]] = True; continue\n"
            + "    if '/' in f:\n"
            + "        dp, _, df = f.partition('/')\n"
            + "        weak = dp.endswith('?')\n"
            + "        dp_clean = dp[:-1] if weak else dp\n"
            + "        if not weak: opt_deps[dp_clean] = True\n"
            + "        dep_slash_feats.setdefault(dp_clean, set()).add(df)\n"
            + "        continue\n"
            + "    if f in ft: q.extend(ft[f] or [])\n"
            + "    else: opt_deps[f] = True\n"
            + "real_feats = sorted(f for f in enabled if not f.startswith('dep:') and '/' not in f)\n"
            + "lock_dep_repo = {}\n"
            + "lock_idx = spec.get('lock_index') or {}\n"
            + "for ds in (spec.get('lock_deps') or []):\n"
            + "    ps = ds.split(' ')\n"
            + "    if len(ps) >= 2: lock_dep_repo[ps[0]] = f'{hub}__{ps[0]}-{ps[1]}'\n"
            + "    elif ps[0] in lock_idx: lock_dep_repo[ps[0]] = lock_idx[ps[0]]\n"
            + "import platform, re\n"
            + "_sys = platform.system().lower()\n"
            + "_host_os = 'macos' if _sys == 'darwin' else _sys\n"
            + "_host_fam = 'windows' if _host_os == 'windows' else 'unix'\n"
            + "_mach = platform.machine().lower()\n"
            + "_host_arch = 'aarch64' if _mach in ('arm64', 'aarch64') else ('x86_64' if _mach in ('x86_64', 'amd64') else _mach)\n"
            + "_host_env = 'gnu' if _host_os == 'linux' else ''\n"
            + "def cfg_ok(expr):\n"
            + "    s = expr.strip()\n"
            + "    if s.startswith('cfg(') and s.endswith(')'): s = s[4:-1].strip()\n"
            + "    elif not ('(' in s or '=' in s or s in ('unix', 'windows')):\n"
            + "        return (_host_arch in s and _host_os in s)\n"
            + "    toks = re.findall(r'all|any|not|[(),=]|\"[^\"]*\"|[A-Za-z0-9_\\-]+', s)\n"
            + "    pos = [0]\n"
            + "    def ev():\n"
            + "        if pos[0] >= len(toks): return True\n"
            + "        t = toks[pos[0]]\n"
            + "        if t in ('all', 'any', 'not') and pos[0]+1 < len(toks) and toks[pos[0]+1] == '(':\n"
            + "            pos[0] += 2\n"
            + "            vals = []\n"
            + "            while pos[0] < len(toks) and toks[pos[0]] != ')':\n"
            + "                vals.append(ev())\n"
            + "                if pos[0] < len(toks) and toks[pos[0]] == ',': pos[0] += 1\n"
            + "            if pos[0] < len(toks) and toks[pos[0]] == ')': pos[0] += 1\n"
            + "            if t == 'all': return all(vals)\n"
            + "            if t == 'any': return any(vals)\n"
            + "            return not vals[0] if vals else True\n"
            + "        pos[0] += 1\n"
            + "        if pos[0] < len(toks) and toks[pos[0]] == '=':\n"
            + "            pos[0] += 1\n"
            + "            val = toks[pos[0]].strip('\"') if pos[0] < len(toks) else ''\n"
            + "            pos[0] += 1\n"
            + "            if t == 'target_os': return val == _host_os\n"
            + "            if t == 'target_family': return val == _host_fam\n"
            + "            if t == 'target_arch': return val == _host_arch\n"
            + "            if t == 'target_env': return val == _host_env\n"
            + "            if t == 'target_pointer_width': return val == '64'\n"
            + "            if t == 'target_endian': return val == 'little'\n"
            + "            if t == 'target_vendor': return val == ('apple' if _host_os == 'macos' else 'unknown')\n"
            + "            return False\n"
            + "        if t == 'unix': return _host_fam == 'unix'\n"
            + "        if t == 'windows': return _host_fam == 'windows'\n"
            + "        return False\n"
            + "    return bool(ev())\n"
            + "dep_features = {}\n"
            + "def collect_deps(sec):\n"
            + "    lbls, aliases = [], {}\n"
            + "    for dk, raw in (sec or {}).items():\n"
            + "        if isinstance(raw, str): raw = {'version': raw}\n"
            + "        tp = raw.get('package') or dk\n"
            + "        if raw.get('optional') and dk not in opt_deps and tp not in opt_deps: continue\n"
            + "        rn = lock_dep_repo.get(tp) or lock_idx.get(tp)\n"
            + "        if rn:\n"
            + "            lbl = f'@{rn}//:{tp}'\n"
            + "            if lbl not in lbls: lbls.append(lbl)\n"
            + "            if dk != tp: aliases[lbl] = dk\n"
            + "            entry = dep_features.setdefault(rn, {'features': set(), 'default_features': False})\n"
            + "            if raw.get('default-features', raw.get('default_features', True)):\n"
            + "                entry['default_features'] = True\n"
            + "            for df in (raw.get('features') or []):\n"
            + "                entry['features'].add(df)\n"
            + "            for df in dep_slash_feats.get(dk, ()):\n"
            + "                entry['features'].add(df)\n"
            + "            for df in dep_slash_feats.get(tp, ()):\n"
            + "                entry['features'].add(df)\n"
            + "    return lbls, aliases\n"
            + "nt = dict(ct.get('dependencies') or {})\n"
            + "bt = dict(ct.get('build-dependencies') or {})\n"
            + "for ck, tb in (ct.get('target') or {}).items():\n"
            + "    if cfg_ok(ck):\n"
            + "        nt.update(tb.get('dependencies') or {})\n"
            + "        bt.update(tb.get('build-dependencies') or {})\n"
            + "nd, na = collect_deps(nt)\n"
            + "bd, ba = collect_deps(bt)\n"
            + "lines = ['load(\"@rules_rust//rust:defs.bzl\", \"rust_library\", \"rust_proc_macro\")', 'load(\"@rules_rust//cargo:defs.bzl\", \"cargo_build_script\")', 'package(default_visibility = [\"//visibility:public\"])', '']\n"
            + "bs_dep = []\n"
            + "if has_bs:\n"
            + "    bsn = cname + '_build_script'\n"
            + "    bs_dep = [':' + bsn]\n"
            + "    lines += [f'cargo_build_script(name = {bsn!r}, pkg_name = {cname!r}, version = {cver!r}, edition = {edition!r}, srcs = glob([\"**/*.rs\"]), crate_root = {bs_rel!r}, crate_features = {real_feats!r}, deps = {bd!r}, aliases = {ba!r}, data = glob([\"**\"], exclude = [\"BUILD.bazel\"]))', '']\n"
            + "rfn = 'rust_proc_macro' if is_pm else 'rust_library'\n"
            + "lines += [f'{rfn}(name = {cname!r}, crate_name = {lib_name!r}, pkg_name = {cname!r}, version = {cver!r}, edition = {edition!r}, srcs = glob([\"**/*.rs\"]), crate_root = {lib_path!r}, crate_features = {real_feats!r}, compile_data = glob([\"**\"], exclude = [\"BUILD.bazel\", \"**/*.rs\"], allow_empty = True), deps = {(nd + bs_dep)!r}, aliases = {na!r})']\n"
            + "with open(os.path.join(tree_out, 'BUILD.bazel'), 'w', encoding='utf-8') as f:\n"
            + "    f.write('\\n'.join(lines) + '\\n')\n"
            + "all_f = []\n"
            + "for dp, _, fns in os.walk(tree_out):\n"
            + "    for fn in fns:\n"
            + "        all_f.append(os.path.relpath(os.path.join(dp, fn), tree_out).replace(os.sep, '/'))\n"
            + "dep_feats_json = {k: {'features': sorted(v['features']), 'default_features': v['default_features']} for k, v in dep_features.items()}\n"
            + "with open(manifest_out, 'w', encoding='utf-8') as f:\n"
            + "    json.dump({'tree': sys.argv[5], 'files': sorted(all_f), 'dep_features': dep_feats_json, 'applied_features': sorted(spec.get('features') or []), 'applied_default_features': bool(spec.get('default_features', True))}, f, sort_keys=True)\n"
        )
        run_action(
            display_name = "Synthesize Bazel crate · " + cname + "@" + cver,
            argv = [py, "-c", synth_py, staging, tree_out, manifest_out, _json_encode(spec), tree_out],
            inputs = [staging],
            outputs = [tree_out, manifest_out],
            env = {"PATH": "/bin:/usr/bin:/usr/local/bin"},
            sandbox = "off",
            cacheable = True,
            toolchain_identity = "struo.bazel.cargo_crate.v4\x00" + cname + "@" + cver + "\x00" + source_id + "\x00" + _json_encode([spec.get("features") or [], bool(spec.get("default_features", True))]),
            identifier = ctx["label"]["id"] + ":cargo-crate",
        )
        return {"label_id": ctx["label"]["id"], "artifact_root": tree_out}

    if kind == "bcr":
        bcr_py = (
            "import base64, hashlib, io, json, os, shutil, subprocess, sys, tarfile, urllib.request, zipfile\n"
            + "tree_out, manifest_out, tree_rel = sys.argv[1:4]\n"
            + "spec = json.loads(sys.argv[4])\n"
            + "mod, ver = spec['name'], spec['version']\n"
            + "base = f'https://bcr.bazel.build/modules/{mod}/{ver}'\n"
            + "src_doc = json.loads(urllib.request.urlopen(base + '/source.json').read().decode('utf-8'))\n"
            + "def verify(data, sri):\n"
            + "    if not sri: return\n"
            + "    algo, _, b64 = sri.partition('-')\n"
            + "    h = hashlib.new(algo, data).digest()\n"
            + "    if base64.b64encode(h).decode('ascii') != b64:\n"
            + "        raise RuntimeError(f'integrity mismatch for {mod}@{ver}')\n"
            + "raw = urllib.request.urlopen(src_doc['url']).read()\n"
            + "verify(raw, src_doc.get('integrity', ''))\n"
            + "if os.path.exists(tree_out): shutil.rmtree(tree_out)\n"
            + "os.makedirs(tree_out, exist_ok=True)\n"
            + "sp = (src_doc.get('strip_prefix') or '').strip('/')\n"
            + "url_low = src_doc['url'].lower().partition('?')[0]\n"
            + "if url_low.endswith('.zip'):\n"
            + "    with zipfile.ZipFile(io.BytesIO(raw)) as zf:\n"
            + "        for m in zf.infolist():\n"
            + "            if m.is_dir(): continue\n"
            + "            rel = m.filename[len(sp)+1:] if (sp and m.filename.startswith(sp + '/')) else m.filename\n"
            + "            if not rel or rel.startswith('..') or os.path.isabs(rel): continue\n"
            + "            dst = os.path.join(tree_out, rel)\n"
            + "            os.makedirs(os.path.dirname(dst), exist_ok=True)\n"
            + "            with open(dst, 'wb') as outf: outf.write(zf.read(m))\n"
            + "else:\n"
            + "    with tarfile.open(fileobj=io.BytesIO(raw), mode='r:*') as tf:\n"
            + "        for m in tf.getmembers():\n"
            + "            if not m.isfile(): continue\n"
            + "            name = m.name.lstrip('./')\n"
            + "            rel = name[len(sp)+1:] if (sp and name.startswith(sp + '/')) else name\n"
            + "            if not rel or rel.startswith('..') or os.path.isabs(rel): continue\n"
            + "            dst = os.path.join(tree_out, rel)\n"
            + "            os.makedirs(os.path.dirname(dst), exist_ok=True)\n"
            + "            with open(dst, 'wb') as outf: outf.write(tf.extractfile(m).read())\n"
            + "for orel, osri in (src_doc.get('overlay') or {}).items():\n"
            + "    odata = urllib.request.urlopen(base + '/overlay/' + orel).read()\n"
            + "    verify(odata, osri)\n"
            + "    dst = os.path.join(tree_out, orel)\n"
            + "    os.makedirs(os.path.dirname(dst), exist_ok=True)\n"
            + "    with open(dst, 'wb') as outf: outf.write(odata)\n"
            + "pstrip = str(src_doc.get('patch_strip') or 0)\n"
            + "for pname, psri in (src_doc.get('patches') or {}).items():\n"
            + "    pdata = urllib.request.urlopen(base + '/patches/' + pname).read()\n"
            + "    verify(pdata, psri)\n"
            + "    subprocess.run(['patch', '-p' + pstrip], input=pdata, cwd=tree_out, check=True)\n"
            + "ws_abs = spec.get('workspace_abs') or ''\n"
            + "ov_strip = str(spec.get('patch_strip') or 0)\n"
            + "for plbl in (spec.get('patches') or []):\n"
            + "    prel = plbl.lstrip('@/').replace(':', '/')\n"
            + "    pp = os.path.join(ws_abs, prel)\n"
            + "    if os.path.isfile(pp):\n"
            + "        subprocess.run(['patch', '-p' + ov_strip], input=open(pp, 'rb').read(), cwd=tree_out, check=True)\n"
            + "all_f = []\n"
            + "for dp, _, fns in os.walk(tree_out):\n"
            + "    for fn in fns:\n"
            + "        all_f.append(os.path.relpath(os.path.join(dp, fn), tree_out).replace(os.sep, '/'))\n"
            + "with open(manifest_out, 'w', encoding='utf-8') as f:\n"
            + "    json.dump({'tree': tree_rel, 'files': sorted(all_f)}, f, sort_keys=True)\n"
        )
        run_action(
            display_name = "Fetch BCR module · " + spec["name"] + "@" + spec["version"],
            argv = [py, "-c", bcr_py, tree_out, manifest_out, tree_out, _json_encode(spec)],
            inputs = [],
            outputs = [tree_out, manifest_out],
            env = {"PATH": "/bin:/usr/bin:/usr/local/bin"},
            sandbox = "off",
            cacheable = True,
            toolchain_identity = "struo.bazel.bcr.v1\x00" + spec["name"] + "@" + spec["version"],
            identifier = ctx["label"]["id"] + ":bcr-fetch",
        )
        return {"label_id": ctx["label"]["id"], "artifact_root": tree_out}

    if kind in ["http_archive", "archive"]:
        rattrs = spec.get("attrs") or spec.get("override") or {}
        urls = rattrs.get("urls") or ([] if not rattrs.get("url") else [rattrs["url"]])
        if not urls:
            fail("Bazel archive repository `" + spec["name"] + "` has no URLs")
        integrity = None
        if rattrs.get("sha256"):
            integrity = {"sha256": rattrs["sha256"]}
        elif rattrs.get("integrity"):
            parsed_int = _bazel_integrity_digest(rattrs["integrity"])
            if parsed_int != None:
                integrity = {parsed_int["algorithm"]: parsed_int["hex"]}
        fmt = _bazel_archive_format_from_url(urls[0])
        sc = _bazel_strip_components_count(rattrs.get("strip_prefix") or "")
        download(urls = urls, destination = staging, integrity = integrity or {}, extract = fmt, strip_components = sc)
        if rattrs.get("build_file_content") != None:
            write_path(staging + "/BUILD.bazel", rattrs["build_file_content"])
    elif kind in ["git_repository", "new_git_repository", "git"]:
        rattrs = spec.get("attrs") or spec.get("override") or {}
        git_acquire(
            url = rattrs["remote"],
            revision = rattrs.get("commit") or "",
            destination = staging,
            submodules = "reject",
        )
        if rattrs.get("build_file_content") != None:
            write_path(staging + "/BUILD.bazel", rattrs["build_file_content"])
    elif kind in ["http_file", "http_jar"]:
        rattrs = spec.get("attrs") or {}
        urls = rattrs.get("urls") or ([] if not rattrs.get("url") else [rattrs["url"]])
        fname = rattrs.get("downloaded_file_path") or rattrs.get("downloaded_file_name") or "downloaded"
        sub = "jar" if kind == "http_jar" else "file"
        integrity = {"sha256": rattrs["sha256"]} if rattrs.get("sha256") else {}
        download(urls = urls, destination = staging + "/" + sub + "/" + fname, integrity = integrity)
        write_path(staging + "/" + sub + "/BUILD.bazel", 'package(default_visibility = ["//visibility:public"])\nfilegroup(name = "' + sub + '", srcs = ["' + fname + '"])\nexports_files(["' + fname + '"])\n')
    elif kind == "starlark_repo_rule":
        for op in (spec.get("ops") or []):
            op_kind = op.get("op")
            if op_kind == "download":
                urls = op.get("urls") or []
                if urls:
                    integrity = {}
                    if op.get("sha256"):
                        integrity = {"sha256": op["sha256"]}
                    elif op.get("integrity"):
                        parsed_int = _bazel_integrity_digest(op["integrity"])
                        if parsed_int != None:
                            integrity = {parsed_int["algorithm"]: parsed_int["hex"]}
                    dst = staging + "/" + (op.get("output") or "downloaded").lstrip("/")
                    download(urls = urls, destination = dst, integrity = integrity)
            elif op_kind == "download_and_extract":
                urls = op.get("urls") or []
                if urls:
                    integrity = {}
                    if op.get("sha256"):
                        integrity = {"sha256": op["sha256"]}
                    elif op.get("integrity"):
                        parsed_int = _bazel_integrity_digest(op["integrity"])
                        if parsed_int != None:
                            integrity = {parsed_int["algorithm"]: parsed_int["hex"]}
                    fmt = op.get("type") or _bazel_archive_format_from_url(urls[0])
                    sc = _bazel_strip_components_count(op.get("strip_prefix") or "")
                    out_sub = (op.get("output") or "").lstrip("/")
                    dst = (staging + "/" + out_sub) if out_sub else staging
                    download(urls = urls, destination = dst, integrity = integrity, extract = fmt, strip_components = sc)
            elif op_kind == "symlink":
                t = op.get("target") or ""
                dst = staging + "/" + (op.get("output") or "").lstrip("/")
                if t:
                    copy_path(t, dst)
        for rel, content in sorted((spec.get("files") or {}).items()):
            write_path(staging + "/" + rel.lstrip("/"), content)

    index_py = (
        "import json, os, shutil, subprocess, sys\n"
        + "staging, tree_out, manifest_out, tree_rel = sys.argv[1:5]\n"
        + "spec = json.loads(sys.argv[5])\n"
        + "if os.path.exists(tree_out): shutil.rmtree(tree_out)\n"
        + "shutil.copytree(staging, tree_out)\n"
        + "rattrs = spec.get('attrs') or spec.get('override') or {}\n"
        + "ws_abs = spec.get('workspace_abs') or ''\n"
        + "pstrip = str(rattrs.get('patch_strip') or 0)\n"
        + "for plbl in (rattrs.get('patches') or []):\n"
        + "    prel = plbl.lstrip('@/').replace(':', '/')\n"
        + "    pp = os.path.join(ws_abs, prel)\n"
        + "    if os.path.isfile(pp):\n"
        + "        subprocess.run(['patch', '-p' + pstrip], input=open(pp, 'rb').read(), cwd=tree_out, check=True)\n"
        + "for op in (spec.get('ops') or []):\n"
        + "    okind = op.get('op')\n"
        + "    if okind == 'extract':\n"
        + "        arch = os.path.join(tree_out, op.get('archive') or '')\n"
        + "        dst = os.path.join(tree_out, op.get('output') or '') if op.get('output') else tree_out\n"
        + "        if os.path.isfile(arch):\n"
        + "            os.makedirs(dst, exist_ok=True)\n"
        + "            subprocess.run(['tar', '-xf', arch, '-C', dst], check=True)\n"
        + "    elif okind == 'patch':\n"
        + "        prel = (op.get('patch_file') or '').lstrip('@/').replace(':', '/')\n"
        + "        pp = os.path.join(ws_abs, prel)\n"
        + "        if os.path.isfile(pp):\n"
        + "            subprocess.run(['patch', '-p' + str(op.get('strip') or 0)], input=open(pp, 'rb').read(), cwd=tree_out, check=True)\n"
        + "all_f = []\n"
        + "for dp, _, fns in os.walk(tree_out):\n"
        + "    for fn in fns:\n"
        + "        all_f.append(os.path.relpath(os.path.join(dp, fn), tree_out).replace(os.sep, '/'))\n"
        + "with open(manifest_out, 'w', encoding='utf-8') as f:\n"
        + "    json.dump({'tree': tree_rel, 'files': sorted(all_f)}, f, sort_keys=True)\n"
    )
    run_action(
        display_name = "Index Bazel repository · " + spec["name"],
        argv = [py, "-c", index_py, staging, tree_out, manifest_out, tree_out, _json_encode(spec)],
        inputs = [staging],
        outputs = [tree_out, manifest_out],
        env = {"PATH": "/bin:/usr/bin:/usr/local/bin"},
        sandbox = "off",
        cacheable = True,
        toolchain_identity = "struo.bazel.index.v1\x00" + spec["name"],
        identifier = ctx["label"]["id"] + ":repo-index",
    )
    return {"label_id": ctx["label"]["id"], "artifact_root": tree_out}

# --- Pure-Starlark Bazel action / test / run lowering -----------------------

_BAZEL_TEST_TIMEOUT_SECONDS = {
    "short": 60,
    "moderate": 300,
    "long": 900,
    "eternal": 3600,
}

_BAZEL_TEST_SIZE_TIMEOUT = {
    "small": "short",
    "medium": "moderate",
    "large": "long",
    "enormous": "eternal",
}

def _bazel_engine_emit_template_action(ctx, action, shadow_rel, producers, tools):
    src = action["template"]
    dst = action["outputs"][0]
    subs = action.get("substitutions") or {}
    is_exec = bool(action.get("is_executable"))
    # Fast path: when template is a static source file on disk, expand in Starlark and write directly!
    if _bazel_input_producer(src, producers) == None and not src.startswith("external/") and not src.startswith("bazel-out/"):
        tpl_abs = workspace_root() + "/" + _package_relative(ctx, src)
        raw = host_file_read(tpl_abs) if host_file_exists(tpl_abs) else None
        if raw != None:
            rendered = raw
            for k, v in subs.items():
                rendered = rendered.replace(k, v)
            if is_exec:
                tmp = ctx["scratch_dir"] + "/tpl_" + content_sha256(dst)[:16]
                write_path(tmp, rendered)
                copy_path(tmp, shadow_rel + "/" + dst, kind = "executable_file")
            else:
                write_path(shadow_rel + "/" + dst, rendered)
            return
    # General path: generated template expanded by a deterministic cacheable python3 action
    py = tools.get("python3") or "/usr/bin/python3"
    subs_json = _json_encode(subs)
    py_code = (
        "import json, os, sys\n"
        + "src, dst, subs_s, is_exec = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4] == '1'\n"
        + "text = open(src, 'r', encoding='utf-8').read()\n"
        + "for k, v in json.loads(subs_s).items():\n"
        + "    text = text.replace(k, v)\n"
        + "os.makedirs(os.path.dirname(dst) or '.', exist_ok=True)\n"
        + "open(dst, 'w', encoding='utf-8').write(text)\n"
        + "if is_exec:\n"
        + "    os.chmod(dst, 0o755)\n"
    )
    parent = _parent_dir(dst)
    run_action(
        display_name = "Bazel TemplateExpand · " + ctx["label"]["name"],
        argv = [py, "-c", py_code, src, dst, subs_json, "1" if is_exec else "0"],
        inputs = [shadow_rel + "/" + src],
        outputs = [shadow_rel + "/" + dst],
        cwd = shadow_rel,
        env = {"PATH": "/bin:/usr/bin:/usr/local/bin"},
        sandbox = "off",
        cacheable = True,
        inherit_parent_env = False,
        depends_on_prior_actions = False,
        create_dirs = [shadow_rel + "/" + parent] if parent else [],
        clean_paths = [shadow_rel + "/" + dst],
        toolchain_identity = "struo.bazel.template.v1\x00" + py,
        identifier = "bazel:TemplateExpand:" + dst,
    )

def _bazel_engine_emit_write_file(ctx, action, shadow_rel, force_executable = False):
    dst = action["outputs"][0]
    content = action.get("file_contents") or ""
    if action.get("is_executable") or force_executable:
        tmp = ctx["scratch_dir"] + "/write_" + content_sha256(dst)[:16]
        write_path(tmp, content)
        copy_path(tmp, shadow_rel + "/" + dst, kind = "executable_file")
    else:
        write_path(shadow_rel + "/" + dst, content)

def _bazel_engine_materialize_execroot(ctx, plan, shadow):
    actions = plan["actions"]
    tools = plan.get("tools") or {}
    repositories = ctx["attr"].get("_graph_repositories") or {}
    producers = {out: True for act in actions for out in act["outputs"]}

    # Collect pre-built artifacts from shared dependency targets (bazel_target / bazel_binary / bazel_test)
    dep_artifacts = {}
    dep_dirs = {}
    for dep in (ctx.get("deps") or []):
        if type(dep) != "dict":
            continue
        for k, v in (dep.get("bazel_artifacts") or {}).items():
            dep_artifacts[k] = v
        for k in (dep.get("bazel_dir_artifacts") or []):
            dep_dirs[k] = True

    # Stage source inputs, shared dependency artifacts, external repos, and virtual built-ins.
    target_summary = plan.get("target") or {}
    extra_target_outs = list(target_summary.get("outputs") or [])
    if target_summary.get("executable") and target_summary["executable"] not in extra_target_outs:
        extra_target_outs.append(target_summary["executable"])
    if target_summary.get("runfiles") and target_summary["runfiles"] not in extra_target_outs:
        extra_target_outs.append(target_summary["runfiles"])
    sources_map = {}
    for act in actions:
        for path in act["inputs"]:
            if _bazel_input_producer(path, producers) == None:
                sources_map[path] = True
    for out_p in extra_target_outs:
        if _bazel_input_producer(out_p, producers) == None and (out_p in dep_artifacts or _bazel_input_producer(out_p, dep_dirs) != None):
            sources_map[out_p] = True
    sources = sorted(sources_map.keys())

    staged_dep_dirs = {}
    for path in sources:
        if path in dep_artifacts:
            if path in dep_dirs:
                if path not in staged_dep_dirs:
                    staged_dep_dirs[path] = True
                    copy_path(dep_artifacts[path], shadow + "/" + path, kind = "tree")
            else:
                copy_path(dep_artifacts[path], shadow + "/" + path)
        elif dep_dirs and _bazel_input_producer(path, dep_dirs) != None:
            parent_dir = _bazel_input_producer(path, dep_dirs)
            if parent_dir in dep_artifacts and parent_dir not in staged_dep_dirs:
                staged_dep_dirs[parent_dir] = True
                copy_path(dep_artifacts[parent_dir], shadow + "/" + parent_dir, kind = "tree")
        elif path.startswith("external/"):
            repo_name, _, rel = path[len("external/"):].partition("/")
            root = repositories.get(repo_name)
            if root:
                copy_path(root + "/" + rel, shadow + "/" + path)
            else:
                vcontent = _bazel_virtual_file_read(repo_name, rel)
                if vcontent != None:
                    write_path(shadow + "/" + path, vcontent)
                else:
                    fail("Bazel action input has no resolved repository producer: " + path)
        elif path.startswith("bazel-out/"):
            fail("Bazel generated input has no declared producer: " + path)
        else:
            copy_path(_package_relative(ctx, path), shadow + "/" + path)

    # Pre-index runfiles trees so spawns that consume a runfiles tree depend on its staged entries
    tree_inputs = {}
    for act in actions:
        if act["kind"] in ["symlink_tree", "runfiles_tree"] or act["mnemonic"] in ["RunfilesTree", "SymlinkTree"]:
            out_tree = act["outputs"][0]
            tree_inputs[out_tree] = list(act["inputs"])

    identity = _bazel_engine_toolchain_identity_for_actions(ctx, actions, tools)
    rc_action_env = plan.get("rc_action_env") or {}

    for index in _bazel_topological_sort(actions):
        act = actions[index]
        kind = act["kind"]
        if kind == "spawn":
            merged_env = dict(rc_action_env)
            merged_env.update(ctx["attr"].get("env") or {})
            merged_env.update(act.get("env") or {})
            inputs = list(act["inputs"])
            for p in act["inputs"]:
                inputs.extend(_bazel_input_producer(p, tree_inputs) or [])
            act_for_emit = dict(act, inputs = _unique(inputs), env = merged_env)
            _bazel_emit_spawn_action(ctx, act_for_emit, index, shadow, identity)
        elif kind == "write":
            plan_exe = (plan.get("target") or {}).get("executable")
            exe_p = plan_exe["path"] if type(plan_exe) == "dict" else plan_exe
            _bazel_engine_emit_write_file(ctx, act, shadow, force_executable = (act["outputs"][0] == exe_p))
        elif kind == "template":
            _bazel_engine_emit_template_action(ctx, act, shadow, producers, tools)
        elif kind == "symlink":
            if act.get("target_path") != None:
                link_path(act["target_path"], shadow + "/" + act["outputs"][0])
            else:
                _bazel_emit_symlink_action(ctx, act, index, shadow)
        elif kind == "symlink_tree":
            if act["inputs"]:
                copy_path(shadow + "/" + act["inputs"][0], shadow + "/" + act["outputs"][0])
            else:
                write_path(shadow + "/" + act["outputs"][0], "")
        elif kind == "runfiles_tree":
            tree = act["outputs"][0]
            destination = shadow + "/" + tree
            entries = act.get("entries") or {}
            pairs = sorted(entries.items()) if type(entries) == "dict" else list(entries)
            for rname, rsrc in pairs:
                if rname == "MANIFEST":
                    continue
                if rsrc:
                    copy_path(shadow + "/" + rsrc, destination + "/" + rname)
                else:
                    write_path(destination + "/" + rname, "")
        elif kind == "empty_write":
            write_path(shadow + "/" + act["outputs"][0], "")

    own_artifacts = {}
    own_dir_set = {}
    for act in actions:
        dir_set = {d: True for d in (act.get("dir_outputs") or [])}
        is_tree_act = act["kind"] in ["symlink_tree", "runfiles_tree"] or act["mnemonic"] in ["RunfilesTree", "SymlinkTree"]
        for out_p in act["outputs"]:
            own_artifacts[out_p] = shadow + "/" + out_p
            if out_p in dir_set or (is_tree_act and out_p.endswith(".runfiles")):
                own_dir_set[out_p] = True
    for out_p in extra_target_outs:
        if out_p not in own_artifacts and out_p in dep_artifacts:
            own_artifacts[out_p] = shadow + "/" + out_p
            if out_p in dep_dirs:
                own_dir_set[out_p] = True
    return {
        "identity": identity,
        "action_count": len(actions),
        "artifacts": own_artifacts,
        "dir_artifacts": sorted(own_dir_set.keys()),
    }

def _bazel_engine_actions_impl(ctx, providers):
    """Executes pure-Starlark Bazel actions for `build`, `test`, `test-discovery`, `run`, and `metadata`."""
    plan = json_decode(ctx["attr"]["_engine_plan"])
    capability = ctx["capability"]
    label = ctx["attr"]["bazel_label"]
    rule_kind = ctx["attr"]["bazel_rule_kind"]
    target_summary = plan["target"]
    tools = plan.get("tools") or {}

    if capability == "metadata":
        return {
            "label_id": ctx["label"]["id"],
            "bazel_label": label,
            "bazel_rule_kind": rule_kind,
            providers[0]: True,
        }

    if capability == "test-discovery":
        test_dir = _test_output_dir(ctx)
        inventory = test_dir + "/inventory.json"
        write_path(inventory, _json_encode({
            "schema": "struo.test_inventory.v1",
            "target": ctx["label"]["id"],
            "units": [label],
        }))
        return {
            "label_id": ctx["label"]["id"],
            "bazel_label": label,
            "bazel_rule_kind": rule_kind,
            "test_inventory": inventory,
            "test_info": {
                "schema": "struo.test_info.v1",
                "target": ctx["label"]["id"],
                "runner": {"type": "bazel_test", "display_name": rule_kind, "metadata": {"bazel_label": label}},
                "outputs": {"results": test_dir + "/test_results.json", "logs": [test_dir + "/test.log"], "native_results": [], "coverage": []},
                "listing": {"supported": True, "strategy": "normalized_results"},
            },
            providers[0]: True,
            "struo_test_info": True,
        }

    shadow = declare_output("execroot")
    built = _bazel_engine_materialize_execroot(ctx, plan, shadow)
    exe_rel = target_summary.get("executable")
    runfiles_rel = target_summary.get("runfiles")
    out_paths = [shadow + "/" + o for o in (target_summary.get("outputs") or [])]
    default_out = (shadow + "/" + exe_rel) if exe_rel else (out_paths[0] if out_paths else shadow)

    if capability == "build":
        res = {
            "label_id": ctx["label"]["id"],
            "bazel_label": label,
            "bazel_rule_kind": rule_kind,
            "execution_mode": "own",
            "action_count": built["action_count"],
            "default_output": default_out,
            "outputs": out_paths,
            "bazel_artifacts": built["artifacts"],
            "bazel_dir_artifacts": built["dir_artifacts"],
        }
        for p in providers:
            res[p] = True
        if exe_rel:
            res.update(_struo_executable_fields(
                shadow + "/" + exe_rel,
                runtime_files = ([shadow + "/" + runfiles_rel] if runfiles_rel else []),
                os = _struo_normalize_os(host_os()),
                architecture = _struo_normalize_architecture(host_arch()),
            ))
        return res

    shadow_abs = workspace_root() + "/" + shadow
    base_env = {"PATH": "/bin:/usr/bin:/usr/local/bin"}
    base_env.update(ctx["attr"].get("env") or {})
    base_env.update(target_summary.get("run_env") or {})
    for inherited in (target_summary.get("run_env_inherit") or []):
        val = host_env(inherited)
        if val != None:
            base_env[inherited] = val

    if capability == "run":
        if not exe_rel:
            fail(ctx["label"]["id"] + ": Bazel target `" + label + "` has no executable output")
        run_dir = ctx["build_dir"] + "/run"
        log = run_dir + "/stdout.log"
        marker = run_dir + "/run.json"
        prepare_path(run_dir, kind = "directory")
        run_env = dict(base_env)
        run_env["BUILD_WORKSPACE_DIRECTORY"] = workspace_root()
        run_env["BUILD_WORKING_DIRECTORY"] = workspace_root()
        if runfiles_rel:
            run_env["RUNFILES_DIR"] = shadow_abs + "/" + runfiles_rel
            run_env["RUNFILES_MANIFEST_FILE"] = shadow_abs + "/" + runfiles_rel + "/MANIFEST"
            run_env["JAVA_RUNFILES"] = shadow_abs + "/" + runfiles_rel
            run_env["PYTHON_RUNFILES"] = shadow_abs + "/" + runfiles_rel
        run_args = list(target_summary.get("args") or []) + list((ctx.get("run") or {}).get("args") or [])
        run_inputs = [shadow + "/" + exe_rel] + ([shadow + "/" + runfiles_rel] if runfiles_rel else [])
        run_action(
            display_name = "Run Bazel target · " + label,
            argv = [shadow_abs + "/" + exe_rel] + run_args,
            inputs = run_inputs,
            outputs = [run_dir, log],
            stdout = log,
            stderr = log,
            cwd = shadow,
            env = run_env,
            sandbox = "off",
            cacheable = False,
            inherit_parent_env = False,
            toolchain_identity = "struo.bazel.run.v1\x00" + label,
            identifier = ctx["label"]["id"] + ":bazel-run",
        )
        write_path(marker, _run_result_json(ctx["label"]["id"]))
        res = {
            "label_id": ctx["label"]["id"],
            "bazel_label": label,
            "bazel_rule_kind": rule_kind,
            "execution_mode": "own",
            "action_count": built["action_count"],
            "default_output": marker,
            "binary": shadow + "/" + exe_rel,
        }
        for p in providers:
            res[p] = True
        res.update(_struo_executable_fields(
            shadow + "/" + exe_rel,
            runtime_files = ([shadow + "/" + runfiles_rel] if runfiles_rel else []),
            os = _struo_normalize_os(host_os()),
            architecture = _struo_normalize_architecture(host_arch()),
        ))
        return res

    if capability == "test":
        if not exe_rel:
            fail(ctx["label"]["id"] + ": Bazel test target `" + label + "` has no executable output")
        test_meta = target_summary.get("test") or {}
        size = test_meta.get("size") or "medium"
        timeout_name = test_meta.get("timeout") or _BAZEL_TEST_SIZE_TIMEOUT.get(size, "moderate")
        timeout_secs = _BAZEL_TEST_TIMEOUT_SECONDS.get(timeout_name, 300)
        shards = int(test_meta.get("shard_count") or 1)
        if shards < 1:
            shards = 1
        test_dir = _test_output_dir(ctx)
        results_path = test_dir + "/test_results.json"
        log_path = test_dir + "/test.log"
        inventory_path = test_dir + "/inventory.json"
        prepare_path(test_dir, kind = "directory")
        write_path(inventory_path, _json_encode({
            "schema": "struo.test_inventory.v1",
            "target": ctx["label"]["id"],
            "units": [label],
        }))

        test_env = dict(base_env)
        test_env.update(plan.get("rc_test_env") or {})
        test_env.update(ctx["attr"].get("test_env") or {})
        test_args = list(target_summary.get("args") or []) + list(plan.get("rc_test_args") or [])
        test_filter = ((ctx.get("test") or {}).get("filters") or [])
        if test_filter:
            test_env["TESTBRIDGE_TEST_ONLY"] = ":".join(test_filter)

        py = tools.get("python3") or "/usr/bin/python3"
        runner_script = test_dir + "/struo_bazel_test_runner.py"
        runner_cfg = {
            "target_id": ctx["label"]["id"],
            "bazel_label": label,
            "rule_kind": rule_kind,
            "workspace_name": plan.get("workspace_name") or "_main",
            "executable": shadow_abs + "/" + exe_rel,
            "exe_rel": exe_rel,
            "runfiles_dir": (shadow_abs + "/" + runfiles_rel) if runfiles_rel else "",
            "args": test_args,
            "shards": shards,
            "size": size,
            "timeout": timeout_secs,
            "test_dir": workspace_root() + "/" + test_dir,
            "results_path": workspace_root() + "/" + results_path,
            "log_path": workspace_root() + "/" + log_path,
            "base_env": test_env,
            "shell": host_which("sh") or "sh",
        }
        runner_py = (
            "import json, os, shutil, subprocess, sys, time\n"
            + "cfg = json.loads(sys.argv[1])\n"
            + "cases = []\n"
            + "logs = []\n"
            + "overall_ok = True\n"
            + "t0 = time.monotonic()\n"
            + "for shard in range(cfg['shards']):\n"
            + "    sdir = os.path.join(cfg['test_dir'], f'shard-{shard}')\n"
            + "    tmp = os.path.join(sdir, 'tmp')\n"
            + "    out_dir = os.path.join(sdir, 'outputs')\n"
            + "    man_dir = os.path.join(sdir, 'outputs_manifest')\n"
            + "    os.makedirs(tmp, exist_ok=True)\n"
            + "    os.makedirs(out_dir, exist_ok=True)\n"
            + "    os.makedirs(man_dir, exist_ok=True)\n"
            + "    env = dict(cfg['base_env'])\n"
            + "    env.update({\n"
            + "        'HOME': tmp,\n"
            + "        'TEST_TARGET': cfg['bazel_label'],\n"
            + "        'TEST_WORKSPACE': cfg['workspace_name'],\n"
            + "        'TEST_BINARY': cfg['exe_rel'],\n"
            + "        'TEST_SIZE': cfg['size'],\n"
            + "        'TEST_TIMEOUT': str(cfg['timeout']),\n"
            + "        'TEST_RANDOM_SEED': '1',\n"
            + "        'TEST_TMPDIR': tmp,\n"
            + "        'XML_OUTPUT_FILE': os.path.join(sdir, 'test.xml'),\n"
            + "        'TEST_PREMATURE_EXIT_FILE': os.path.join(sdir, 'exited_prematurely'),\n"
            + "        'TEST_UNDECLARED_OUTPUTS_DIR': out_dir,\n"
            + "        'TEST_UNDECLARED_OUTPUTS_MANIFEST': os.path.join(man_dir, 'MANIFEST'),\n"
            + "        'TEST_UNDECLARED_OUTPUTS_ANNOTATIONS': os.path.join(man_dir, 'ANNOTATIONS'),\n"
            + "        'TEST_UNDECLARED_OUTPUTS_ANNOTATIONS_DIR': man_dir,\n"
            + "    })\n"
            + "    if cfg['runfiles_dir']:\n"
            + "        env['TEST_SRCDIR'] = cfg['runfiles_dir']\n"
            + "        env['RUNFILES_DIR'] = cfg['runfiles_dir']\n"
            + "        env['RUNFILES_MANIFEST_FILE'] = os.path.join(cfg['runfiles_dir'], 'MANIFEST')\n"
            + "        env['JAVA_RUNFILES'] = cfg['runfiles_dir']\n"
            + "        env['PYTHON_RUNFILES'] = cfg['runfiles_dir']\n"
            + "    if cfg['shards'] > 1:\n"
            + "        env['TEST_SHARD_INDEX'] = str(shard)\n"
            + "        env['TEST_TOTAL_SHARDS'] = str(cfg['shards'])\n"
            + "        env['TEST_SHARD_STATUS_FILE'] = os.path.join(sdir, 'shard_status')\n"
            + "    cwd = os.path.join(cfg['runfiles_dir'], cfg['workspace_name']) if (cfg['runfiles_dir'] and os.path.isdir(os.path.join(cfg['runfiles_dir'], cfg['workspace_name']))) else os.getcwd()\n"
            + "    st = time.monotonic()\n"
            + "    try:\n"
            + "        try:\n"
            + "            proc = subprocess.run([cfg['executable']] + cfg['args'], cwd=cwd, env=env, capture_output=True, text=True, timeout=cfg['timeout'])\n"
            + "        except OSError as oe:\n"
            + "            if oe.errno == 8:\n"
            + "                shell_exe = cfg.get('shell') or shutil.which('sh') or 'sh'\n"
            + "                proc = subprocess.run([shell_exe, cfg['executable']] + cfg['args'], cwd=cwd, env=env, capture_output=True, text=True, timeout=cfg['timeout'])\n"
            + "            else:\n"
            + "                raise\n"
            + "        rc = proc.returncode\n"
            + "        out_txt = (proc.stdout or '') + (proc.stderr or '')\n"
            + "    except subprocess.TimeoutExpired as e:\n"
            + "        rc = 124\n"
            + "        out_txt = f'TIMEOUT after {cfg[\"timeout\"]}s\\n' + (e.stdout.decode() if isinstance(e.stdout, bytes) else (e.stdout or ''))\n"
            + "    dur_ms = int((time.monotonic() - st) * 1000)\n"
            + "    logs.append(out_txt)\n"
            + "    ok = (rc == 0)\n"
            + "    if not ok:\n"
            + "        overall_ok = False\n"
            + "    cname = cfg['bazel_label'] if cfg['shards'] == 1 else f\"{cfg['bazel_label']}[shard {shard+1}/{cfg['shards']}]\"\n"
            + "    status = 'passed' if ok else 'failed'\n"
            + "    cases.append({'id': cname, 'name': cname, 'suite': cfg['bazel_label'], 'status': status, 'duration_ms': dur_ms, 'runner_metadata': {'bazel_label': cfg['bazel_label'], 'shard': shard, 'total_shards': cfg['shards']}, 'attempts': [{'attempt': 1, 'status': status, 'duration_ms': dur_ms, 'output': out_txt}]})\n"
            + "with open(cfg['log_path'], 'w', encoding='utf-8') as f:\n"
            + "    f.write('\\n'.join(logs))\n"
            + "passed = sum(1 for c in cases if c['status'] == 'passed')\n"
            + "failed = len(cases) - passed\n"
            + "report = {\n"
            + "    'schema': 'struo.test_results.v1',\n"
            + "    'target': cfg['target_id'],\n"
            + "    'runner': {'type': 'bazel_test', 'metadata': {'bazel_label': cfg['bazel_label'], 'rule_kind': cfg['rule_kind']}},\n"
            + "    'status': 'passed' if overall_ok else 'failed',\n"
            + "    'summary': {'total': len(cases), 'passed': passed, 'failed': failed, 'skipped': 0, 'flaky': 0, 'duration_ms': int((time.monotonic() - t0) * 1000)},\n"
            + "    'cases': cases,\n"
            + "    'artifacts': {'logs': [cfg['log_path']], 'native_results': [], 'coverage': []},\n"
            + "}\n"
            + "with open(cfg['results_path'], 'w', encoding='utf-8') as f:\n"
            + "    json.dump(report, f, indent=2, sort_keys=True)\n"
            + "if logs:\n"
            + "    sys.stdout.write('\\n'.join(logs))\n"
            + "sys.exit(0 if overall_ok else 1)\n"
        )
        write_path(runner_script, runner_py)
        test_inputs = [shadow + "/" + exe_rel, runner_script] + ([shadow + "/" + runfiles_rel] if runfiles_rel else [])
        run_action(
            display_name = "Test Bazel target · " + label,
            argv = [py, workspace_root() + "/" + runner_script, _json_encode(runner_cfg)],
            inputs = test_inputs,
            outputs = [results_path, log_path],
            cwd = shadow,
            env = {"PATH": "/bin:/usr/bin:/usr/local/bin"},
            sandbox = "off",
            cacheable = False,
            inherit_parent_env = False,
            toolchain_identity = "struo.bazel.test.v1\x00" + label,
            identifier = ctx["label"]["id"] + ":bazel-test",
        )
        res = {
            "label_id": ctx["label"]["id"],
            "bazel_label": label,
            "bazel_rule_kind": rule_kind,
            "execution_mode": "own",
            "action_count": built["action_count"],
            "default_output": results_path,
            "test_results": results_path,
            "test_inventory": inventory_path,
            "logs": [log_path],
            "test_info": {
                "schema": "struo.test_info.v1",
                "target": ctx["label"]["id"],
                "runner": {"type": "bazel_test", "display_name": rule_kind, "metadata": {"bazel_label": label}},
                "outputs": {"results": results_path, "logs": [log_path], "native_results": [], "coverage": []},
                "listing": {"supported": True, "strategy": "normalized_results"},
            },
        }
        for p in providers:
            res[p] = True
        res["struo_test_info"] = True
        return res

    fail(ctx["label"]["id"] + ": unsupported capability `" + capability + "`")
