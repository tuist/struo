# Returns to the latest choice among `causes` that has a version left to try.
# Without causes, that is the latest choice.
def _solver_backjump(frames, bindings, causes):
    for _ in range(len(frames)):
        frame = frames.pop()
        bindings.pop(frame["key"])
        if causes != None:
            if frame["key"] not in causes:
                continue
            frame["causes"].update(causes)
        else:
            frame["unexplained"] = True
        if frame["remaining"]:
            bindings[frame["key"]] = frame["remaining"].pop()
            frames.append(frame)
            return True
        causes = None if frame["unexplained"] else {key: True for key in frame["causes"] if key != frame["key"]}
    return False

def _action_history(ctx, ecosystem, step, variants = []):
    owner = (ctx.get("label") or {}).get("id") or ""
    if not owner:
        return None
    return action_history_key("struo." + ecosystem + ".v1", [owner, step] + variants)

def _artifact_info(artifacts, automatic_publication = False):
    return {"schema": "struo.artifact_info.v2", "artifacts": artifacts, "automatic_publication": automatic_publication}

def _artifact_entry(source, path, kind = "file", mode = 420):
    return {"kind": kind, "source": source, "path": path, "mode": mode, "directory_mode": 493, "owner_id": 0, "group_id": 0, "mtime": 0}

def _action_metadata(package = None, platforms = [], context = []):
    return {"package": package, "platforms": platforms, "context": context}

def _action_platform(scheme, identifier, label = "", usage = "product"):
    return {"scheme": scheme, "id": identifier, "label": label, "usage": usage}

def _action_context(key, value, label = ""):
    return {"key": key, "value": str(value), "label": label}

def _action_package(ecosystem, name, version = "", revision = "", digest = "", origin = ""):
    return {"ecosystem": ecosystem, "name": name, "version": version, "revision": revision, "digest": digest, "origin": origin}

def attr(name, ty, required = False, default = None, docs = "", configurable = True, implemented = True, allowed_values = [], disallowed_values = [], enables_verb = None, enables_provider = None, required_unless = None, enables_capability = None):
    return {
        "name": name,
        "ty": ty,
        "required": required,
        "required_unless": required_unless,
        "default": default,
        "docs": docs,
        "configurable": configurable,
        "implemented": implemented,
        "allowed_values": allowed_values,
        "disallowed_values": disallowed_values,
        "enables_verb": enables_verb or enables_capability,
        "enables_provider": enables_provider,
    }

def dep(name, expected_providers, docs = "", min_count = 0, max_count = None, waits = True, attribute = False, forwards = False, inherits = False, default_verb = None, label_filter = None, host = False, default_capability = None):
    if type(waits) != "bool":
        fail("dep waits must be a bool")
    if type(attribute) != "bool":
        fail("dep attribute must be a bool")
    if type(forwards) != "bool":
        fail("dep forwards must be a bool")
    if type(inherits) != "bool":
        fail("dep inherits must be a bool")
    return {
        "name": name,
        "expected_providers": expected_providers,
        "docs": docs,
        "min_count": min_count,
        "max_count": max_count,
        "waits": waits,
        "attribute": attribute,
        "forwards": forwards,
        "inherits": inherits,
        "host": host,
        "default_verb": default_verb or default_capability,
        "label_filter": label_filter,
    }

def verb(name, output_groups, requires_outputs = []):
    return {
        "name": name,
        "output_groups": output_groups,
        "requires_outputs": requires_outputs,
    }

def capability(name, output_groups, requires_outputs = []):
    return verb(name, output_groups, requires_outputs)

def tool(name, executables = [], expose = []):
    if type(expose) != "list" or any([type(path) != "string" or not path or path.startswith("/") or ".." in path.split("/") for path in expose]):
        fail("tool `" + name + "` expose must list relative subpaths of its install root, such as \"bin\"")
    return {
        "name": name,
        "executables": executables or [name],
        "expose": expose,
    }

def example(slug, name, use_when, path = None, platforms = None, entrypoint = None):
    return {
        "_struo_example": True,
        "slug": slug,
        "name": name,
        "use_when": use_when,
        "path": path or ("examples/" + slug),
        "platforms": platforms or [],
        "entrypoint": entrypoint,
    }

def source_reference(system, symbol, url, use_when, content_digest = None):
    return {
        "_struo_source_reference": True,
        "system": system,
        "symbol": symbol,
        "url": url,
        "use_when": use_when,
        "content_digest": content_digest,
    }

def native_project(target_kind, markers, name = None, target_name = None, docs = "", inputs = [], exclude = [], input_exclude = [], manifests = [], on_match = "descend", max_depth = 16, requires_tools = [], owns_descendants = False, workspace_markers = [], marker_exclude = [], enclosing_on_demand = False, members = [], claimed_by = [], owned_descendant_dirs = [], export_roots = [], primary_json_pointer = "", package_claimed_by = [], export_workspace = False, export_manifest_filter = None, export_filtered_manifests = []):
    return {
        "_struo_native_project": True,
        "target_kind": target_kind,
        "name": name,
        "target_name": target_name,
        "docs": docs,
        "markers": markers,
        "marker_exclude": marker_exclude,
        "primary_json_pointer": primary_json_pointer,
        "inputs": inputs,
        "exclude": exclude,
        "input_exclude": input_exclude,
        "manifests": manifests,
        "export_roots": export_roots,
        "export_workspace": export_workspace,
        "export_manifest_filter": export_manifest_filter,
        "export_filtered_manifests": export_filtered_manifests,
        "on_match": on_match,
        "max_depth": max_depth,
        "requires_tools": requires_tools,
        "owns_descendants": owns_descendants,
        "owned_descendant_dirs": owned_descendant_dirs,
        "workspace_markers": workspace_markers,
        "enclosing_on_demand": enclosing_on_demand,
        "members": members,
        "claimed_by": claimed_by,
        "package_claimed_by": package_claimed_by,
    }

def toolchain_family(name, schema, roots, evidence, producer, components = {}, default_components = [], read = {}, action_env = {}, accepts = None, actions = None, docs = ""):
    return {
        "_struo_toolchain_family": True,
        "name": name,
        "schema": schema,
        "roots": roots,
        "evidence": evidence,
        "read": read,
        "components": components,
        "default_components": default_components,
        "action_env": action_env,
        "accepts": accepts,
        "producer": producer,
        "actions": actions,
        "docs": docs,
    }

def producer_action(argv, env = {}, normalize = False):
    if type(argv) != "list" or not argv or any([type(arg) != "string" for arg in argv]):
        fail("producer_action argv must be a non-empty list of strings")
    if type(env) != "dict" or any([type(key) != "string" or type(value) != "string" for key, value in env.items()]):
        fail("producer_action env must map strings to strings")
    if type(normalize) != "bool":
        fail("producer_action normalize must be a bool")
    return {"argv": argv, "env": env, "normalize": normalize}

# Version managers that put a shim named after each tool on PATH, a symbolic
# link to the manager itself, which picks the real binary from the user's
# environment and configuration. An action runs with neither, so the shim
# fails there; `<manager> which <tool>` names the binary it would run instead.
_VERSION_MANAGERS = ["mise", "rtx"]

# The binary a version-manager shim at `path` runs for `name`, or "" when the
# manager selects none here. A path that is not such a shim comes back as is.
def _version_manager_tool(name, path):
    if not path:
        return ""
    target = host_symlink_target(path)
    if not target or target.split("/")[-1] not in _VERSION_MANAGERS:
        return path
    if not target.startswith("/"):
        target = path.rsplit("/", 1)[0] + "/" + target
    real = host_command([target, "which", name], cwd = workspace_root(), check = False).strip()
    if real.startswith("/") and host_file_exists(real):
        return real
    return ""

def _native_project_generated_dirs():
    return ["_build", "deps", "target", "third_party", "vendor"]

def target_kind(kind = None, docs = "", attrs = [], deps = [], providers = [], verbs = [], examples = [], impl = None, resolver = None, tools = [], source_references = [], accepts_ready_dependencies = False, resolver_metadata_only = False, capabilities = [], lock = None, lock_per_target = False, lock_name_fold = None):
    if lock != None:
        if type(lock) != "string" or not lock or "/" in lock or resolver == None:
            fail("lock must be a directory name, and needs a resolver that proposes its files")
        attrs = attrs + [attr("_lock", "map<string, list<string>>", default = "{}", docs = "Set by `struo lock`: the pins to move and the identity of its registry observations.", configurable = False)]
    if type(lock_per_target) != "bool" or (lock_per_target and lock == None):
        fail("lock_per_target must be a bool, and needs lock")
    if lock_name_fold != None and (not lock or type(lock_name_fold) != "string" or not lock_name_fold or "/" in lock_name_fold):
        fail("lock_name_fold needs lock and a nonempty string of separators without '/'")
    if type(accepts_ready_dependencies) != "bool":
        fail("accepts_ready_dependencies must be a bool")
    if type(resolver_metadata_only) != "bool":
        fail("resolver_metadata_only must be a bool")
    return {
        "_struo_target_kind": True,
        "kind": kind,
        "docs": docs,
        "attrs": attrs,
        "deps": deps,
        "providers": providers,
        "verbs": verbs or capabilities,
        "tools": tools,
        "examples": examples,
        "source_references": source_references,
        "impl": impl,
        "resolver": resolver,
        "resolver_metadata_only": resolver_metadata_only,
        "lock": lock,
        "lock_per_target": lock_per_target,
        "lock_name_fold": lock_name_fold,
        "accepts_ready_dependencies": accepts_ready_dependencies,
    }

def rule(kind = None, docs = "", attrs = [], deps = [], providers = [], verbs = [], examples = [], impl = None, resolver = None, tools = [], source_references = [], accepts_ready_dependencies = False, resolver_metadata_only = False, capabilities = [], lock = None, lock_per_target = False, lock_name_fold = None):
    return target_kind(
        kind = kind,
        docs = docs,
        attrs = attrs,
        deps = deps,
        providers = providers,
        verbs = verbs or capabilities,
        examples = examples,
        impl = impl,
        resolver = resolver,
        resolver_metadata_only = resolver_metadata_only,
        lock = lock,
        lock_per_target = lock_per_target,
        lock_name_fold = lock_name_fold,
        tools = tools,
        source_references = source_references,
        accepts_ready_dependencies = accepts_ready_dependencies,
    )

def _resolver_snapshot_inputs(files, excluded_paths = []):
    excluded = {}
    for path in excluded_paths:
        if path:
            excluded[path[2:] if path.startswith("./") else path] = True
    return {
        path: content
        for path, content in (files or {}).items()
        if not excluded.get(path)
    }

def _ends_with(value, suffix):
    if len(value) < len(suffix):
        return False
    return value[len(value) - len(suffix):] == suffix

def _filter_by_extensions(paths, extensions):
    out = []
    for path in paths:
        for ext in extensions:
            if _ends_with(path, ext):
                out.append(path)
                break
    return out

def _glob_literal(path):
    return "".join(["[" + character + "]" if character in "[]*?" else character for character in path.elems()])

# Paths are relative to the requested directory, even in a larger repository. None means
# Git metadata exists but we cannot tell tracked files from private ones.
def _git_tracked_files(root, ignored_only = False):
    unreadable = None if host_path_exists(root + "/.git") or host_path_exists(workspace_root() + "/.git") else []
    if not host_which_optional("git"):
        return unreadable
    probe = host_command(["git", "rev-parse", "--is-inside-work-tree"], cwd = root, check = False)
    if probe.strip() != "true":
        return unreadable
    if ignored_only:
        listing = host_command(
            ["git", "ls-files", "-z", "--cached", "--ignored", "--exclude-standard", "--", "."],
            cwd = root,
            max_output_bytes = 1 << 26,
        )
        return [path for path in listing.split("\0") if path]
    # --recurse-submodules skips populated worktrees marked inactive in Git.
    paths = []
    pending = [""]
    for _ in range(128):
        if not pending:
            return paths
        level = pending
        pending = []
        for prefix in level:
            listing = host_command(["git", "ls-files", "-z", "--stage", "--", "."], cwd = root + "/" + prefix, max_output_bytes = 1 << 26)
            for entry in listing.split("\0"):
                mode, _, path = entry.partition("\t")
                if mode.startswith("160000 "):
                    if host_path_exists(root + "/" + prefix + path + "/.git"):
                        pending.append(prefix + path + "/")
                elif path:
                    paths.append(prefix + path)
    fail("Git submodule nesting exceeds 128 levels")

def _file_globs(patterns, exclude = [], ignore_symlinks = False):
    expanded = []
    for pattern in patterns:
        expanded.append(pattern)
        if _ends_with(pattern, "/**"):
            expanded.append(pattern + "/*")
    return glob(expanded, exclude = exclude, ignore_symlinks = ignore_symlinks) if ignore_symlinks else glob(expanded, exclude = exclude)

# The inputs a JavaScript task changes in place: files its own outputs name,
# such as a package manifest, and the client `prisma generate` writes again on
# each run. Install trees are never captured as outputs.
def _rewritten_task_inputs(inputs, outputs, negated):
    rewritten = []
    for path in inputs:
        if "/node_modules/" in "/" + path:
            if "/node_modules/.prisma/" in "/" + path:
                rewritten.append(path)
        elif any([glob_matches(pattern, path) for pattern in outputs]) and not any([glob_matches(pattern, path) for pattern in negated]):
            rewritten.append(path)
    return rewritten

def _javascript_stable_inputs(paths):
    out = []
    for path in paths:
        parts = path.replace("\\", "/").split("/")
        if "node_modules" in parts:
            nested = parts[parts.index("node_modules") + 1:]
            name = parts[-1]
            if ".vite" in nested or ".cache" in nested or name in [".modules.yaml", ".package-lock.json", ".yarn-state.yml", ".yarn-integrity"] or name.startswith(".pnpm-workspace-state") and name.endswith(".json"):
                continue
        out.append(path)
    return out

def _package_relative(ctx, path):
    if not path:
        return path
    if path.startswith("../"):
        package = ctx["label"]["package"]
        parts = package.split("/") if package else []
        for part in path.split("/"):
            if part == ".." and parts and parts[-1] != "..":
                parts.pop()
            elif part and part != ".":
                parts.append(part)
        return "/".join(parts)
    if path.startswith("/") or path.startswith("."):
        return path
    package = ctx["label"]["package"]
    if package:
        return package + "/" + path
    return path

def _resolve_host_executable(requested):
    path_like = "/" in requested or "\\" in requested
    resolved = "" if path_like else host_which_optional(requested)
    if resolved or not requested:
        return resolved
    absolute = requested.startswith("/") or (
        len(requested) > 2 and
        requested[1] == ":" and
        (requested[2] == "/" or requested[2] == "\\")
    )
    candidate = requested if absolute else workspace_root() + "/" + requested
    return candidate if host_file_exists(candidate) else ""

def _apple_materialize_native_dep(ctx, dep, state = None):
    return dep

def _android_materialize_native_dep(ctx, dep, state = None):
    return dep

# The package manager a JavaScript workspace declares in its root
# package.json `packageManager` field, else the one whose lockfile is present.
def _javascript_package_manager():
    root = workspace_root() + "/"
    if host_file_exists(root + "package.json"):
        declared = json_decode(host_file_read(root + "package.json")).get("packageManager") or ""
        if declared:
            return declared.split("@")[0]
    for lockfile, manager in [("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("bun.lock", "bun"), ("bun.lockb", "bun")]:
        if host_file_exists(root + lockfile):
            return manager
    return "npm"

# PATH for a JavaScript workspace task run from `cwd`, built from stable parts
# so the action cache key does not change with the caller's shell: the
# `node_modules/.bin` chain up to the workspace root, the directories of
# Node.js and the workspace's package manager, and the system directories.
# Graph loading is not cached as an action, so it passes `host_path` to keep
# the caller's PATH as well.
def _javascript_task_path(node, cwd = ".", host_path = False):
    segments = []
    parts = [part for part in (cwd or ".").split("/") if part and part != "."]
    for index in range(len(parts), -1, -1):
        directory = "/".join(parts[:index])
        segments.append(execution_path((directory + "/" if directory else "") + "node_modules/.bin"))
    for tool in [node, host_which_optional(_javascript_package_manager())]:
        directory = _parent_dir(tool or "")
        if directory and directory not in segments:
            segments.append(directory)
    if host_os() == "windows":
        segments.extend(["C:\\Windows\\System32", "C:\\Windows"])
    else:
        segments.extend(["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"])
    if host_path and host_env("PATH"):
        segments.append(host_env("PATH"))
    return (";" if host_os() == "windows" else ":").join(segments)

# Directories a host C compiler reads to compile and link: its own programs
# and libraries, the C runtime it links, and its system header search path.
# Each is the smallest set of whole directories that covers what the compiler
# reports, for actions that see only declared runtime paths.
def _c_compiler_runtime_dirs(cc):
    dirs = []
    for line in host_cached_command([cc, "-print-search-dirs"], inputs = []).splitlines():
        key, _, value = line.partition(": ")
        if key == "install":
            dirs.append(value)
        elif key == "programs":
            # The program search path can include directories such as
            # /usr/bin; keep only the ones holding the compiler's own passes.
            dirs.extend([
                path
                for path in value.lstrip("=").split(":")
                if path and any([host_file_exists(path.rstrip("/") + "/" + name) for name in ["cc1", "collect2"]])
            ])
    for name in ["crt1.o", "libc.so", "libgcc_s.so"]:
        found = host_cached_command([cc, "-print-file-name=" + name], inputs = []).strip()
        if found.startswith("/"):
            dirs.append(_parent_dir(found))
    searching = False
    for line in host_cached_command([cc, "-xc", "-E", "-v", "/dev/null", "-o", "/dev/null"], inputs = [], merge_stderr = True).splitlines():
        if line.startswith("#include <...>"):
            searching = True
        elif line.startswith("End of search list"):
            searching = False
        elif searching and line.strip().startswith("/"):
            dirs.append(line.strip())
    real = _unique([host_path_canonicalize(path) for path in dirs if path and host_directory_exists(path)])
    return sorted([path + "/" for path in real if not any([other != path and path.startswith(other + "/") for other in real])])

def _parent_dir(path):
    idx = -1
    for i in range(len(path)):
        if path[i] == "/":
            idx = i
    if idx < 0:
        return ""
    return path[:idx]

# Kotlin Multiplatform source sets compiled as kotlinc fragments, the way the
# Kotlin Gradle plugin compiles one platform target. `source_sets` maps a name
# such as `commonMain` to source patterns and `depends_on` mirrors `dependsOn`
# between them. Files in `platform_files` outside every source set form the
# `platform` fragment, which refines every declared source set. Returns the
# sources to compile and the kotlinc flags. Each file gets its own
# -Xfragment-sources flag, which kotlinc merges, so a large module never
# exceeds the per-argument length limit.
def _kotlin_source_set_fragments(label_id, source_sets, depends_on, platform_files, platform, extensions):
    if not source_sets and not depends_on:
        return (platform_files, [])
    names = sorted(source_sets.keys())
    for name in names:
        if name == platform or ":" in name or "," in name or not name:
            fail(label_id + ": source set name `" + name + "` is reserved or contains `:` or `,`; rename it, for example `commonMain`")
    for name, parents in depends_on.items():
        for candidate in [name] + parents:
            if candidate not in source_sets:
                fail(label_id + ": source_set_depends_on names `" + candidate + "`, which is not a key of source_sets; declared source sets: " + ", ".join(names))
    for name in names:
        reached = {}
        pending = list(depends_on.get(name) or [])
        for _ in range(len(names) * len(names) + 1):
            if not pending:
                break
            parent = pending.pop()
            if parent == name:
                fail(label_id + ": source_set_depends_on has a cycle through `" + name + "`; a source set cannot depend on itself")
            if parent not in reached:
                reached[parent] = True
                pending.extend(depends_on.get(parent) or [])
    owner = {}
    fragments = []
    for name in names:
        files = _filter_by_extensions(glob(source_sets[name]), extensions)
        for path in files:
            if path in owner:
                fail(label_id + ": `" + path + "` matches source sets `" + owner[path] + "` and `" + name + "`; each file belongs to one source set")
            owner[path] = name
        fragments.append((name, files))
    fragments.append((platform, [path for path in platform_files if path not in owner]))
    refines = []
    for name in names:
        for parent in sorted(depends_on.get(name) or []):
            refines.append(name + ":" + parent)
        refines.append(platform + ":" + name)
    sources = []
    args = [
        "-Xmulti-platform",
        "-Xfragments=" + ",".join([name for name, _ in fragments]),
        "-Xfragment-refines=" + ",".join(refines),
    ]
    for name, files in fragments:
        sources.extend(files)
        for path in files:
            if "," in path:
                fail(label_id + ": Kotlin source set file `" + path + "` contains `,`, which kotlinc cannot pass in -Xfragment-sources; rename the file")
            args.append("-Xfragment-sources=" + name + ":" + path)
    return (sources, args)

# glob() over `srcs` in the order they are listed, as Bazel orders `srcs`: a
# file or generated path where it appears, and the sorted matches of a
# pattern at the pattern's position.
def _ordered_glob(patterns):
    resolved = glob(patterns)
    found = {path: True for path in resolved}
    ordered = []
    for pattern in patterns:
        ordered.extend([pattern] if pattern in found else glob([pattern]))
    return _unique(ordered + resolved)

def _unique(values):
    seen = {}
    out = []
    for value in values:
        if value not in seen:
            seen[value] = True
            out.append(value)
    return out

# The nodes reachable from `seeds` over `edges`, which maps each node to the
# nodes it points at. `budget` is a one-item list of remaining work shared by a
# resolver's closures, so together they stay bounded.
def _graph_closure(seeds, edges, budget):
    result = {}
    pending = list(seeds)
    for _ in range(max(0, budget[0]) + 1):
        if not pending:
            return result
        budget[0] -= 1
        if budget[0] < 0:
            break
        node = pending.pop()
        if node not in result:
            result[node] = True
            children = edges.get(node) or ()
            before_len = len(pending)
            for child in children:
                if child not in result:
                    pending.append(child)
            budget[0] -= len(children) - (len(pending) - before_len)
            if budget[0] < 0:
                break
    fail("dependency graph closure exhausted its work budget")

# Lowers a resolved dependency graph in parts, each as soon as the producers
# its definitions read have completed, instead of in one continuation after
# every producer of the graph. A part's targets then build while observations
# only other parts read, such as archives of test-only dependencies, are still
# arriving. Each part has `read`, mapping a producer to the output patterns its
# definitions read, `promises` and optional `build_deps` as `defer_graph`
# takes them, and `record`, the state its lowering needs. Parts that read the
# same producers share one continuation, keyed `name(records)` and called with
# `args(records)`, so the graph is lowered once for all of them.
def _defer_graph_parts(parts, implementation, name, args):
    groups = {}
    for part in parts:
        if "group_key" in part:
            key = (0, part["group_key"])
            encoded_read = None
        else:
            encoded_read = _json_encode(part["read"])
            key = (1, encoded_read)
        group = groups.get(key)
        if group == None:
            group = {"read": part["read"], "sort_key": encoded_read, "promises": {}, "build_deps": {}, "records": []}
            groups[key] = group
        group["promises"].update(part["promises"])
        group["build_deps"].update(part.get("build_deps") or {})
        group["records"].append(part["record"])
    ordered = sorted(
        [(group["sort_key"] if group["sort_key"] != None else _json_encode(group["read"]), group) for group in groups.values()],
        key = lambda item: item[0],
    )
    return [
        defer_graph(key = name(group["records"]), after = sorted(group["read"]), read = group["read"], implementation = implementation, promises = group["promises"], build_deps = group["build_deps"], args = args(group["records"]))
        for _, group in ordered
    ]

def _action_source_files(paths):
    return {"_struo_workspace_source_files": paths}

def _utf8_length(text):
    total = 0
    for code in text.codepoints():
        total += 1 if code < 128 else (2 if code < 2048 else (3 if code < 65536 else 4))
    return total

def _transitive_list(value):
    """Items of a provider field that holds a list or a transitive set."""
    if type(value) == "transitive_set":
        return value.to_list()
    return value or []

def _linkopt_group(label_id, linkopts):
    return label_id + "\x00" + "\x00".join(linkopts)

def _linkopt_groups(label_id, own, transitive):
    """Each library's link options once, as a transitive set of groups.

    Options are not deduplicated one by one, because an option and its
    argument, such as `-framework Foo`, must stay together, and a library
    reached along several paths contributes its group once. `transitive`
    holds what `_dep_linkopt_groups` returns for each dependency.
    """
    return transitive_set(direct = [_linkopt_group(label_id, own)] if own else [], transitive = transitive)

def _dep_linkopt_groups(dep, flat):
    """A dependency's link option groups, or its flat `flat` list as one group
    when its target kind does not provide groups."""
    groups = dep.get("transitive_linkopt_groups")
    if groups != None:
        return groups
    if flat:
        return [_linkopt_group(dep.get("label_id") or "", flat)]
    return None

def _linkopts_of_groups(groups):
    out = []
    for group in groups.to_list(order = "topological"):
        out.extend(group.split("\x00")[1:])
    return out

def _collect_transitive_set(deps, key, own):
    return transitive_set(direct = own, transitive = [dep.get(key) for dep in deps])

def _collect_transitive(deps, key, own_values):
    out = []
    for value in own_values:
        out.append(value)
    for dep in deps:
        for value in _transitive_list(dep.get(key)):
            out.append(value)
    return _unique(out)

def _with_android_runtime(provider, deps):
    for key in ["transitive_asset_roots", "transitive_asset_files", "transitive_android_native_libraries"]:
        values = []
        for dep in deps:
            for value in _transitive_list(dep.get(key)):
                if value not in values:
                    values.append(value)
        provider[key] = values
    return provider

def _unique_args(values, option_arity = {}, forwarder = "", forwarded_option_arity = {}):
    seen = {}
    out = []
    consumed_until = 0
    for index in range(len(values)):
        if index < consumed_until:
            continue
        value = values[index]
        group = [value]
        if forwarder and value == forwarder and index + 1 < len(values):
            forwarded_option = values[index + 1]
            group.append(forwarded_option)
            cursor = index + 2
            for _unused in range(forwarded_option_arity.get(forwarded_option) or 0):
                if cursor < len(values) and values[cursor] == forwarder and cursor + 1 < len(values):
                    group.extend([values[cursor], values[cursor + 1]])
                    cursor += 2
                elif cursor < len(values):
                    group.append(values[cursor])
                    cursor += 1
            consumed_until = cursor
        else:
            arity = option_arity.get(value) or 0
            consumed_until = index + 1 + arity
            if consumed_until > len(values):
                consumed_until = len(values)
            group.extend(values[index + 1:consumed_until])
        key = repr(group)
        if key not in seen:
            seen[key] = True
            out.extend(group)
    return out

def _collect_transitive_args(deps, key, own_values):
    out = list(own_values)
    for dep in deps:
        out.extend(_transitive_list(dep.get(key)))
    return out

def _struo_executable_fields(path, runtime_files = [], os = "", architecture = "", variant = "", linkage = "unknown"):
    return {
        "struo_executable": True,
        "executable": {
            "path": path,
            "runtime_files": _unique(runtime_files),
            "os": os,
            "architecture": architecture,
            "variant": variant,
            "linkage": linkage,
        },
    }

def _struo_normalize_architecture(value):
    return {
        "aarch64": "arm64",
        "arm64": "arm64",
        "x86_64": "amd64",
        "amd64": "amd64",
        "x86": "386",
        "i386": "386",
        "i686": "386",
    }.get(value) or value

def _struo_normalize_os(value):
    return {
        "macos": "darwin",
        "win32": "windows",
    }.get(value) or value

# Host binaries and anything linked on the host carry the host C library's
# symbol versions: a build script linked against glibc 2.39 does not load on
# a glibc 2.35 host. Toolchain identities include this so a shared cache
# never hands such outputs to an older host. Hosts that select their C
# library ABI through deployment targets, and hosts without `getconf`,
# report an empty string.
def _struo_host_libc():
    if host_os() != "linux":
        return ""
    getconf = host_which_optional("getconf")
    if not getconf:
        return ""
    return host_command([getconf, "GNU_LIBC_VERSION"], check = False).strip()

def _configuration_tokens(ctx, extra = []):
    configured = (ctx.get("configuration") or {}).get("tokens") or []
    return _unique(extra + configured + ["default"])

def _is_select_value(value):
    return type(value) == type({}) and len(value) == 1 and type(value.get("select")) == type({})

def _is_concat_value(value):
    return type(value) == type({}) and len(value) == 1 and type(value.get("concat")) == type([])

# A `select() + ...` sum: lists join into one list and strings into one
# string, as in Bazel.
def _concat_resolved(parts, label_id, attr_name):
    if parts and all([type(part) == type("") for part in parts]):
        return "".join(parts)
    joined = []
    for part in parts:
        if type(part) != type([]):
            fail(label_id + ": attribute `" + attr_name + "` adds select() to values that are neither all lists nor all strings")
        joined.extend(part)
    return joined

def _resolve_configured_value(value, tokens, label_id, attr_name):
    if _is_concat_value(value):
        return _concat_resolved([_resolve_configured_value(part, tokens, label_id, attr_name) for part in value["concat"]], label_id, attr_name)
    if _is_select_value(value):
        branches = value["select"]
        for token in tokens:
            if token in branches:
                return _resolve_configured_value(branches[token], tokens, label_id, attr_name)
        fail(label_id + ": attribute `" + attr_name + "` uses select() without a branch matching the target configuration or a `default` branch")
    if type(value) == type([]):
        return [_resolve_configured_value(item, tokens, label_id, attr_name) for item in value]
    if type(value) == type({}):
        return {key: _resolve_configured_value(item, tokens, label_id, attr_name) for key, item in value.items()}
    return value

def _configured_attr(ctx, name, default, extra_tokens = []):
    value = ctx["attr"].get(name)
    if value == None:
        return default
    return _resolve_configured_value(
        value,
        _configuration_tokens(ctx, extra_tokens),
        ctx["label"]["id"],
        name,
    )

def _configured_attrs(ctx, extra_tokens = []):
    tokens = _configuration_tokens(ctx, extra_tokens)
    return {
        name: _resolve_configured_value(value, tokens, ctx["label"]["id"], name)
        for name, value in ctx["attr"].items()
    }

def _test_unit_suffix(ctx, unit):
    prefix = ctx["label"]["id"] + "::"
    if not unit.startswith(prefix):
        fail("test unit `" + unit + "` does not belong to target `" + ctx["label"]["id"] + "`")
    return unit[len(prefix):]

def _test_output_dir(ctx):
    batch_id = (ctx.get("test") or {}).get("batch_id")
    if batch_id:
        return ctx["build_dir"] + "/test/batches/" + batch_id
    return ctx["build_dir"] + "/test"

def _suite_info(ctx, suite, files, command):
    target = ctx["label"]["id"]
    test_dir = _test_output_dir(ctx)
    return {
        "label_id": target, "target_kind": suite + "_test", "affected_inputs": files,
        "test_info": {
            "schema": "struo.test_info.v1", "target": target,
            "runner": {"type": suite, "display_name": suite, "metadata": {"unit": "suite"}},
            "command": command,
            "outputs": {"results": test_dir + "/test_results.json", "logs": [test_dir + "/" + suite + ".log"], "native_results": [], "coverage": []},
            "listing": {"supported": False, "strategy": "unsupported"},
            "filtering": {"case_filtering": "unsupported"},
            "sharding": {"supported": False, "granularity": "target"},
            "retries": {"supported": False, "default_attempts": 1},
            "execution": {"cacheable": True, "run_from_workspace_root": True},
            "labels": [], "metadata": {},
        },
    }

def _basename(path):
    normalized = path.replace("\\", "/")
    parts = normalized.split("/")
    return parts[len(parts) - 1]

def _native_library_key(library):
    return (library.get("abi") or "") + "\x00" + (library.get("path") or "")

def _unique_native_libraries(libraries):
    seen = {}
    out = []
    for library in libraries:
        abi = library.get("abi") or ""
        path = library.get("path") or ""
        if not abi or not path:
            continue
        key = _native_library_key(library)
        if key not in seen:
            seen[key] = True
            out.append({"abi": abi, "path": path})
    return out

def _shell_quote(value):
    if not value:
        return "''"
    return "'" + value.replace("'", "'\"'\"'") + "'"

def _powershell_quote(value):
    return "'" + value.replace("'", "''") + "'"

def _json_string(value):
    out = ["\""]
    for ch in value.elems():
        if ch == "\"":
            out.append("\\\"")
        elif ch == "\\":
            out.append("\\\\")
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\r":
            out.append("\\r")
        elif ch == "\t":
            out.append("\\t")
        elif ord(ch) < 32:
            out.append("\\u00" + "0123456789abcdef"[ord(ch) // 16] + "0123456789abcdef"[ord(ch) % 16])
        else:
            out.append(ch)
    out.append("\"")
    return "".join(out)

def _nearest_names(name, candidates, limit = 5):
    def distance(left, right):
        previous = list(range(len(right) + 1))
        for i, a in enumerate(left.elems()):
            current = [i + 1]
            for j, b in enumerate(right.elems()):
                current.append(min(previous[j + 1] + 1, current[j] + 1, previous[j] + (0 if a == b else 1)))
            previous = current
        return previous[-1]

    ranked = sorted([(distance(name.lower(), candidate.lower()), candidate) for candidate in _unique(candidates)])
    return [candidate for _, candidate in ranked[:limit]]

def _diagnostic_fail(code, attribute, message, repair, target = None):
    payload = {"code": code, "message": message, "attribute": attribute, "repairs": [repair] if type(repair) == "string" else repair}
    if target != None:
        payload["target"] = target
    fail("struo.diagnostic.v1 " + _json_encode(payload))

def _native_entry_point_matches(relative, pattern):
    segments = relative.split("/")
    expected = pattern.split("/")
    if len(segments) != len(expected):
        return False
    for index in range(len(segments)):
        part = expected[index]
        if part.startswith("*"):
            if not _ends_with(segments[index], part[1:]):
                return False
        elif segments[index] != part:
            return False
    return True

def native_entry_point(ctx, kind, attribute, preferences):
    # Each preference is a pattern, or a list of equally preferred patterns,
    # relative to the package. The entry point is the top-level file or
    # directory a pattern matched.
    package = ctx["label"]["package"]
    prefix = package + "/" if package else ""
    for preference in preferences:
        patterns = preference if type(preference) == "list" else [preference]
        entries = []
        for path in glob(patterns):
            if not path.startswith(prefix):
                continue
            relative = path[len(prefix):]
            if not any([_native_entry_point_matches(relative, pattern) for pattern in patterns]):
                continue
            entry = relative.split("/")[0]
            if entry not in entries:
                entries.append(entry)
        if len(entries) == 1:
            return prefix + entries[0]
        if len(entries) > 1:
            entries = sorted(entries)
            _diagnostic_fail(
                "native_entry_point_ambiguous",
                attribute,
                ctx["label"]["id"] + ": " + str(len(entries)) + " entry points match " + ", ".join(["`" + pattern + "`" for pattern in patterns]) + ": " + ", ".join(entries) + ". Set `" + attribute + "` to choose one.",
                [
                    "Declare the target in `struo.star`" + (", in the function of directory(\"" + ctx["label"]["package"] + "\", ...)," if ctx["label"]["package"] else "") + " to use `" + entry + "`:\n\n" + kind + "(\n    name = \"" + ctx["label"]["name"] + "\",\n    " + attribute + " = \"" + entry + "\",\n)"
                    for entry in entries
                ],
            )
    return None

_DEPENDENCY_INVENTORY_ATTRS = [
    attr("_dependency_inventory", "map<string,string>", docs = "Resolver-owned selected-package identity and inventory coverage.", configurable = False),
    attr("_dependency_inventories", "list<map<string,string>>", docs = "Resolver-owned selected-package identities for a target that consumes multiple packages.", configurable = False),
]

def _dependency_inventory_url(source):
    source = source.partition("?")[0].partition("#")[0]
    scheme, separator, rest = source.partition("://")
    if separator:
        authority, slash, path = rest.partition("/")
        return scheme + separator + authority.split("@")[-1] + slash + path
    return source

def _dependency_inventory_record(ctx, family, namespace = "", name = "", version = "", source = "", revision = "", osv_ecosystem = "", complete = True):
    record = {
        "resolver_id": content_sha256(family + "\n" + ctx["label"]["id"]),
        "resolver_family": family,
    }
    if not complete:
        record["complete"] = "false"
    if name:
        record.update({
            "namespace": namespace, "name": name, "version": version,
            "source_id": content_sha256(namespace + ".source.v1\n" + source) if source else "",
            "revision": revision,
        })
        if osv_ecosystem and version:
            record.update({"osv_ecosystem": osv_ecosystem, "osv_name": name, "osv_version": version})
    return record

def _dependency_inventory_partial(ctx, family):
    return {"attrs": {"_dependency_inventory": _dependency_inventory_record(ctx, family, complete = False)}}

def _dependency_inventory_license(record, declaration, provenance):
    if type(declaration) == "string" and declaration.strip():
        record.update({"license_declaration": declaration, "license_provenance": provenance})
    return record

# The programs that the targets in the `tools` role provide, by name. `wanted`
# holds every name this target runs, so a tool it has no use for is a mistake
# instead of a silent fallback to the one on this computer.
def _declared_tools(ctx, wanted):
    tools = {}
    for dep in (ctx.get("deps_by_role") or {}).get("tools") or []:
        provided = dep.get("tool_executables") or {}
        used = [name for name in provided if name in wanted]
        if not used:
            _diagnostic_fail("unused_tool", "tools", "`" + dep["label_id"] + "` provides " + (", ".join(["`" + name + "`" for name in provided]) or "no programs") + ", but " + ctx["label"]["id"] + " runs " + ", ".join(["`" + name + "`" for name in wanted]), "Remove it from tools, or set the executables of `" + dep["label_id"] + "` to a program this target runs.")
        for name in used:
            tools[name] = {"path": provided[name], "root": dep["artifact_root"]}
    return tools

def _tools_attr():
    return attr("tools", "list<string>", default = "[]", docs = "Targets that provide the programs this target runs, such as a `github_release` or `http_release`. A program that none provides comes from this computer.", configurable = False)

def _tools_dep():
    return dep("tools", ["artifact"], "Targets named in `tools`.", attribute = True, host = True)

def _artifact_tool_inputs(ctx, bindings, env, helpers = []):
    if not bindings:
        return []
    env["STRUO_TOOL_SANDBOX_V4"] = json_encode({path: "" for path in helpers})
    env["PATH"] = "/nonexistent"
    by_label = {dep["label_id"]: dep.get("artifact_root") for dep in ctx["deps_by_role"].get("artifact_tools", [])}
    roots = []
    alphabet = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_"
    for key, label in bindings.items():
        if not key or key[0] not in alphabet or any([ch not in alphabet + "0123456789" for ch in key.elems()]) or key == "PATH" or key in env:
            fail(ctx["label"]["id"] + ": artifact tool binding cannot set `" + key + "`; use a new environment variable name")
        root = by_label.get(label)
        if not root:
            fail(ctx["label"]["id"] + ": tool `" + label + "` did not provide an artifact_root; use a workspace-relative target ID")
        env[key] = execution_path(root)
        roots.append(root)
    return _unique(roots)

def _json_encode(value):
    return json_encode(value)

def _run_result_json(target_id):
    return "{\"schema\":\"struo.run_result.v1\",\"target\":" + _json_string(target_id) + ",\"exit_code\":0}\n"

def _portable_test_configuration(ctx, tool_attributes, tool_identity, env):
    return {
        "attributes": {key: value for key, value in ctx["attr"].items() if key not in tool_attributes},
        "sources": ctx["srcs"],
        "tools": tool_identity,
        "environment": env,
    }
