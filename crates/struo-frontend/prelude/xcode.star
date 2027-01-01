# Xcode native integration reader.
#
# The `xcode_workspace` target kind is a graph resolver: it reads an Xcode
# project (`project.pbxproj`), flattens its layered build settings (project,
# target, and `.xcconfig` includes), resolves file references (both classic
# `PBXBuildFile` lists and Xcode 16+ file-system synchronized groups), and
# lowers every `PBXNativeTarget` into the existing Apple target kinds:
#
#   application        -> apple_application
#   framework / static -> apple_library (with framework output)
#   static library     -> apple_library
#   unit-test bundle   -> apple_test_bundle (with the host application wired)
#
# The pbxproj is an OpenStep (NeXTSTEP) plist, which `plist_decode` reads on
# any host. The resolver walks its object graph the same way Cargo walks
# `cargo metadata`.
# Schemes (`.xcscheme`) are read to discover which targets are testable so the
# host application is wired for test bundles that declare a test host.

# ---------------------------------------------------------------------------
# Paths and pbxproj reading
# ---------------------------------------------------------------------------

def _xcode_workspace_root():
    root = workspace_root()
    return root + "/" if root else ""

def _xcode_abs(path):
    if not path:
        return path
    if path.startswith("/"):
        return path
    return _xcode_workspace_root() + path

def _xcode_project_path(ctx):
    configured = ctx["attr"].get("project")
    if configured:
        package = ctx["label"]["package"]
        return _xcode_join(package, configured) if package else configured
    # A top-level workspace decides which projects Xcode opens together, so it
    # wins over the projects beside it. `glob` returns workspace-relative paths,
    # which is the coordinate system the resolver reads project files in.
    path = native_entry_point(ctx, "xcode_workspace", "project", [
        "*.xcworkspace/contents.xcworkspacedata",
        ["*.xcodeproj/project.pbxproj", "*.xcodeproj/project.xcproj"],
    ])
    if not path:
        fail(ctx["label"]["id"] + ": no `project` attribute was set and no `*.xcworkspace`, `*.xcodeproj/project.pbxproj`, or `*.xcodeproj/project.xcproj` was found in the package")
    return path

def _xcode_is_workspace(path):
    return _ends_with(path, ".xcworkspace") or _ends_with(path, "/contents.xcworkspacedata")

def _xcode_workspace_data_path(workspace_path):
    if _ends_with(workspace_path, "/contents.xcworkspacedata"):
        return workspace_path
    return workspace_path + "/contents.xcworkspacedata"

def _xcode_workspace_dir(workspace_path):
    # The workspace directory is the parent of the `.xcworkspace` bundle. Project
    # references inside `contents.xcworkspacedata` are resolved relative to it.
    if _ends_with(workspace_path, "/contents.xcworkspacedata"):
        return _parent_dir(_parent_dir(workspace_path))
    return _parent_dir(workspace_path)

def _xcode_workspace_location(line):
    # A `location = "group:relative/path"` attribute. Return the reference kind
    # ("group", "container", ...) and the path, or None for other attributes.
    marker = "location"
    start = line.find(marker)
    if start < 0:
        return None
    rest = line[start + len(marker):].lstrip()
    if not rest.startswith("="):
        return None
    rest = rest[1:].lstrip()
    if not rest.startswith('"') and not rest.startswith("'"):
        return None
    quote = rest[0]
    rest = rest[1:]
    end = rest.find(quote)
    if end < 0:
        return None
    value = rest[:end]
    colon = value.find(":")
    if colon < 0:
        return ("group", value)
    return (value[:colon], value[colon + 1:])

def _xcode_parse_workspace_data(raw, workspace_dir):
    # Resolve the nested `<Group>`/`<FileRef>` tree in `contents.xcworkspacedata`
    # into `.xcodeproj` paths relative to the workspace directory. Each group
    # contributes one path segment; a file reference joins its own location onto
    # the enclosing groups' segments.
    stack = []
    pending = None
    projects = []
    for line in raw.split("\n"):
        stripped = line.strip()
        # A group or file reference opens a scope whose `location` attribute may
        # sit on the same line as the tag or on a following line.
        if stripped.startswith("<Group"):
            pending = "group"
        elif stripped.startswith("<FileRef"):
            pending = "fileref"
        if pending != None:
            parsed = _xcode_workspace_location(stripped)
            if parsed != None:
                kind, value = parsed
                if kind == "container":
                    base = value
                else:
                    base = value
                    for segment in reversed(stack):
                        base = _xcode_join(segment, base)
                if pending == "group":
                    stack.append(value)
                elif _ends_with(base, ".xcodeproj"):
                    projects.append(_xcode_join(workspace_dir, base) if workspace_dir else base)
                pending = None
        if stripped.find("</Group>") >= 0 and stack:
            stack.pop()
    return projects

def _xcode_workspace_projects(ctx, workspace_path):
    # Enumerate every `.xcodeproj` a workspace references. The workspace index
    # itself can be generated (some projects produce `contents.xcworkspacedata`
    # during setup), so a missing index yields no projects rather than failing.
    workspace_dir = _xcode_workspace_dir(workspace_path)
    data_path = _xcode_workspace_data_path(workspace_path)
    if not host_file_exists(_xcode_abs(data_path)):
        return []
    raw = host_file_read(_xcode_abs(data_path))
    return _xcode_parse_workspace_data(raw, workspace_dir)

def _xcode_project_dir(project_path):
    # The project directory (`SOURCE_ROOT`) is the parent of the `.xcodeproj`
    # bundle, relative to the package. `project_path` is either the bundle path
    # (`App.xcodeproj`) or the manifest path (`App.xcodeproj/project.pbxproj`);
    # normalize both to the bundle's parent directory.
    if _ends_with(project_path, "/project.pbxproj") or _ends_with(project_path, "/project.xcproj"):
        return _parent_dir(_parent_dir(project_path))
    return _parent_dir(project_path)

def _xcode_pbxproj_path(project_path):
    # `project_path` is either the `.xcodeproj` bundle or its `project.pbxproj`
    # or `project.xcproj`. Returns whichever manifest exists so an existence
    # check on the return value tells the caller the project is present.
    if _ends_with(project_path, "/project.pbxproj") or _ends_with(project_path, "/project.xcproj"):
        return project_path
    xcproj_path = project_path + "/project.xcproj"
    if host_file_exists(_xcode_abs(xcproj_path)):
        return xcproj_path
    return project_path + "/project.pbxproj"

def _xcode_pbxproj_source(path):
    return host_file_read(path)

def _xcode_read_pbxproj(ctx, project_path):
    bundle = project_path
    if _ends_with(bundle, "/project.pbxproj") or _ends_with(bundle, "/project.xcproj"):
        bundle = _parent_dir(bundle)
    xcproj_path = bundle + "/project.xcproj"
    if host_file_exists(_xcode_abs(xcproj_path)):
        return _xcode_read_xcproj(ctx, xcproj_path)
    raw = _xcode_pbxproj_source(_xcode_abs(bundle + "/project.pbxproj"))
    # Xcode writes the OpenStep format. Like Xcode, also accept the XML that
    # older generators wrote and JSON.
    if raw.lstrip().startswith("<"):
        return plist_decode(raw, format = "xml")
    decoded = json_decode(raw, capture_errors = True) if raw.lstrip().startswith("{") else {"error": True}
    return plist_decode(raw, format = "openstep") if decoded["error"] != None else decoded["value"]

# ---------------------------------------------------------------------------
# New Xcode 27.2 `project.xcproj` (JSON) reader
# ---------------------------------------------------------------------------
#
# Xcode 27.2 introduced a JSON-based project format. `project.xcodeproj`
# holds a `project.xcproj` (or classic `project.pbxproj`, or both during a
# migration). The JSON shape is intentionally flatter than the OpenStep
# pbxproj: files reference their target and build phase by name, per-target
# build settings live in a single dict with `KEY[config=Debug]` suffixes,
# and target dependencies use bare target names instead of UUIDs.
#
# The rest of this file already knows how to walk a classic UUID-keyed
# object graph, so the reader normalizes the new format into the same
# `{"objects": {...}, "rootObject": "..."}` shape rather than teaching every
# downstream consumer a second schema.

def _xcode_read_xcproj(ctx, xcproj_path):
    raw = host_file_read(_xcode_abs(xcproj_path))
    text = _xcode_strip_trailing_commas(raw)
    doc = json_decode(text)
    return _xcode_xcproj_to_pbxproj(doc, _xcode_project_dir(xcproj_path))

def _xcode_strip_trailing_commas(text):
    # `project.xcproj` uses relaxed JSON that permits a trailing comma before
    # `}` or `]`. Starlark's `json_decode` is strict, so scrub those out first.
    # Skips commas that occur inside string literals so a legitimate `, "..."`
    # is left untouched.
    out = []
    i = 0
    n = len(text)
    for _ in range(n + 1):
        if i >= n:
            break
        ch = text[i]
        if ch == "\"":
            # Copy the whole string literal without inspecting its contents.
            out.append(ch)
            i += 1
            for _2 in range(n - i + 1):
                if i >= n:
                    break
                c = text[i]
                out.append(c)
                i += 1
                if c == "\\" and i < n:
                    out.append(text[i])
                    i += 1
                elif c == "\"":
                    break
        elif ch == ",":
            # Peek past whitespace for a closing bracket. If present, drop
            # this comma; otherwise keep it.
            j = i + 1
            for _3 in range(n - j + 1):
                if j >= n:
                    break
                pc = text[j]
                if pc == " " or pc == "\t" or pc == "\n" or pc == "\r":
                    j += 1
                    continue
                break
            if j < n and (text[j] == "}" or text[j] == "]"):
                i += 1
            else:
                out.append(ch)
                i += 1
        else:
            out.append(ch)
            i += 1
    return "".join(out)

_XCODE_XCPROJ_PRODUCT_TYPE_MAP = {
    "application": "com.apple.product-type.application",
    "application.messages": "com.apple.product-type.application.messages",
    "application.on-demand-install-capable": "com.apple.product-type.application.on-demand-install-capable",
    "application.watchapp": "com.apple.product-type.application.watchapp",
    "application.watchapp2": "com.apple.product-type.application.watchapp2",
    "application.watchapp2-container": "com.apple.product-type.application.watchapp2-container",
    "app-extension": "com.apple.product-type.app-extension",
    "app-extension.intents-service": "com.apple.product-type.app-extension.intents-service",
    "app-extension.messages": "com.apple.product-type.app-extension.messages",
    "app-extension.messages-sticker-pack": "com.apple.product-type.app-extension.messages-sticker-pack",
    "bundle": "com.apple.product-type.bundle",
    "bundle.ocunit-test": "com.apple.product-type.bundle.ocunit-test",
    "bundle.ui-testing": "com.apple.product-type.bundle.ui-testing",
    "bundle.unit-test": "com.apple.product-type.bundle.unit-test",
    "driver-extension": "com.apple.product-type.driver-extension",
    "extensionkit-extension": "com.apple.product-type.extensionkit-extension",
    "framework": "com.apple.product-type.framework",
    "framework.static": "com.apple.product-type.framework.static",
    "instruments-package": "com.apple.product-type.instruments-package",
    "library.dynamic": "com.apple.product-type.library.dynamic",
    "library.static": "com.apple.product-type.library.static",
    "metal-library": "com.apple.product-type.metal-library",
    "system-extension": "com.apple.product-type.system-extension",
    "tool": "com.apple.product-type.tool",
    "tv-app-extension": "com.apple.product-type.tv-app-extension",
    "watchkit-extension": "com.apple.product-type.watchkit-extension",
    "watchkit2-extension": "com.apple.product-type.watchkit2-extension",
    "xcode-extension": "com.apple.product-type.xcode-extension",
    "xpc-service": "com.apple.product-type.xpc-service",
}

def _xcode_xcproj_product_type(short):
    if not short:
        return ""
    mapped = _XCODE_XCPROJ_PRODUCT_TYPE_MAP.get(short)
    if mapped:
        return mapped
    if short.startswith("com.apple.product-type."):
        return short
    return "com.apple.product-type." + short

def _xcode_xcproj_new_id(state, hint):
    state["next"] += 1
    # Ids are only used as dictionary keys, so an opaque counter is enough.
    # The hint is preserved verbatim to keep failure traces readable.
    return "XPROJ_" + hint + "_" + str(state["next"])

def _xcode_xcproj_source_tree_and_path(raw_path):
    if not raw_path:
        return ("<group>", "")
    if raw_path.startswith("<PRODUCTS>/"):
        return ("BUILT_PRODUCTS_DIR", raw_path[len("<PRODUCTS>/"):])
    if raw_path == "<PRODUCTS>":
        return ("BUILT_PRODUCTS_DIR", "")
    if raw_path.startswith("<SDK>/"):
        return ("SDKROOT", raw_path[len("<SDK>/"):])
    if raw_path == "<SDK>":
        return ("SDKROOT", "")
    if raw_path.startswith("<DEVELOPER>/"):
        return ("DEVELOPER_DIR", raw_path[len("<DEVELOPER>/"):])
    if raw_path == "<DEVELOPER>":
        return ("DEVELOPER_DIR", "")
    if raw_path.startswith("<PROJECT>/"):
        return ("SOURCE_ROOT", raw_path[len("<PROJECT>/"):])
    if raw_path == "<PROJECT>":
        return ("SOURCE_ROOT", "")
    if raw_path.startswith("<ABS>/"):
        return ("<absolute>", "/" + raw_path[len("<ABS>/"):])
    if raw_path.startswith("/"):
        return ("<absolute>", raw_path)
    return ("<group>", raw_path)

def _xcode_xcproj_split_setting_key(key):
    # Returns (base_key_with_other_conditions, config_name_or_empty).
    # `KEY[config=Debug]` -> (`KEY`, `Debug`)
    # `KEY[config=Debug][sdk=iphoneos*]` -> (`KEY[sdk=iphoneos*]`, `Debug`)
    # `KEY[sdk=iphoneos*]` -> (`KEY[sdk=iphoneos*]`, ``)
    marker = "[config="
    idx = key.find(marker)
    if idx < 0:
        return (key, "")
    end = key.find("]", idx + len(marker))
    if end < 0:
        return (key, "")
    config = key[idx + len(marker):end]
    return (key[:idx] + key[end + 1:], config)

def _xcode_xcproj_split_settings_by_config(flat, configurations):
    per_config = {}
    for name in configurations:
        per_config[name] = {}
    if not flat:
        return per_config
    for key in flat.keys():
        if key.split("[", 1)[0].strip() in _XCODE_ORDERED_SETTINGS:
            for name in configurations:
                per_config[name][key] = flat[key]
            continue
        base, cfg = _xcode_xcproj_split_setting_key(key)
        if cfg:
            bucket = per_config.get(cfg)
            if bucket != None:
                bucket[base] = flat[key]
        else:
            for name in configurations:
                per_config[name][base] = flat[key]
    return per_config

def _xcode_xcproj_file_type_hint(entry):
    if entry.get("type"):
        return entry.get("type")
    path = entry.get("path") or entry.get("name") or ""
    lower = path.lower()
    guesses = [
        (".framework", "wrapper.framework"),
        (".app", "wrapper.application"),
        (".appex", "wrapper.app-extension"),
        (".xctest", "wrapper.cfbundle"),
        (".bundle", "wrapper.cfbundle"),
        (".a", "archive.ar"),
        (".dylib", "compiled.mach-o.dylib"),
        (".tbd", "sourcecode.text-based-dylib-definition"),
        (".swift", "sourcecode.swift"),
        (".m", "sourcecode.c.objc"),
        (".mm", "sourcecode.cpp.objcpp"),
        (".c", "sourcecode.c.c"),
        (".cc", "sourcecode.cpp.cpp"),
        (".cpp", "sourcecode.cpp.cpp"),
        (".h", "sourcecode.c.h"),
        (".hpp", "sourcecode.cpp.h"),
        (".plist", "text.plist.xml"),
        (".entitlements", "text.plist.entitlements"),
        (".xcconfig", "text.xcconfig"),
        (".storyboard", "file.storyboard"),
        (".xib", "file.xib"),
        (".xcassets", "folder.assetcatalog"),
        (".xcdatamodeld", "wrapper.xcdatamodel"),
        (".json", "text.json"),
    ]
    for suffix, kind in guesses:
        if lower.endswith(suffix):
            return kind
    return ""

def _xcode_xcproj_detect_local_packages(project, project_dir):
    # Bare `{path}` entries (no kind, children, or target-membership) at the
    # top level of `files` are candidate local Swift package references. Xcode
    # itself distinguishes them by finding a `Package.swift` at the referenced
    # directory. Return the list of relative paths that pass that check.
    local_paths = []
    for entry in project.get("files") or []:
        if type(entry) != "dict":
            continue
        if entry.get("kind") or entry.get("children") or entry.get("target-membership"):
            continue
        path = entry.get("path") or ""
        if not path or "." in _basename(path):
            continue
        candidate = _xcode_join(project_dir, path) if project_dir else path
        manifest = _xcode_abs(candidate + "/Package.swift")
        if host_file_exists(manifest):
            local_paths.append(path)
    return local_paths

def _xcode_xcproj_emit_file_tree(project, state):
    # Walks the project's `files` list and materializes PBXGroup /
    # PBXFileSystemSynchronizedRootGroup / PBXFileReference objects while
    # collecting the auxiliary maps the downstream code needs. Returns a dict
    # with:
    #   objects: partial isa map (later merged into the full objects dict)
    #   top_children: ordered ids for the synthesized mainGroup
    #   memberships: {target_name: {phase_name: [file_id, ...]}}
    #   synced_owners: {target_name: [group_id, ...]}
    #   exception_sets: [(exception_id, target_name, group_id)]
    #   file_id_by_ref: {"<PRODUCTS>/Foo.app": id, "id:XX": id, ...}
    #   package_paths: [(file_id, path)] for local swift packages (kind == None files whose paths look like Package.swift roots)
    objects = {}
    top_children = []
    memberships = {}
    synced_owners = {}
    exception_sets = []
    file_id_by_ref = {}

    entries = project.get("files") or []
    for entry in entries:
        child_id = _xcode_xcproj_emit_file_node(entry, objects, state, memberships, synced_owners, exception_sets, file_id_by_ref)
        if child_id:
            top_children.append(child_id)

    group_paths = {}
    files = {}
    headers = []
    seen = {}
    for child_id in top_children:
        _xcode_walk_group(objects, child_id, "", "", files, group_paths, headers, seen)
    anchors = {}
    for group_id, group_path in group_paths.items():
        if objects[group_id].get("isa") in ["PBXGroup", "PBXFileSystemSynchronizedRootGroup"]:
            anchors.setdefault(_xcode_normalize_path(group_path), group_id)
            anchors["id:" + group_id] = group_id

    return {
        "objects": objects,
        "top_children": top_children,
        "memberships": memberships,
        "synced_owners": synced_owners,
        "exception_sets": exception_sets,
        "file_id_by_ref": file_id_by_ref,
        "anchors": anchors,
    }

def _xcode_xcproj_record_membership(memberships, entry_id, target_memberships):
    for membership in target_memberships or []:
        ref = ""
        settings = None
        if type(membership) == "string":
            ref = membership
        elif type(membership) == "dict":
            ref = membership.get("build-phase") or ""
            role = membership.get("header-role") or ""
            if role:
                attribute = "Public" if role == "public" else ("Private" if role == "private" else "")
                if attribute:
                    settings = {"ATTRIBUTES": [attribute]}
        if not ref:
            continue
        slash = ref.rfind("/")
        if slash < 0:
            continue
        target_name = ref[:slash]
        phase_name = ref[slash + 1:]
        by_phase = memberships.setdefault(target_name, {})
        entries = by_phase.setdefault(phase_name, [])
        entries.append({"id": entry_id, "settings": settings})

def _xcode_xcproj_emit_file_node(entry, objects, state, memberships, synced_owners, exception_sets, file_id_by_ref):
    if type(entry) != "dict":
        return None
    kind = entry.get("kind") or ""
    name = entry.get("name") or ""
    path = entry.get("path") or ""
    if kind == "group":
        # Classic PBXGroup.
        group_id = entry.get("id") or _xcode_xcproj_new_id(state, "GRP_" + (name or path or "grp"))
        source_tree, resolved_path = _xcode_xcproj_source_tree_and_path(path)
        node = {"isa": "PBXGroup", "sourceTree": source_tree, "children": []}
        if name:
            node["name"] = name
        if resolved_path:
            node["path"] = resolved_path
        objects[group_id] = node
        # Attach members: children may be file entries OR nested groups.
        children_ids = []
        for child in entry.get("children") or []:
            child_id = _xcode_xcproj_emit_file_node(child, objects, state, memberships, synced_owners, exception_sets, file_id_by_ref)
            if child_id:
                children_ids.append(child_id)
        node["children"] = children_ids
        return group_id
    if kind == "folder":
        # File-system synchronized root group (Xcode 16+).
        group_id = entry.get("id") or _xcode_xcproj_new_id(state, "SYNCED_" + (name or path or "grp"))
        source_tree, resolved_path = _xcode_xcproj_source_tree_and_path(path)
        node = {"isa": "PBXFileSystemSynchronizedRootGroup", "sourceTree": source_tree}
        if name:
            node["name"] = name
        if resolved_path:
            node["path"] = resolved_path
        # target-membership on a synced folder marks which targets own it.
        for owner_name in entry.get("target-membership") or []:
            synced_owners.setdefault(owner_name, []).append(group_id)
        # Emit one exception set per membership-exception entry. Exceptions
        # for the owning target are treated as exclusions by the consumer;
        # exceptions for non-owning targets are treated as additive
        # inclusions.
        exception_ids = []
        for exc in entry.get("membership-exceptions") or []:
            target_name = exc.get("target") or ""
            if not target_name:
                continue
            paths = list(exc.get("exclusions") or []) + list(exc.get("inclusions") or [])
            exception_id = _xcode_xcproj_new_id(state, "EXC_" + target_name)
            objects[exception_id] = {
                "isa": "PBXFileSystemSynchronizedBuildFileExceptionSet",
                "target": target_name,  # a target-name reference; resolved after targets exist.
                "membershipExceptions": paths,
            }
            exception_ids.append(exception_id)
            exception_sets.append((exception_id, target_name, group_id))
        if exception_ids:
            node["exceptions"] = exception_ids
        objects[group_id] = node
        return group_id
    # Leaf file reference. The entry may declare an explicit id (used by
    # targets' `product` back-reference), a type hint, or a variant group
    # via nested children.
    if entry.get("children"):
        # Variant group (localizations) or version group. `kind` is absent in
        # the samples we have; distinguish by suffix.
        looks_like_version = _ends_with(path, ".xcdatamodeld") or _ends_with(name, ".xcdatamodeld")
        if looks_like_version:
            group_id = _xcode_xcproj_new_id(state, "VG_" + (name or path or "vg"))
            source_tree, resolved_path = _xcode_xcproj_source_tree_and_path(path)
            node = {"isa": "XCVersionGroup", "sourceTree": source_tree, "versionGroupType": "wrapper.xcdatamodel"}
            if name:
                node["name"] = name
            if resolved_path:
                node["path"] = resolved_path
            children_ids = []
            for child in entry.get("children") or []:
                child_id = _xcode_xcproj_emit_file_node(child, objects, state, memberships, synced_owners, exception_sets, file_id_by_ref)
                if child_id:
                    children_ids.append(child_id)
            node["children"] = children_ids
            objects[group_id] = node
            _xcode_xcproj_record_membership(memberships, group_id, entry.get("target-membership"))
            return group_id
        # Variant group (typical: localizations).
        group_id = _xcode_xcproj_new_id(state, "VAR_" + (name or path or "var"))
        source_tree, resolved_path = _xcode_xcproj_source_tree_and_path(path)
        node = {"isa": "PBXVariantGroup", "sourceTree": source_tree, "children": []}
        if name:
            node["name"] = name
        if resolved_path:
            node["path"] = resolved_path
        children_ids = []
        for child in entry.get("children") or []:
            child_id = _xcode_xcproj_emit_file_node(child, objects, state, memberships, synced_owners, exception_sets, file_id_by_ref)
            if child_id:
                children_ids.append(child_id)
        node["children"] = children_ids
        objects[group_id] = node
        _xcode_xcproj_record_membership(memberships, group_id, entry.get("target-membership"))
        return group_id
    file_id = entry.get("id") or _xcode_xcproj_new_id(state, "FR_" + (name or path or "file"))
    source_tree, resolved_path = _xcode_xcproj_source_tree_and_path(path)
    node = {"isa": "PBXFileReference", "sourceTree": source_tree}
    if name:
        node["name"] = name
    if resolved_path:
        node["path"] = resolved_path
    type_hint = _xcode_xcproj_file_type_hint(entry)
    if type_hint:
        node["lastKnownFileType"] = type_hint
    objects[file_id] = node
    _xcode_xcproj_record_membership(memberships, file_id, entry.get("target-membership"))
    if path:
        file_id_by_ref[path] = file_id
    if entry.get("id"):
        file_id_by_ref["id:" + entry.get("id")] = file_id
    return file_id

def _xcode_xcproj_lookup_xcconfig(file_id_by_ref, xcconfig_path):
    # `specialized-configurations[].file` names an xcconfig by its path. The
    # entry may have been referenced through a group with its own path prefix
    # ("Pods"), so try progressively shortening the prefix.
    if not xcconfig_path:
        return None
    if xcconfig_path in file_id_by_ref:
        return file_id_by_ref[xcconfig_path]
    trimmed = xcconfig_path
    for _ in range(8):
        slash = trimmed.find("/")
        if slash < 0:
            break
        trimmed = trimmed[slash + 1:]
        if trimmed in file_id_by_ref:
            return file_id_by_ref[trimmed]
    return None

def _xcode_xcproj_set_base_configuration(config, tree_info, reference):
    if type(reference) == "dict":
        anchor_ref = reference.get("anchor")
        relative_path = reference.get("relative-path")
        if type(anchor_ref) != "string":
            return
        source_tree, path = _xcode_xcproj_source_tree_and_path(anchor_ref)
        anchor_key = path if path.startswith("id:") else _xcode_normalize_path(path)
        anchor = tree_info["anchors"].get(anchor_key) if source_tree in ["<group>", "SOURCE_ROOT", "<absolute>"] else None
        if anchor and relative_path:
            config["baseConfigurationReferenceAnchor"] = anchor
            config["baseConfigurationReferenceRelativePath"] = relative_path
    elif type(reference) == "string":
        base = _xcode_xcproj_lookup_xcconfig(tree_info["file_id_by_ref"], reference)
        if base:
            config["baseConfigurationReference"] = base

def _xcode_xcproj_emit_target_configs(state, target, tree_info, project_configurations, project_default_config, objects):
    default_config = project_default_config
    configurations = project_configurations
    target_settings = target.get("build-settings") or {}
    per_config_settings = _xcode_xcproj_split_settings_by_config(target_settings, configurations)
    # Map specialized-configurations (per-config xcconfig files) to base refs.
    xcconfig_by_config = {}
    for spec in target.get("specialized-configurations") or []:
        cname = spec.get("name")
        cfile = spec.get("file")
        if cname and cfile:
            fields = {}
            _xcode_xcproj_set_base_configuration(fields, tree_info, cfile)
            if fields:
                xcconfig_by_config[cname] = fields
    build_config_ids = []
    for name in configurations:
        bc_id = _xcode_xcproj_new_id(state, "BC_" + (target.get("name") or "T") + "_" + name)
        obj = {"isa": "XCBuildConfiguration", "name": name, "buildSettings": per_config_settings.get(name) or {}}
        obj.update(xcconfig_by_config.get(name) or {})
        objects[bc_id] = obj
        build_config_ids.append(bc_id)
    config_list_id = _xcode_xcproj_new_id(state, "CFGLIST_" + (target.get("name") or "T"))
    objects[config_list_id] = {"isa": "XCConfigurationList", "buildConfigurations": build_config_ids, "defaultConfigurationName": default_config}
    return config_list_id

_XCPROJ_PHASE_ISA = {
    "compile-sources": "PBXSourcesBuildPhase",
    "frameworks": "PBXFrameworksBuildPhase",
    "resources": "PBXResourcesBuildPhase",
    "headers": "PBXHeadersBuildPhase",
}

def _xcode_xcproj_emit_target_phases(state, target, tree_info, objects):
    target_name = target.get("name") or ""
    memberships = tree_info["memberships"].get(target_name) or {}
    phase_ids = []
    for phase in target.get("build-phases") or []:
        if type(phase) == "string":
            isa = _XCPROJ_PHASE_ISA.get(phase)
            if not isa:
                continue
            build_file_ids = []
            for member in memberships.get(phase) or []:
                bf_id = _xcode_xcproj_new_id(state, "BF_" + target_name + "_" + phase)
                bf_obj = {"isa": "PBXBuildFile", "fileRef": member["id"]}
                if member.get("settings"):
                    bf_obj["settings"] = member["settings"]
                objects[bf_id] = bf_obj
                build_file_ids.append(bf_id)
            phase_id = _xcode_xcproj_new_id(state, "PH_" + target_name + "_" + phase)
            objects[phase_id] = {"isa": isa, "files": build_file_ids}
            phase_ids.append(phase_id)
        elif type(phase) == "dict":
            pkind = phase.get("kind") or ""
            phase_id = _xcode_xcproj_new_id(state, "PH_" + target_name + "_" + pkind)
            if pkind == "script":
                script = phase.get("script")
                if type(script) == "list":
                    script = "\n".join(script)
                obj = {
                    "isa": "PBXShellScriptBuildPhase",
                    "shellPath": phase.get("shell") or "",
                    "shellScript": script or "",
                    "inputPaths": phase.get("input-paths") or [],
                    "outputPaths": phase.get("output-paths") or [],
                    "inputFileListPaths": phase.get("input-file-list-paths") or [],
                    "outputFileListPaths": phase.get("output-file-list-paths") or [],
                    "dependencyFile": phase.get("dependency-file") or "",
                    "showEnvVarsInLog": phase.get("log-environment-variables") or False,
                    "alwaysOutOfDate": phase.get("always-out-of-date") or False,
                    "name": phase.get("name") or "",
                    "files": [],
                }
                objects[phase_id] = obj
                phase_ids.append(phase_id)
            elif pkind == "copy":
                obj = {
                    "isa": "PBXCopyFilesBuildPhase",
                    "name": phase.get("name") or "",
                    "dstPath": phase.get("destination-path") or "",
                    "dstSubfolderSpec": str(phase.get("destination-subfolder-spec") or ""),
                    "files": [],
                }
                objects[phase_id] = obj
                phase_ids.append(phase_id)
    return phase_ids

def _xcode_xcproj_emit_packages(project, state, objects):
    # Emit XCRemoteSwiftPackageReference / XCLocalSwiftPackageReference for
    # every entry in `packages` and return a name→id map used later to bind
    # `package-product-members` to their package.
    package_ids_by_repo = {}
    package_ids_by_name = {}
    ids = []
    for pkg in project.get("packages") or []:
        kind = pkg.get("kind") or "remote"
        if kind == "remote":
            pid = _xcode_xcproj_new_id(state, "PKG_REMOTE")
            requirement = pkg.get("version") or {}
            # Translate xcproj shorthand into the classic XCRemoteSwiftPackageReference requirement dict.
            classic_req = {}
            if "up-to-next-major-version" in requirement:
                classic_req = {"kind": "upToNextMajorVersion", "minimumVersion": requirement.get("up-to-next-major-version")}
            elif "up-to-next-minor-version" in requirement:
                classic_req = {"kind": "upToNextMinorVersion", "minimumVersion": requirement.get("up-to-next-minor-version")}
            elif "exact-version" in requirement:
                classic_req = {"kind": "exactVersion", "version": requirement.get("exact-version")}
            elif "revision" in requirement:
                classic_req = {"kind": "revision", "revision": requirement.get("revision")}
            elif "branch" in requirement:
                classic_req = {"kind": "branch", "branch": requirement.get("branch")}
            elif "version-range" in requirement:
                vr = requirement.get("version-range") or {}
                classic_req = {"kind": "versionRange", "minimumVersion": vr.get("minimum-version"), "maximumVersion": vr.get("maximum-version")}
            objects[pid] = {
                "isa": "XCRemoteSwiftPackageReference",
                "repositoryURL": pkg.get("repository") or "",
                "requirement": classic_req,
            }
            package_ids_by_repo[pkg.get("repository") or ""] = pid
            ids.append(pid)
        else:
            pid = _xcode_xcproj_new_id(state, "PKG_LOCAL")
            objects[pid] = {
                "isa": "XCLocalSwiftPackageReference",
                "relativePath": pkg.get("path") or pkg.get("relative-path") or "",
            }
            ids.append(pid)
    return {"ids": ids, "by_repo": package_ids_by_repo, "by_name": package_ids_by_name}

def _xcode_xcproj_target_dependencies(state, target, target_id_by_name, root_project_id, objects):
    # Each dependency is either a bare target name or an object with a
    # `target` field (plus optional platform filters). Emit the classic
    # PBXContainerItemProxy + PBXTargetDependency pair.
    dep_ids = []
    for dep in target.get("dependencies") or []:
        dep_name = ""
        if type(dep) == "string":
            dep_name = dep
        elif type(dep) == "dict":
            dep_name = dep.get("target") or ""
        if not dep_name:
            continue
        remote_id = target_id_by_name.get(dep_name)
        if not remote_id:
            continue
        proxy_id = _xcode_xcproj_new_id(state, "PROXY_" + dep_name)
        objects[proxy_id] = {
            "isa": "PBXContainerItemProxy",
            "containerPortal": root_project_id,
            "proxyType": "1",
            "remoteGlobalIDString": remote_id,
            "remoteInfo": dep_name,
        }
        dep_id = _xcode_xcproj_new_id(state, "DEP_" + dep_name)
        objects[dep_id] = {
            "isa": "PBXTargetDependency",
            "target": remote_id,
            "targetProxy": proxy_id,
        }
        dep_ids.append(dep_id)
    return dep_ids

def _xcode_xcproj_target_package_products(state, target, packages_info, objects, phase_ids_by_kind):
    # `package-product-members[].product-name` gives the product name. The
    # xcproj format doesn't record which package it belongs to, so leave
    # `package` unset; the downstream local-package resolver identifies it by
    # name against the project's declared packages.
    product_ids = []
    for member in target.get("package-product-members") or []:
        product_name = member.get("product-name") or ""
        if not product_name:
            continue
        pd_id = _xcode_xcproj_new_id(state, "SPMPROD_" + product_name)
        objects[pd_id] = {
            "isa": "XCSwiftPackageProductDependency",
            "productName": product_name,
        }
        product_ids.append(pd_id)
        # Also add a PBXBuildFile into the target's frameworks phase so the
        # classic reader picks the product up as a link input.
        build_phase_kind = ((member.get("build-phase") or {}).get("build-phase")) or "frameworks"
        phase_id = phase_ids_by_kind.get(build_phase_kind)
        if phase_id:
            phase = objects.get(phase_id)
            if phase:
                bf_id = _xcode_xcproj_new_id(state, "BF_SPM_" + product_name)
                objects[bf_id] = {"isa": "PBXBuildFile", "productRef": pd_id}
                phase["files"] = (phase.get("files") or []) + [bf_id]
    return product_ids

def _xcode_xcproj_to_pbxproj(project, project_dir = ""):
    state = {"next": 0}
    objects = {}

    raw_configurations = project.get("configurations") or ["Debug", "Release"]
    configurations = []
    proj_xcconfig_by_config = {}
    for entry in raw_configurations:
        if type(entry) == "string":
            configurations.append(entry)
        elif type(entry) == "dict":
            name = entry.get("name") or ""
            if name:
                configurations.append(name)
                if entry.get("file"):
                    proj_xcconfig_by_config[name] = entry.get("file")
    if not configurations:
        configurations = ["Debug", "Release"]
    default_config = project.get("default-configuration") or configurations[-1]

    # File tree first, so project-level xcconfig baseConfigurationReferences
    # can resolve to a real PBXFileReference id.
    tree_info = _xcode_xcproj_emit_file_tree(project, state)
    for oid, obj in tree_info["objects"].items():
        objects[oid] = obj
    main_group_id = _xcode_xcproj_new_id(state, "GRP_MAIN")
    tree_info["anchors"][""] = main_group_id

    # Project-level build settings.
    proj_settings = project.get("build-settings") or {}
    proj_per_config = _xcode_xcproj_split_settings_by_config(proj_settings, configurations)
    proj_build_config_ids = []
    for name in configurations:
        bc_id = _xcode_xcproj_new_id(state, "BC_PROJ_" + name)
        obj = {"isa": "XCBuildConfiguration", "name": name, "buildSettings": proj_per_config[name]}
        _xcode_xcproj_set_base_configuration(obj, tree_info, proj_xcconfig_by_config.get(name))
        objects[bc_id] = obj
        proj_build_config_ids.append(bc_id)
    proj_config_list_id = _xcode_xcproj_new_id(state, "CFGLIST_PROJ")
    objects[proj_config_list_id] = {"isa": "XCConfigurationList", "buildConfigurations": proj_build_config_ids, "defaultConfigurationName": default_config}

    # Reserve target ids first so dependencies and product references resolve.
    target_id_by_name = {}
    for target in project.get("targets") or []:
        target_id_by_name[target.get("name") or ""] = _xcode_xcproj_new_id(state, "TGT_" + (target.get("name") or "T"))

    # Root PBXProject id (needed by container item proxies).
    root_id = _xcode_xcproj_new_id(state, "PROJECT")

    # Packages.
    packages_info = _xcode_xcproj_emit_packages(project, state, objects)
    # Xcode 27.2 xcproj only lists remote packages under `packages`. Local
    # packages live in `files` as bare `{path}` entries whose directory holds
    # a `Package.swift`. Detect and emit XCLocalSwiftPackageReference so the
    # downstream Swift package resolver picks them up.
    for local_path in _xcode_xcproj_detect_local_packages(project, project_dir):
        pid = _xcode_xcproj_new_id(state, "PKG_LOCAL_" + local_path)
        objects[pid] = {"isa": "XCLocalSwiftPackageReference", "relativePath": local_path}
        packages_info["ids"].append(pid)

    # Emit each target.
    for target in project.get("targets") or []:
        target_name = target.get("name") or ""
        target_id = target_id_by_name[target_name]

        # Configuration list.
        config_list_id = _xcode_xcproj_emit_target_configs(state, target, tree_info, configurations, default_config, objects)

        # Build phases.
        phase_ids = _xcode_xcproj_emit_target_phases(state, target, tree_info, objects)
        phase_ids_by_kind = {}
        for pid in phase_ids:
            phase = objects.get(pid) or {}
            if phase.get("isa") == "PBXSourcesBuildPhase":
                phase_ids_by_kind["compile-sources"] = pid
            elif phase.get("isa") == "PBXFrameworksBuildPhase":
                phase_ids_by_kind["frameworks"] = pid
            elif phase.get("isa") == "PBXResourcesBuildPhase":
                phase_ids_by_kind["resources"] = pid
            elif phase.get("isa") == "PBXHeadersBuildPhase":
                phase_ids_by_kind["headers"] = pid

        # Swift package product references (link into frameworks phase).
        product_ids = _xcode_xcproj_target_package_products(state, target, packages_info, objects, phase_ids_by_kind)

        # Target dependencies.
        dep_ids = _xcode_xcproj_target_dependencies(state, target, target_id_by_name, root_id, objects)

        # Product reference (`product: "id:..."` or `product: "Path/..."`).
        product_ref = None
        product = target.get("product") or ""
        if product.startswith("id:"):
            product_ref = tree_info["file_id_by_ref"].get(product)
            if product_ref == None:
                product_ref = tree_info["file_id_by_ref"].get("id:" + product[3:])
        elif product:
            product_ref = tree_info["file_id_by_ref"].get(product)

        # File-system synchronized groups this target owns.
        synced = tree_info["synced_owners"].get(target_name) or []

        target_node = {
            "isa": "PBXNativeTarget",
            "name": target_name,
            "productType": _xcode_xcproj_product_type(target.get("product-type") or ""),
            "buildConfigurationList": config_list_id,
            "buildPhases": phase_ids,
            "dependencies": dep_ids,
            "packageProductDependencies": product_ids,
        }
        if product_ref:
            target_node["productReference"] = product_ref
        if synced:
            target_node["fileSystemSynchronizedGroups"] = synced
        objects[target_id] = target_node

    # Resolve exception-set target-name back-references to their target ids.
    for exception_id, target_name, group_id in tree_info["exception_sets"]:
        tid = target_id_by_name.get(target_name)
        exc = objects.get(exception_id)
        if tid and exc:
            exc["target"] = tid

    # Synthesize a mainGroup that owns every top-level file entry so the
    # existing group walker resolves package-relative paths.
    objects[main_group_id] = {
        "isa": "PBXGroup",
        "sourceTree": "<group>",
        "children": tree_info["top_children"],
    }

    # Root project.
    objects[root_id] = {
        "isa": "PBXProject",
        "targets": [target_id_by_name[t.get("name") or ""] for t in project.get("targets") or []],
        "buildConfigurationList": proj_config_list_id,
        "mainGroup": main_group_id,
        "packageReferences": packages_info["ids"],
        "attributes": {},
    }

    return {"objects": objects, "rootObject": root_id, "archiveVersion": "1"}

# ---------------------------------------------------------------------------
# Build settings: layering, .xcconfig flattening, and variable expansion
# ---------------------------------------------------------------------------

_XCODE_SWIFT_CONDITIONS = "SWIFT_ACTIVE_COMPILATION_CONDITIONS"
_XCODE_CLANG_DEFINITIONS = "GCC_PREPROCESSOR_DEFINITIONS"
_XCODE_LIBRARY_SEARCH_PATHS = "LIBRARY_SEARCH_PATHS"
_XCODE_SUPPORTED_PLATFORMS = "SUPPORTED_PLATFORMS"
_XCODE_ORDERED_SETTINGS = [_XCODE_SWIFT_CONDITIONS, _XCODE_CLANG_DEFINITIONS, _XCODE_LIBRARY_SEARCH_PATHS]
_XCODE_ORDERED_ASSIGNMENTS = _XCODE_ORDERED_SETTINGS + [_XCODE_SUPPORTED_PLATFORMS]

# Settings that Xcode stores as whitespace- or comma-separated lists even when
# they look scalar in the editor. The pbxproj holds these as arrays when it
# writes them as `(a, b, c)`, and as strings otherwise.
_XCODE_LIST_SETTINGS = {
    "SWIFT_INCLUDE_PATHS": True,
    "SWIFT_LOAD_BINARY_MACROS": True,
    "OTHER_LDFLAGS": True,
    "OTHER_CFLAGS": True,
    "OTHER_CPLUSPLUSFLAGS": True,
    "WARNING_CFLAGS": True,
    "FRAMEWORK_SEARCH_PATHS": True,
    "HEADER_SEARCH_PATHS": True,
    "LD_RUNPATH_SEARCH_PATHS": True,
    "SWIFT_IMPLEMENTS_MACROS_FOR_MODULE_NAMES": True,
    "SYSTEM_FRAMEWORK_SEARCH_PATHS": True,
    "USER_HEADER_SEARCH_PATHS": True,
    "ALWAYS_SEARCH_USER_PATHS": True,
}

def _xcode_xcconfig_value(value):
    return value.get("xcconfig_value", value) if type(value) == "dict" else value

def _xcode_setting_to_list(value):
    value = _xcode_xcconfig_value(value)
    if value == None:
        return []
    if type(value) == "dict" and "list_tokens" in value:
        value = value["list_tokens"]
    if type(value) == "tuple":
        return list(value)
    if type(value) == type([]):
        out = []
        for item in value:
            out.extend(_xcode_split_setting(str(item)))
        return out
    return _xcode_split_setting(str(value))

def _xcode_join_flag_fragments(fragments):
    if not any([type(fragment) == "tuple" for fragment in fragments]):
        return "".join(fragments)
    return (
        "".join([fragment[0] if type(fragment) == "tuple" else fragment for fragment in fragments]),
        "".join([fragment[1] if type(fragment) == "tuple" else fragment for fragment in fragments]),
    )

def _xcode_split_setting(value, subs = None, settings = {}, expanding = (), budget = None, as_string = False, probe_subs = None, inherited = None, outer = (), assignment = "", prefix = None):
    stripped = value if subs != None else value.strip()
    if not stripped:
        return []
    if budget != None:
        budget[0] -= len(stripped) + 1
        if budget[0] < 0:
            fail("Xcode flag list expansion exceeds the build-setting size limit")
    parts = []
    current = [prefix] if prefix != None else []
    quote = ""
    escaped = False
    skip = 0
    scan_references = subs != None
    for i in range(len(stripped)):
        if i < skip:
            continue
        ch = stripped[i]
        if escaped:
            current.append(ch)
            escaped = False
        elif ch == "\\":
            if as_string:
                current.append(ch)
            escaped = True
        elif ch == "$" and scan_references:
            if stripped[i:i + 2] == "$$":
                current.append("$")
                skip = i + 2
                continue
            end = _xcode_flag_reference_end(stripped, i)
            if end == None:
                scan_references = False
                current.append(ch)
                continue
            if end == i:
                current.append(ch)
                continue
            reference = stripped[i:end]
            skip = end
            name = _xcode_resolve_vars(reference[2:-1], subs) if reference[1] in ["(", "{"] else reference[1:]
            inherits = name == "inherited" or (assignment and name == assignment)
            if inherits and inherited == None and not outer:
                continue
            if inherits or name in settings:
                items = [reference]
                if inherits or (name not in expanding and len([entry for entry in expanding if entry != None]) < 16):
                    if len(expanding) >= 18:
                        fail("Xcode flag list expansion exceeds the build-setting inheritance depth limit")
                    lower = inherited if inherited != None else (outer[0] if inherits else None)
                    remaining = (outer if inherited != None else outer[1:]) if inherits else ()
                    items = _xcode_swift_flag_items(lower if inherits else settings[name], subs, settings, expanding + (None if inherits else name,), budget = budget, as_string = as_string or bool(quote), probe_subs = probe_subs, outer = remaining, assignment = assignment if inherits else name)
                if items:
                    current.append(items[0])
                    if len(items) > 1:
                        parts.append(_xcode_join_flag_fragments(current))
                        parts.extend(items[1:-1])
                        current = [items[-1]]
            else:
                resolved = _xcode_resolve_vars(reference, subs)
                probe = _xcode_resolve_vars(reference, probe_subs) if probe_subs != None else resolved
                current.append(resolved if resolved == probe else (resolved, probe))
        elif as_string:
            current.append(ch)
        elif quote:
            if ch == quote:
                quote = ""
            else:
                current.append(ch)
        elif ch == '"' or ch == "'":
            if subs != None and stripped[i + 1:i + 2] == ch:
                current.append("")
                skip = i + 2
            else:
                quote = ch
        elif ch == " " or ch == "\t" or (subs != None and ch in ["\r", "\n"]):
            if current:
                parts.append(_xcode_join_flag_fragments(current))
            current = []
        else:
            current.append(ch)
    if escaped and not as_string:
        current.append("\\")
    if current:
        parts.append(_xcode_join_flag_fragments(current))
    return parts

def _xcode_flag_reference_end(text, start):
    if start + 1 == len(text):
        return start
    opening = text[start + 1]
    if opening in ["(", "{"]:
        closing = {"(": ")", "{": "}"}
        stack = [closing[opening]]
        for i in range(start + 2, len(text)):
            ch = text[i]
            if ch in closing and text[i - 1] == "$":
                stack.append(closing[ch])
            elif ch == stack[-1]:
                stack.pop()
                if not stack:
                    return i + 1
        return None
    for i in range(start + 1, len(text)):
        ch = text[i]
        if not ((ch >= "a" and ch <= "z") or (ch >= "A" and ch <= "Z") or (ch >= "0" and ch <= "9") or ch == "_"):
            return i if i > start + 1 else start
    return len(text)

def _xcode_swift_flag_syntax(value):
    if value == None:
        return []
    if type(value) == "dict" and "list_syntax" in value:
        value = value["list_syntax"]
    return value if type(value) in ["list", "tuple"] else [value]

def _xcode_swift_flag_items(value, subs, settings = {}, expanding = (), budget = None, as_string = False, probe_subs = None, outer = (), assignment = ""):
    out = []
    for i, item in enumerate(_xcode_swift_flag_syntax(value)):
        append = type(item) == "dict" and "append" in item
        if as_string and i and not append:
            out.append(" ")
        if append:
            prefix = out.pop() if not as_string and item["join"] and out else None
            out.extend(_xcode_split_setting(item["append"], subs, settings, expanding, budget, as_string, probe_subs, assignment = assignment, prefix = prefix))
        elif type(item) == "dict" and "inherited" in item:
            out.extend(_xcode_split_setting(item["text"], subs, settings, expanding, budget, as_string, probe_subs, item["inherited"], item.get("outer", ()) + outer, assignment))
        else:
            out.extend(_xcode_split_setting(str(item), subs, settings, expanding, budget, as_string, probe_subs, outer = outer, assignment = assignment))
    return [_xcode_join_flag_fragments(out)] if as_string and out else out

def _xcode_flag_may_inherit(text, assignment):
    if "$" not in text:
        return False
    skip = 0
    for i in range(len(text)):
        if i < skip:
            continue
        if text[i] == "\\" or text[i:i + 2] == "$$":
            skip = i + 2
            continue
        if text[i] != "$":
            continue
        end = _xcode_flag_reference_end(text, i)
        if end == None or end == i:
            continue
        skip = end
        bracketed = text[i + 1] in ["(", "{"]
        name = text[i + 2:end - 1] if bracketed else text[i + 1:end]
        if name in ["inherited", assignment]:
            return True
        marker = name.find("$")
        if marker >= 0 and ("inherited".startswith(name[:marker]) or assignment.startswith(name[:marker])):
            return True
    return False

def _xcode_inherited_swift_flag_syntax(value, lower, assignment):
    reference = "$(inherited)"
    parts = []
    inherited = _xcode_swift_flag_syntax(lower)
    last = inherited[-1] if inherited else ""
    last_text = last if type(last) == "string" else last.get("append", "") if type(last) == "dict" else ""
    # A joined suffix must not borrow a previous array element when every
    # fragment of the lower binding expands to nothing.
    last_emits = (type(last) == "dict" and last.get("join")) or last_text.strip()[:1] not in ["", "$", "\\", '"', "'"]
    for part in _xcode_swift_flag_syntax(value):
        tail = part[len(reference):] if type(part) == "string" and part.startswith(reference) else ""
        separated = tail[:1] in [" ", "\t", "\r", "\n"]
        joins = last_emits and tail and not separated
        if part == reference and lower != None:
            parts.extend(inherited or [""])
        elif lower != None and (separated or joins) and not _xcode_flag_may_inherit(tail, assignment):
            # Record the splice instead of recursively re-expanding the lower assignment.
            parts.extend(inherited or [""])
            parts.append({"append": tail, "join": joins})
        elif type(part) == "dict" and "inherited" in part and inherited:
            # An included file can have an open edge below its own bindings.
            # Defer that edge until evaluation, without traversing unused settings.
            parts.append(dict(part, outer = part.get("outer", ()) + (inherited,)))
        elif type(part) == "string" and lower != None and "$" in part and _xcode_flag_may_inherit(part, assignment):
            # Keep each authored assignment intact until expansion so a
            # suffix cannot absorb a macro name or alter quoted whitespace.
            parts.append({"text": part, "inherited": inherited})
        else:
            parts.append(part)
    return parts

def _xcode_read_xcconfig(ctx, path, visited = None, lower = {}):
    # An included file can flatten differently depending on its ancestors.
    cache = ctx.get("_xcconfig_cache") if visited == None else None
    if cache != None and cache.get("path") == path and cache.get("lower") == lower:
        return cache["config"]
    if not path or not host_file_exists(_xcode_abs(path)):
        return {"settings": lower, "ordered": []}
    visited = visited or []
    if path in visited:
        return {"settings": lower, "ordered": []}
    visited = visited + [path]
    base_dir = _parent_dir(path)
    content = host_file_read(_xcode_abs(path))
    flattened = dict(lower)
    ordered = []
    for raw_line in content.split("\n"):
        line = raw_line.strip()
        if not line or line.startswith("//"):
            continue
        include = _xcode_parse_include(line)
        if include != None:
            resolved = include if include.startswith("/") else _xcode_join(base_dir, include)
            included_lower = {key: flattened[key] for key in lower} if lower else lower
            included = _xcode_read_xcconfig(ctx, resolved, visited, lower = included_lower)
            for key, value in included["settings"].items():
                _xcode_apply_setting(flattened, key, value)
            ordered.extend(included["ordered"])
            continue
        pair = _xcode_parse_setting(line)
        if pair != None:
            name = pair[0].split("[", 1)[0].strip()
            if name in _XCODE_ORDERED_ASSIGNMENTS:
                ordered.append(pair)
            if name not in _XCODE_ORDERED_SETTINGS:
                _xcode_apply_setting(flattened, pair[0], pair[1])
    config = {"settings": flattened, "ordered": ordered}
    if cache != None:
        cache["path"] = path
        cache["lower"] = lower
        cache["config"] = config
    return config

def _xcode_parse_include(line):
    trimmed = line
    # Strip trailing comments.
    comment = trimmed.find("//")
    if comment >= 0:
        trimmed = trimmed[:comment].strip()
    if not trimmed.lower().startswith("#include"):
        return None
    rest = trimmed[len("#include"):]
    quote = rest.find('"')
    if quote < 0:
        return None
    end = rest.find('"', quote + 1)
    if end < 0:
        return None
    return rest[quote + 1:end]

def _xcode_parse_setting(line):
    equals = -1
    bracket_depth = 0
    for index in range(len(line)):
        ch = line[index]
        if ch == "[":
            bracket_depth += 1
        elif ch == "]" and bracket_depth > 0:
            bracket_depth -= 1
        elif ch == "=" and bracket_depth == 0:
            equals = index
            break
    if equals <= 0:
        return None
    key = line[:equals].strip()
    value = line[equals + 1:].strip()
    # Strip a trailing semicolon and trailing comment.
    if value.endswith(";"):
        value = value[:-1].strip()
    comment = value.find("//")
    if comment >= 0:
        value = value[:comment].strip()
    parts = key.split("[", 1)
    name = parts[0].strip()
    if len(value) >= 2 and value.startswith('"') and value.endswith('"'):
        legacy = value
        if name != "OTHER_SWIFT_FLAGS" and name not in _XCODE_LIST_SETTINGS and name not in _XCODE_ORDERED_SETTINGS:
            legacy = value[1:-1]
        elif name == _XCODE_CLANG_DEFINITIONS and len(parts) == 2:
            tokens = _xcode_split_setting(value)
            if len(tokens) <= 1:
                # The outer quotes group one token, but aren't part of its
                # scalar value. Keep multi-token strings for interpolation.
                legacy = tuple(tokens)
        value = {"xcconfig_value": legacy, "list_syntax": value}
    if not key:
        return None
    return (key, value)

def _xcode_conditional_setting_key(key):
    opening = key.find("[")
    if opening < 0:
        return {"name": key, "conditions": []}
    name = key[:opening].strip()
    conditions = []
    remaining = key[opening:]
    for _ in range(len(remaining) + 1):
        if not remaining:
            break
        if not remaining.startswith("["):
            return None
        closing = remaining.find("]")
        if closing < 0:
            return None
        expression = remaining[1:closing]
        equals = expression.find("=")
        if equals <= 0:
            return None
        parameter = expression[:equals].strip()
        pattern = expression[equals + 1:].strip()
        if not parameter:
            return None
        conditions.append((parameter, pattern))
        remaining = remaining[closing + 1:].strip()
    return {"name": name, "conditions": conditions} if name else None

def _xcode_setting_conditions_match(conditions, parameters):
    for parameter, pattern in conditions:
        candidate = parameters.get(parameter)
        if candidate == None:
            if pattern != "*":
                return False
        elif not _xcode_glob_match(pattern, str(candidate)):
            return False
    return True

def _xcode_select_conditional_settings(settings, parameters):
    selected = {}
    conditional = []
    for key, value in settings.items():
        parsed = _xcode_conditional_setting_key(key)
        if parsed == None or not parsed["conditions"]:
            selected[key] = value
            continue
        if _xcode_setting_conditions_match(parsed["conditions"], parameters):
            conditional.append((parsed["name"], value))
    for name, value in conditional:
        selected[name] = value
    return selected

def _xcode_resolve_ordered_settings(settings, layers, parameters, sdk_names, overrides, names = _XCODE_ORDERED_SETTINGS):
    # A matching assignment inherits from earlier matches in its own layer
    # and from lower layers, never from a nonmatching assignment.
    for assignments in layers:
        parsed = [(_xcode_conditional_setting_key(key), value) for key, value in assignments if key.split("[", 1)[0].strip() in names]
        sdk_by_setting = {}
        for sdk in sdk_names:
            for key, _ in parsed:
                if key and key["name"] not in sdk_by_setting and any([parameter == "sdk" and _xcode_glob_match(pattern, sdk) for parameter, pattern in key["conditions"]]):
                    sdk_by_setting[key["name"]] = sdk
        for key, value in parsed:
            if key and _xcode_setting_conditions_match(key["conditions"], dict(parameters, sdk = sdk_by_setting.get(key["name"]))):
                _xcode_apply_ordered_setting(settings, key, value)
    for key, value in _xcode_ordered_assignments(overrides, names):
        parsed = _xcode_conditional_setting_key(key)
        if parsed and any([_xcode_setting_conditions_match(parsed["conditions"], dict(parameters, sdk = sdk)) for sdk in sdk_names or [None]]):
            _xcode_apply_ordered_setting(settings, parsed, value)

def _xcode_apply_ordered_setting(settings, key, value):
    name = key["name"]
    legacy = _xcode_xcconfig_value(value)
    # Keep literal qualified Clang strings intact for other settings that
    # reference them. Only the compiler's definition reader needs the tokens.
    if name == _XCODE_CLANG_DEFINITIONS and key["conditions"] and type(legacy) == "string" and "$(inherited)" not in legacy:
        settings[name] = value
    else:
        lower = settings.get(name)
        settings[name] = {
            "list_tokens": tuple(_xcode_resolve_inherited_list(value, lower)),
            "list_syntax": _xcode_inherited_swift_flag_syntax(value, lower, name),
        }

def _xcode_base_config_xcconfig(ctx, objects, config, path_maps, lower):
    # Classic form: a direct file reference to the `.xcconfig`.
    ref = config.get("baseConfigurationReference")
    if ref:
        file_ref = objects.get(ref) or {}
        path = path_maps["files"].get(ref) or _xcode_file_ref_path(ctx, file_ref)
        if path:
            return _xcode_read_xcconfig(ctx, path, lower = lower)
    # Newer form (Xcode 16): an anchor group plus a path relative to it.
    anchor = config.get("baseConfigurationReferenceAnchor")
    relative = config.get("baseConfigurationReferenceRelativePath")
    if anchor and relative:
        anchor_dir = path_maps["groups"].get(anchor)
        if anchor_dir != None:
            return _xcode_read_xcconfig(ctx, _xcode_join(anchor_dir, relative), lower = lower)
    return {"settings": lower, "ordered": []}

def _xcode_apply_setting(settings, key, value):
    if key == "OTHER_SWIFT_FLAGS" or key in _XCODE_LIST_SETTINGS:
        lower = settings.get(key)
        parts = _xcode_resolve_inherited_list(value, lower)
        if key == "OTHER_SWIFT_FLAGS":
            # Keep the legacy scalar substitution separate from Swift's argv.
            parts = [
                '"' + part.replace("\\", "\\\\").replace('"', '\\"') + '"'
                if part.strip() != part or any([ch in part for ch in [" ", "\t", "\\", '"', "'"]]) else part
                for part in parts
            ]
        else:
            parts = tuple(parts)
        settings[key] = {
            "list_tokens": parts,
            "list_syntax": _xcode_inherited_swift_flag_syntax(value, lower, key),
        }
    else:
        legacy = _xcode_xcconfig_value(value)
        lower = settings.get(key)
        if type(legacy) == "string" and "$(inherited)" in legacy:
            if legacy == "$(inherited)" and legacy == value and lower != None:
                settings[key] = lower
            else:
                lower_legacy = _xcode_xcconfig_value(lower if lower != None else "")
                resolved = lower_legacy if legacy == "$(inherited)" else legacy.replace("$(inherited)", lower_legacy)
                settings[key] = {"xcconfig_value": resolved, "list_syntax": _xcode_inherited_swift_flag_syntax(value, lower, key)}
        elif type(value) == "dict" and "list_syntax" in value and lower != None:
            settings[key] = dict(value, list_syntax = _xcode_inherited_swift_flag_syntax(value, lower, key))
        elif lower != None and type(value) in ["string", "list", "tuple"] and any([type(part) == "string" and _xcode_flag_may_inherit(part, key) for part in _xcode_swift_flag_syntax(value)]):
            settings[key] = {"xcconfig_value": legacy, "list_syntax": _xcode_inherited_swift_flag_syntax(value, lower, key)}
        else:
            settings[key] = value

def _xcode_resolve_inherited_list(value, inherited):
    parts = _xcode_setting_to_list(value)
    out = []
    for part in parts:
        if part == "$(inherited)":
            if inherited == None:
                out.append(part)
            else:
                out.extend(_xcode_setting_to_list(inherited))
        else:
            out.append(part)
    return out

# Variable expansion for the subset of build settings that affect compilation.
# Paths expand to package-relative fragments so the lowered Apple targets can
# consume them directly. Unknown variables are left intact; the caller decides
# whether to drop unresolved fragments.
def _xcode_resolve_vars(value, subs):
    if value == None:
        return value
    if type(value) == type([]):
        return [_xcode_resolve_vars(item, subs) for item in value]
    text = str(value)
    # Xcode accepts both `$(NAME)` and `${NAME}` spellings. The latter is
    # especially common in generated configuration files, including build
    # dependency integrations, so normalize both through the same recursive
    # expansion path.
    return _xcode_expand_once(text, subs, 0)

def _xcode_identifier_modifier(value, modifier):
    replacement = "-" if modifier == "rfc1034identifier" else "_"
    allow_period = modifier == "rfc1034identifier"
    out = []
    for ch in str(value).elems():
        allowed = (ch >= "a" and ch <= "z") or (ch >= "A" and ch <= "Z") or (ch >= "0" and ch <= "9") or (allow_period and (ch == "." or ch == "-")) or (not allow_period and ch == "_")
        out.append(ch if allowed else replacement)
    result = "".join(out)
    if modifier == "c99extidentifier" and result and result[0] >= "0" and result[0] <= "9":
        result = "_" + result
    return result

def _xcode_expand_setting(name, subs, depth = 0, active = [], reference = ""):
    cycle = subs.get(False)
    rendered = subs.get(None, [])
    # Follow pure aliases iteratively to leave the call stack for nested expressions.
    for _ in range(64):
        value = str(subs[name])
        if name in rendered:
            return value
        if name in active:
            if cycle != None:
                cycle.append(True)
            return reference or "$({})".format(name)
        active = active + [name]
        if name == "SRCROOT" and cycle != None:
            return _xcode_render_srcroot(value, subs, depth, active)
        if name == "PRODUCT_MODULE_NAME" and cycle != None:
            return _xcode_expand_setting("PRODUCT_NAME", subs, depth + 1, active).replace("-", "_")
        if value.startswith("$(") and value.endswith(")") or value.startswith("${") and value.endswith("}"):
            alias = value[2:-1]
        elif value.startswith("$"):
            alias = value[1:]
        else:
            return _xcode_expand_once(value, subs, depth, active)
        if not alias or alias not in subs or any([not _xcode_bare_name_char(ch) for ch in alias.elems()]):
            return _xcode_expand_once(value, subs, depth, active)
        name, reference = alias, value
    return "$({})".format(name)

def _xcode_bare_name_char(ch):
    return (ch >= "a" and ch <= "z") or (ch >= "A" and ch <= "Z") or (ch >= "0" and ch <= "9") or ch == "_"

def _xcode_reference_boundaries(text):
    references = {}
    stack = []
    skip = -1
    for i in range(len(text)):
        if i == skip:
            continue
        opening = text[i:i + 2]
        if opening in ["$(", "${"]:
            stack.append((i, ")" if opening == "$(" else "}", [i + 1]))
            skip = i + 1
        elif stack:
            start, closing, boundaries = stack[-1]
            if text[i] == closing:
                boundaries.append(i)
                references[start] = boundaries
                stack.pop()
            elif text[i] == ":":
                boundaries.append(i)
    return references

def _xcode_expand_once(text, subs, depth, active = []):
    if depth > 16 or "$" not in text:
        return text
    # Record authored boundaries once, including valid references after an unmatched opener.
    references = _xcode_reference_boundaries(text)
    out = []
    pos = 0
    for _ in range(len(text) + 1):
        start = text.find("$", pos)
        if start < 0:
            break
        opening = text[start:start + 2]
        if opening not in ["$(", "${"]:
            end = start + 1
            for index in range(end, len(text)):
                if not _xcode_bare_name_char(text[index]):
                    break
                end = index + 1
            name = text[start + 1:end]
            out.append(text[pos:start])
            reference = text[start:end]
            out.append(_xcode_expand_setting(name, subs, depth + 1, active, reference) if name and name in subs else reference)
            pos = end
            continue
        boundaries = references.get(start)
        if not boundaries:
            out.append(text[pos:start + 2])
            pos = start + 2
            continue
        end = boundaries[-1]
        parts = [text[boundaries[i] + 1:boundaries[i + 1]] for i in range(len(boundaries) - 1)]
        name = _xcode_expand_once(parts[0], subs, depth + 1, active)
        modifiers = parts[1:]
        # Struo also accepts computed identifier modifiers, but not computed defaults.
        if ":" in name and name not in subs:
            computed = name.split(":")
            if all([modifier in ["rfc1034identifier", "c99extidentifier"] for modifier in computed[1:]]):
                name = computed[0]
                modifiers = computed[1:] + modifiers
        out.append(text[pos:start])
        reference = text[start:end + 1]
        replacement = None
        if name in subs:
            replacement = _xcode_expand_setting(name, subs, depth + 1, active, reference)
        for modifier in modifiers:
            if modifier.startswith("default="):
                if not replacement:
                    replacement = _xcode_expand_once(modifier[len("default="):], subs, depth + 1, active)
            elif replacement != None:
                modifier_subs = subs
                modifier_cycle = []
                if "$" in modifier and subs.get(False) != None:
                    modifier_subs = dict(subs)
                    modifier_subs[False] = modifier_cycle
                for identifier in _xcode_expand_once(modifier, modifier_subs, depth + 1, active).split(":"):
                    if identifier in ["rfc1034identifier", "c99extidentifier"]:
                        replacement = _xcode_identifier_modifier(replacement, identifier)
                        if modifier_cycle:
                            subs[False].extend(modifier_cycle)
        if replacement == None:
            # Keep unresolved syntax authored so later consumers cannot reparse computed operators.
            replacement = reference
        out.append(replacement)
        pos = end + 1
    out.append(text[pos:])
    return "".join(out)

def _xcode_zero_pad(value, width):
    text = str(value)
    if len(text) >= width:
        return text
    return ("0" * (width - len(text))) + text

def _xcode_parse_int_or_zero(text):
    if not text:
        return 0
    for i in range(len(text)):
        ch = text[i]
        if ch < "0" or ch > "9":
            return 0
    return int(text)

def _xcode_toolchain_version(ctx):
    facts = ctx.get("_xcode_facts")
    if facts != None:
        return _xcode_version_fields(facts["record"]["version"], facts["record"]["build"])
    # The host answers a repeated command from memory, so nothing is kept
    # here: module values are immutable once the module has loaded.
    raw = host_command(["xcrun", "xcodebuild", "-version"])
    if not raw:
        return {}
    lines = raw.split("\n")
    actual = ""
    build = ""
    for line in lines:
        stripped = line.strip()
        if stripped.startswith("Xcode "):
            actual = stripped[len("Xcode "):].strip()
        elif stripped.startswith("Build version "):
            build = stripped[len("Build version "):].strip()
    if not actual:
        return {}
    return _xcode_version_fields(actual, build)

def _xcode_version_fields(actual, build):
    parts = actual.split(".")
    major_num = _xcode_parse_int_or_zero(parts[0] if len(parts) >= 1 else "")
    minor_num = _xcode_parse_int_or_zero(parts[1] if len(parts) >= 2 else "")
    # Xcode reports XCODE_VERSION_MAJOR as a four-digit zero-padded major
    # (Xcode 15.x -> 1500) and XCODE_VERSION_MINOR as the combined major.minor
    # in six digits (15.4 -> 1540). Match that so
    # `MACOSX_DEPLOYMENT_TARGET_XCODE_$(XCODE_VERSION_MAJOR)` picks the right
    # override key.
    major_padded = _xcode_zero_pad(major_num * 100, 4)
    minor_padded = _xcode_zero_pad(major_num * 100 + minor_num * 10, 4)
    return {
        "actual": actual,
        "major": major_padded,
        "minor": minor_padded,
        "build": build,
    }

def _xcode_setting_subs(ctx, target_name, product_name, sdkroot, settings = None, project_dir = "", configuration = "", project_name = "", sdk_name = "", output_name = "", sdk_settings = None, swift_list_settings = None, resolve_srcroot = True):
    package = (ctx.get("label") or {}).get("package") or ""
    target_build_dir = ".struo/out/" + ((package + "/") if package else "") + _xcode_sanitized_target_name(output_name or target_name)
    source_root = project_dir or "."
    subs = {
        "SRCROOT": source_root,
        "PROJECT_DIR": source_root,
        "PROJECT_NAME": project_name,
        "TARGET_NAME": target_name,
        "PRODUCT_NAME": product_name,
        "PRODUCT_MODULE_NAME": product_name.replace("-", "_"),
        "SDKROOT": sdkroot or "",
        "CONFIGURATION": configuration or ctx["attr"].get("configuration") or "Debug",
        "TARGET_BUILD_DIR": target_build_dir,
        "BUILT_PRODUCTS_DIR": target_build_dir,
        "DERIVED_FILE_DIR": target_build_dir,
        "PROJECT_TEMP_DIR": target_build_dir + "/Intermediates",
        "TARGET_TEMP_DIR": target_build_dir + "/Intermediates",
        "CONFIGURATION_TEMP_DIR": target_build_dir + "/Intermediates",
    }
    for key in ["CONFIGURATION_BUILD_DIR", "BUILD_DIR", "BUILD_ROOT", "SYMROOT", "DERIVED_FILES_DIR", "DERIVED_SOURCES_DIR"]:
        subs[key] = target_build_dir
    for key in ["TEMP_DIR", "OBJROOT"]:
        subs[key] = target_build_dir + "/Intermediates"
    # Xcode-owned version variables. Some projects (Alamofire) drive
    # deployment targets through `$(MACOSX_DEPLOYMENT_TARGET_XCODE_$(XCODE_VERSION_MAJOR))`,
    # which cannot resolve without a concrete value for the current Xcode.
    xcode_version = _xcode_toolchain_version(ctx)
    if xcode_version:
        subs["XCODE_VERSION_ACTUAL"] = xcode_version["actual"]
        subs["XCODE_VERSION_MAJOR"] = xcode_version["major"]
        subs["XCODE_VERSION_MINOR"] = xcode_version["minor"]
        subs["XCODE_PRODUCT_BUILD_VERSION"] = xcode_version["build"]
    # A target configuration can introduce arbitrary build-setting names. Make
    # those values available to subsequent expansions, while retaining the
    # adapter-owned values above for paths and target identity.
    for key, value in (settings or {}).items():
        if key not in subs:
            subs[key] = _xcode_scalar(value)
            if swift_list_settings != None and key not in _XCODE_SCALAR_SETTINGS:
                swift_list_settings[key] = value
    # Xcode derives its developer, platform, and toolchain directories from
    # the selected SDK; flags such as `-L$(DT_TOOLCHAIN_DIR)/usr/lib/swift`
    # reference them. As in Xcode, `DT_TOOLCHAIN_DIR` is the default toolchain
    # unless the environment overrides it, while `TOOLCHAIN_DIR` follows the
    # toolchain that provides the compiler, such as one selected by `TOOLCHAINS`.
    # Command Line Tools has no platform bundles and is its own toolchain.
    sdkroot = sdkroot or ""
    developer_dir = ""
    facts = ctx.get("_xcode_facts")
    if facts != None and sdk_name:
        # The facts name every directory by its root, and the guard removes
        # `TOOLCHAINS`, so the default toolchain is the one that compiles.
        component, sdk = _apple_facts_sdk(facts, sdk_name)
        default_toolchain = _apple_facts_text(facts, "developer_dir", facts["record"]["default_toolchain"])
        subs.setdefault("DEVELOPER_DIR", _apple_facts_text(facts, "developer_dir"))
        subs.setdefault("PLATFORM_DIR", _apple_facts_text(facts, component))
        subs.setdefault("TOOLCHAIN_DIR", default_toolchain)
        subs.setdefault("DT_TOOLCHAIN_DIR", default_toolchain)
        if sdk_settings == None:
            sdk_settings = sdk["settings"]
    elif "/Platforms/" in sdkroot:
        developer_dir = sdkroot.split("/Platforms/")[0]
        default_toolchain = developer_dir + "/Toolchains/XcodeDefault.xctoolchain"
        if "/Developer/SDKs/" in sdkroot:
            subs.setdefault("PLATFORM_DIR", sdkroot.split("/Developer/SDKs/")[0])
    elif "/CommandLineTools/SDKs/" in sdkroot:
        developer_dir = sdkroot.split("/SDKs/")[0]
        default_toolchain = developer_dir
    if developer_dir:
        selected_toolchain = default_toolchain
        if sdk_name and not ctx["attr"].get("xcode_developer_dir"):
            # The same lookup that resolves the compiler, so the flags name its toolchain.
            swiftc = host_command([host_which("xcrun"), "--sdk", sdk_name, "--find", "swiftc"], env = _developer_env(""), check = False).strip()
            if swiftc.endswith("/usr/bin/swiftc"):
                selected_toolchain = swiftc[:-len("/usr/bin/swiftc")]
        subs.setdefault("DEVELOPER_DIR", developer_dir)
        subs.setdefault("TOOLCHAIN_DIR", selected_toolchain)
        subs.setdefault("DT_TOOLCHAIN_DIR", host_env("DT_TOOLCHAIN_DIR") or default_toolchain)
    for key, value in _xcode_sdk_recommended_deployment_targets(sdk_settings if sdk_settings != None else _xcode_sdk_settings(sdkroot)).items():
        subs.setdefault(key, value)
    srcroot_override = _xcode_scalar((settings or {}).get("SRCROOT"))
    subs[None] = ["PROJECT_DIR", "TARGET_NAME", "PROJECT_NAME"]
    if resolve_srcroot and srcroot_override:
        subs["SRCROOT"] = _xcode_render_srcroot(srcroot_override, subs)
        subs[None].append("SRCROOT")
    return subs

def _xcode_render_srcroot(raw, subs, depth = 0, active = []):
    project_root = _xcode_abs(subs["PROJECT_DIR"])
    scope = dict(subs, PROJECT_DIR = project_root, SRCROOT = project_root)
    scope[None] = subs.get(None, []) + ["PROJECT_DIR", "SRCROOT"]
    resolved = _xcode_expand_once(raw, scope, depth, active)
    return _xcode_workspace_relative(_xcode_join(project_root, resolved)) or "."

def _xcode_product_paths(product, kind, platform, static_library):
    suffix = {"test": ".xctest", "application": ".app", "extension": ".appex", "system_extension": ".systemextension", "watch_app": ".app", "framework": ".framework", "bundle": ".bundle"}.get(kind) or ""
    if static_library or not suffix:
        full_name = product + ".a" if static_library else product
        return {"FULL_PRODUCT_NAME": full_name, "EXECUTABLE_NAME": full_name, "EXECUTABLE_PATH": full_name}
    wrapper = product + suffix
    macos_contents = platform == "macos" and kind in ["test", "application", "extension", "system_extension", "watch_app"]
    contents = wrapper + "/Contents" if macos_contents else wrapper
    executable_folder = contents + "/MacOS" if macos_contents else contents
    return {
        "WRAPPER_NAME": wrapper,
        "FULL_PRODUCT_NAME": wrapper,
        "CONTENTS_FOLDER_PATH": contents,
        "UNLOCALIZED_RESOURCES_FOLDER_PATH": contents + "/Resources" if macos_contents else contents,
        "EXECUTABLE_NAME": product,
        "INFOPLIST_PATH": contents + "/Info.plist",
        "EXECUTABLE_FOLDER_PATH": executable_folder,
        "EXECUTABLE_PATH": executable_folder + "/" + product,
        "FRAMEWORKS_FOLDER_PATH": contents + "/Frameworks",
        "PLUGINS_FOLDER_PATH": contents + "/PlugIns",
        "SYSTEM_EXTENSIONS_FOLDER_PATH": contents + "/Library/SystemExtensions",
    }

def _xcode_resolve_product_and_root(settings, target, subs, kind, platform, static_library):
    raw_product = _xcode_scalar(settings.get("PRODUCT_NAME"))
    raw_root = _xcode_scalar(settings.get("SRCROOT"))
    cycle = []
    scope = dict(subs, PRODUCT_NAME = raw_product or "$(TARGET_NAME)", SRCROOT = raw_root or subs["SRCROOT"])
    scope.update(_xcode_product_paths("$(PRODUCT_NAME)", kind, platform, static_library))
    scope[None] = subs[None] + (["SRCROOT"] if not raw_root else [])
    scope[False] = cycle
    product = _xcode_expand_setting("PRODUCT_NAME", scope)
    if cycle:
        # A flattened settings map has no earlier assignment to follow. Keep the
        # native adapter's prior seed-and-root derivation for recursive settings.
        seed = _xcode_resolve_vars(raw_product, {"TARGET_NAME": subs["TARGET_NAME"], "PROJECT_NAME": subs["PROJECT_NAME"]})
        if seed and not seed.startswith("$("):
            subs["PRODUCT_NAME"] = seed
        if raw_root:
            subs["SRCROOT"] = _xcode_render_srcroot(raw_root, subs)
            subs[None].append("SRCROOT")
        seeded_paths = _xcode_product_paths(subs["PRODUCT_NAME"], kind, platform, static_library)
        subs.update(seeded_paths)
        subs[None] += seeded_paths.keys() + ["PRODUCT_NAME"]
        product = _xcode_resolve_vars(raw_product, subs)
    if not product or product.startswith("$("):
        product = _xcode_sanitized_target_name(target["name"])
    subs["PRODUCT_NAME"] = product
    subs["PRODUCT_MODULE_NAME"] = product.replace("-", "_")
    derived = _xcode_product_paths(product, kind, platform, static_library)
    subs.update(derived)
    subs[None] += ["SRCROOT", "PRODUCT_NAME", "PRODUCT_MODULE_NAME"] + derived.keys()
    if raw_root and not cycle:
        subs["SRCROOT"] = _xcode_render_srcroot(raw_root, subs)
    return product

def _xcode_sdk_settings(sdkroot):
    if "/SDKs/" not in sdkroot or not host_file_exists(sdkroot + "/SDKSettings.plist"):
        return {}
    return json_decode(host_command([host_which("plutil"), "-convert", "json", "-o", "-", sdkroot + "/SDKSettings.plist"]))

def _xcode_sdk_recommended_deployment_targets(settings):
    # Xcode defines `RECOMMENDED_<deployment target setting>` from the SDK's
    # supported target of its own platform, falling back to the default
    # deployment target, with at least two version components.
    platform = ""
    for character in (settings.get("CanonicalName") or "").elems():
        if character.isdigit() or character == ".":
            break
        platform += character
    target = (settings.get("SupportedTargets") or {}).get(platform) or {}
    setting = target.get("DeploymentTargetSettingName") or ""
    version = target.get("RecommendedDeploymentTarget") or target.get("DefaultDeploymentTarget") or ""
    if not setting or not version:
        return {}
    parts = version.split(".")
    for _ in range(len(parts)):
        if len(parts) > 2 and parts[-1] == "0":
            parts = parts[:-1]
    if len(parts) < 2:
        parts = parts + ["0"]
    return {"RECOMMENDED_" + setting: ".".join(parts)}

def _xcode_variable_names(text):
    names = []
    for remainder in text.split("$(")[1:]:
        name = remainder.split(")")[0]
        if name and name not in names:
            names.append(name)
    for remainder in text.split("${")[1:]:
        name = remainder.split("}")[0]
        if name and name not in names:
            names.append(name)
    return names

def _xcode_config_setting_layers(ctx, objects, config_list, configuration, path_maps, lower = {}):
    configs = (config_list or {}).get("buildConfigurations") or []
    default_name = config_list.get("defaultConfigurationName") or "Release"
    config_id = _xcode_choose_config(objects, configs, default_name, configuration)
    config = objects.get(config_id) or {}
    selected_configuration = config.get("name") or configuration
    xcconfig = _xcode_base_config_xcconfig(ctx, objects, config, path_maps, lower)
    settings = config.get("buildSettings") or {}
    return {
        "configuration": selected_configuration,
        "settings": [xcconfig["settings"], settings],
        "ordered": [xcconfig["ordered"], _xcode_ordered_assignments(settings)],
    }

def _xcode_ordered_assignments(settings, names = _XCODE_ORDERED_ASSIGNMENTS):
    # Project dictionaries use key order; xcconfig files use source order.
    return [(key, settings[key]) for key in sorted(settings) if key.split("[", 1)[0].strip() in names]

def _xcode_merge_setting_layers(lower, layers, overrides = {}):
    layered = dict(lower)
    for layer in layers:
        for key, value in layer.items():
            if key.split("[", 1)[0].strip() not in _XCODE_ORDERED_SETTINGS:
                _xcode_apply_setting(layered, key, value)
    layered = {key: value for key, value in layered.items() if key.split("[", 1)[0] not in overrides}
    for key, value in overrides.items():
        if key.split("[", 1)[0].strip() not in _XCODE_ORDERED_SETTINGS:
            _xcode_apply_setting(layered, key, value)
    return layered

def _xcode_choose_config(objects, configs, default_name, wanted):
    ids = [c for c in configs]
    for config_id in ids:
        config = objects.get(config_id) or {}
        if config.get("name") == wanted:
            return config_id
    for config_id in ids:
        config = objects.get(config_id) or {}
        if config.get("name") == default_name:
            return config_id
    return ids[0] if ids else None

def _xcode_project_settings(ctx, objects, root, configuration, path_maps):
    project = objects.get(root) or {}
    config_list = objects.get(project.get("buildConfigurationList")) or {}
    defaults = {"DEVELOPMENT_LANGUAGE": project.get("developmentRegion", "en")}
    layers = _xcode_config_setting_layers(ctx, objects, config_list, configuration, path_maps, lower = defaults)
    xcconfig, inline = layers["settings"]
    return {"ordered": layers["ordered"], "merged": _xcode_merge_setting_layers(xcconfig, [inline])}

# ---------------------------------------------------------------------------
# File references and build phases
# ---------------------------------------------------------------------------

def _xcode_file_ref_path(ctx, file_ref):
    # Fallback path for a PBXFileReference seen without its enclosing group
    # (e.g. SDK framework references reached through a frameworks build phase).
    # Files reached through the project's group tree are resolved with their
    # full package-relative path by `_xcode_group_file_paths` instead.
    path = file_ref.get("path") or file_ref.get("name") or ""
    return path

def _xcode_join(prefix, segment):
    # Join two path fragments into one package-relative path.
    if not segment:
        return _xcode_normalize_path(prefix)
    if not prefix:
        return _xcode_normalize_path(segment)
    if segment.startswith("/"):
        return _xcode_normalize_path(segment)
    if prefix.endswith("/"):
        return _xcode_normalize_path(prefix + segment)
    return _xcode_normalize_path(prefix + "/" + segment)

def _xcode_normalize_path(path):
    # PBX groups routinely use paths such as `Framework/../Sources/File.swift`.
    # The build graph accepts only workspace-contained normalized paths, so
    # collapse dot segments while retaining an attempted relative escape for
    # the graph validator to reject with its ordinary diagnostic.
    if not path:
        return path
    absolute = path.startswith("/")
    parts = []
    for part in path.split("/"):
        if not part or part == ".":
            continue
        if part == "..":
            if parts and parts[-1] != "..":
                parts.pop()
            elif not absolute:
                parts.append(part)
        else:
            parts.append(part)
    normalized = "/".join(parts)
    if absolute:
        return "/" + normalized
    return normalized

def _xcode_node_dir(prefix, project_dir, node):
    # Resolve a group or file node's own path, honoring its `sourceTree`.
    # A file node returns its full package-relative path; a group node returns
    # the directory its children are resolved against. `None` marks a node that
    # does not live on the source tree (built products, SDK, developer dir).
    source_tree = node.get("sourceTree") or "<group>"
    path = node.get("path") or ""
    if source_tree == "<absolute>":
        return path
    if source_tree == "SOURCE_ROOT" or source_tree == "SRCROOT":
        return _xcode_join(project_dir, path)
    if source_tree in ["BUILT_PRODUCTS_DIR", "SDKROOT", "DEVELOPER_DIR"]:
        return None
    # "<group>" (the common case) and unknown trees resolve relative to the
    # enclosing group.
    return _xcode_join(prefix, path)

def _xcode_group_file_paths(objects, root_project, project_dir):
    # Walk the project's PBXGroup tree from `mainGroup`, accumulating the full
    # package-relative path of every file reference and versioned model group.
    # Xcode stores these nodes with a leaf `path` that is relative to the
    # enclosing group, so the full path only exists as the concatenation of the
    # group chain. Group directories are recorded too, so a reference given as
    # an anchor group plus a relative path (the newer `.xcconfig` reference
    # form) can be resolved.
    files = {}
    groups = {}
    header_nodes = []
    main_group = root_project.get("mainGroup")
    if main_group:
        _xcode_walk_group(objects, main_group, project_dir, project_dir, files, groups, header_nodes, {})
    return {"files": files, "groups": groups, "header_nodes": header_nodes, "additive": _xcode_additive_membership(objects, groups)}

def _xcode_additive_membership(objects, group_dirs):
    # Precompute, once for the whole project, which synchronized groups add
    # files to which target through an exception set. Scanning every object per
    # target would be quadratic on large projects.
    additive = {}
    for group_id, group in objects.items():
        if group.get("isa") != "PBXFileSystemSynchronizedRootGroup":
            continue
        base = group_dirs.get(group_id)
        if base == None:
            continue
        for exception_id in group.get("exceptions") or []:
            exception = objects.get(exception_id) or {}
            if exception.get("isa") != "PBXFileSystemSynchronizedBuildFileExceptionSet":
                continue
            target_name = (objects.get(exception.get("target")) or {}).get("name") or ""
            files = exception.get("membershipExceptions") or []
            if not target_name or not files:
                continue
            entry = {"group_id": group_id, "base": base, "relatives": files}
            if target_name in additive:
                additive[target_name].append(entry)
            else:
                additive[target_name] = [entry]
    return additive

def _xcode_walk_group(objects, group_id, prefix, project_dir, files, groups, header_nodes, seen):
    if group_id == None or group_id in seen:
        return
    seen[group_id] = True
    group = objects.get(group_id) or {}
    base = _xcode_node_dir(prefix, project_dir, group)
    if base == None:
        return
    groups[group_id] = base
    if group.get("isa") == "XCVersionGroup":
        files[group_id] = base
    elif group.get("isa") == "PBXFileSystemSynchronizedRootGroup":
        header_nodes.append((group_id, base))
    for child_id in group.get("children") or []:
        child = objects.get(child_id) or {}
        isa = child.get("isa") or ""
        if isa in ["PBXGroup", "PBXVariantGroup", "XCVersionGroup", "PBXFileSystemSynchronizedRootGroup"]:
            _xcode_walk_group(objects, child_id, base, project_dir, files, groups, header_nodes, seen)
        elif isa == "PBXFileReference":
            resolved = _xcode_node_dir(base, project_dir, child)
            if resolved:
                files[child_id] = resolved
                if _xcode_is_header(resolved):
                    header_nodes.append((None, resolved))

def _xcode_glob_match(pattern, text):
    # fnmatch-style match where `*` matches any run of characters (including
    # `/`) and `?` matches a single character. Backs the
    # `EXCLUDED_SOURCE_FILE_NAMES` / `INCLUDED_SOURCE_FILE_NAMES` build settings.
    p = 0
    t = 0
    star = -1
    star_t = 0
    plen = len(pattern)
    tlen = len(text)
    for _ in range(plen + tlen + tlen + 2):
        if p >= plen and t >= tlen:
            return True
        if p < plen and t < tlen and (pattern[p] == text[t] or pattern[p] == "?"):
            p += 1
            t += 1
        elif p < plen and pattern[p] == "*":
            star = p
            star_t = t
            p += 1
        elif star >= 0:
            p = star + 1
            star_t += 1
            t = star_t
        else:
            return False
    return p >= plen and t >= tlen

def _xcode_matches_any(patterns, path, base):
    for pattern in patterns:
        if _xcode_glob_match(pattern, base) or _xcode_glob_match(pattern, path):
            return True
    return False

def _xcode_filter_excluded_files(files, settings):
    # Drop build files matched by `EXCLUDED_SOURCE_FILE_NAMES` unless
    # `INCLUDED_SOURCE_FILE_NAMES` matches them back in. Patterns match against
    # both the file's basename and its package-relative path, mirroring how
    # Xcode filters per-platform source variants out of a target.
    excluded = _xcode_setting_to_list(settings.get("EXCLUDED_SOURCE_FILE_NAMES"))
    if not excluded:
        return files
    included = _xcode_setting_to_list(settings.get("INCLUDED_SOURCE_FILE_NAMES"))
    out = []
    for path in files:
        base = _basename(path)
        if _xcode_matches_any(excluded, path, base) and not _xcode_matches_any(included, path, base):
            continue
        out.append(path)
    return out

def _xcode_filter_excluded_sources(sources, settings):
    return _xcode_filter_excluded_files(sources, settings)

_XCODE_SOURCE_EXTS = [".swift", ".m", ".mm", ".c", ".cc", ".cpp", ".cxx", ".c++", ".S"]
_XCODE_HEADER_EXTS = [".h", ".hh", ".hpp", ".ipp", ".hxx"]
_XCODE_SYNCED_NON_RESOURCE_EXTS = [".entitlements", ".modulemap", ".map", ".apinotes", ".pch", ".pch++", ".h++", ".hp", ".s", ".asm", ".metal", ".proto", ".tbd"]
_XCODE_SYNCED_NON_RESOURCE_CONTAINERS = [".docc", ".framework", ".xcdatamodel", ".xcframework", ".xcodeproj", ".xcworkspace"]

def _xcode_is_source(path):
    for ext in _XCODE_SOURCE_EXTS:
        if _ends_with(path, ext):
            return True
    return False

def _xcode_is_header(path):
    for ext in _XCODE_HEADER_EXTS:
        if _ends_with(path, ext):
            return True
    return False

def _xcode_is_asset_catalog(path):
    return _ends_with(path, ".xcassets") or _ends_with(path, ".icon")

def _xcode_is_intent_definition(path):
    return _ends_with(path, ".intentdefinition")

def _xcode_is_excluded_source_path(path):
    # Skip Xcode-derived and preview paths that live next to sources.
    lower = path.lower()
    for needle in ["/.build/", "/build/", "preview content", ".swiftpm/"]:
        if needle in lower:
            return True
    return False

def _xcode_is_dependency_tree_path(path):
    # A path inside a dependency, package-manager, or generated tree, rather than
    # a first-party manifest. Discovering local Swift packages ignores these so a
    # project's own build artifacts or vendored checkouts are not mistaken for
    # workspace-local packages and fed to `swift package dump-package`.
    lower = "/" + path.lower()
    for needle in ["/.struo/", "/checkouts/", "/pods/", "/carthage/", "/node_modules/", "/vendor/", "/.git/", "/deriveddata/"]:
        if needle in lower:
            return True
    return False

def _xcode_synced_exceptions(objects, group, target_name, base):
    # Collect the package-relative paths a synchronized group excludes from the
    # target named `target_name`. A membership exception path is relative to the
    # group directory (a leading slash still means group-relative), so it is
    # joined onto the group base.
    excluded = {}
    for exception_id in group.get("exceptions") or []:
        exception = objects.get(exception_id) or {}
        if exception.get("isa") != "PBXFileSystemSynchronizedBuildFileExceptionSet":
            continue
        exception_target = objects.get(exception.get("target")) or {}
        if (exception_target.get("name") or "") != target_name:
            continue
        for relative in exception.get("membershipExceptions") or []:
            trimmed = relative[1:] if relative.startswith("/") else relative
            excluded[_xcode_join(base, trimmed)] = True
    return excluded

def _xcode_path_excluded(path, excluded):
    if path in excluded:
        return True
    # An exception may name a directory; exclude everything beneath it.
    for prefix in excluded:
        if path.startswith(prefix + "/"):
            return True
    return False

def _xcode_classify_synced_path(path, base, buckets, explicit_folders):
    if _xcode_is_excluded_source_path(path):
        return
    for folder in explicit_folders:
        if path == folder or path.startswith(folder + "/"):
            buckets["resources"].append(folder)
            buckets["structured_resources"].append(folder)
            return
    # The glob yields files, but an outer wrapper determines the route for
    # everything beneath it, regardless of nested extensions.
    start = len(base) + 1 if base and path.startswith(base + "/") else 0
    end = start
    for part in path[start:].split("/"):
        end += len(part)
        lower = part.lower()
        if lower == ".git" or any([lower.endswith(ext) for ext in _XCODE_SYNCED_NON_RESOURCE_CONTAINERS]):
            return
        if _xcode_is_asset_catalog(part):
            buckets["asset_catalogs"].append(path[:end])
            return
        if any([part.endswith(ext) for ext in [".bundle", ".help", ".nib", ".rtfd", ".xcdatamodeld"]]):
            buckets["resources"].append(path[:end])
            if part.endswith(".rtfd"):
                buckets["structured_resources"].append(path[:end])
            return
        end += 1
    if _xcode_is_intent_definition(path):
        buckets["intent_definitions"].append(path)
    elif _xcode_is_source(path):
        buckets["sources"].append(path)
    elif path.endswith(".metal") and "metal_sources" in buckets:
        buckets["metal_sources"].append(path)
    elif _xcode_is_header(path):
        buckets["headers"].append(path)
    else:
        if path.endswith(".C") or path.endswith(".H"):
            return
        lower = path.lower()
        if not any([lower.endswith(ext) for ext in _XCODE_SYNCED_NON_RESOURCE_EXTS]):
            buckets["resources"].append(path)

def _xcode_synced_group_files(ctx, objects, target, project_dir, path_maps, group_walk_cache = None):
    # Xcode 16+ file-system synchronized root groups: every file under the group
    # directory is a member of the owning target, minus the files a membership
    # exception set removes from that target. An exception set that names a
    # target which does not own the group instead adds those files to that
    # target, which is how a shared source directory is compiled into several
    # targets. Enumerate and classify both. The group directory comes from the
    # tree walk so a group nested under other groups resolves to its full path.
    # `group_walk_cache`, when supplied, memoises the `glob([base + "/**"])`
    # result by group root so a project with 100+ synced groups walks each root
    # once across every target it belongs to rather than N times per target
    # visit. Cache omitted defaults to the original one-glob-per-visit path.
    group_dirs = path_maps["groups"]
    buckets = {"sources": [], "metal_sources": [], "headers": [], "resources": [], "structured_resources": [], "asset_catalogs": [], "intent_definitions": []}
    target_name = target.get("name") or ""
    owned = {}
    for group_id in target.get("fileSystemSynchronizedGroups") or []:
        owned[group_id] = True
        group = objects.get(group_id) or {}
        base = group_dirs.get(group_id)
        if base == None:
            continue
        base = _xcode_workspace_relative(base)
        excluded = _xcode_synced_exceptions(objects, group, target_name, base)
        explicit_folders = [_xcode_join(base, relative) for relative in group.get("explicitFolders") or []]
        for path in explicit_folders + _xcode_synced_group_walk(base, group_walk_cache):
            if _xcode_path_excluded(path, excluded):
                continue
            _xcode_classify_synced_path(path, base, buckets, explicit_folders)

    # Additive membership from synchronized groups owned by other targets,
    # looked up from the precomputed map keyed by target.
    for entry in path_maps["additive"].get(target_name) or []:
        if entry["group_id"] in owned:
            continue
        group = objects.get(entry["group_id"]) or {}
        base = _xcode_workspace_relative(entry["base"])
        explicit_folders = [_xcode_join(base, relative) for relative in group.get("explicitFolders") or []]
        for relative in entry["relatives"]:
            trimmed = relative[1:] if relative.startswith("/") else relative
            candidate = _xcode_join(base, trimmed)
            if host_path_exists(_xcode_abs(candidate)):
                _xcode_classify_synced_path(candidate, base, buckets, explicit_folders)

    return {
        "sources": _unique(buckets["sources"]),
        "metal_sources": _unique(buckets["metal_sources"]),
        "headers": _unique(buckets["headers"]),
        "resources": _unique(buckets["resources"]),
        "structured_resources": _unique(buckets["structured_resources"]),
        "asset_catalogs": _unique(buckets["asset_catalogs"]),
        "intent_definitions": _unique(buckets["intent_definitions"]),
    }

def _xcode_synced_group_walk(base, cache):
    if base.startswith("/") or base == ".." or base.startswith("../"):
        return []
    if cache != None and base in cache:
        return cache[base]
    escaped = "".join(["[" + ch + "]" if ch in "[]*?" else ch for ch in base.elems()])
    files = glob([escaped + "/**" if escaped else "**"], workspace_relative = True)
    if cache != None:
        cache[base] = files
    return files

def _xcode_synced_project_headers(objects, path_maps, group_walk_cache):
    ordered = []
    synced_names = {}
    for group_id, base in path_maps["header_nodes"]:
        if group_id == None:
            header = _xcode_workspace_input_path(base)
            if header and not header.startswith("../") and host_path_exists(_xcode_abs(header)):
                ordered.append((_hmap_key(_basename(header)), header))
            continue
        base = _xcode_workspace_relative(base)
        group = objects.get(group_id) or {}
        explicit_folders = [_xcode_join(base, relative) for relative in group.get("explicitFolders") or []]
        buckets = {"headers": [], "resources": [], "structured_resources": [], "asset_catalogs": []}
        for path in _xcode_synced_group_walk(base, group_walk_cache):
            if _xcode_is_header(path):
                _xcode_classify_synced_path(path, base, buckets, explicit_folders)
        for header in buckets["headers"]:
            key = _hmap_key(_basename(header))
            synced_names[key] = True
            ordered.append((key, header))
    # Classic lookup stays unchanged except where it competes with a
    # synchronized header. The first matching file in project order wins.
    return _unique([path for key, path in ordered if key in synced_names])

def _xcode_build_file_matches_platform(build_file, platform):
    # A PBXBuildFile can be scoped to platforms (for example an AppKit link
    # entry filtered to macOS in a multi-platform target). An entry with
    # filters belongs to the build only when the current platform is listed.
    filters = build_file.get("platformFilters") or []
    single = build_file.get("platformFilter") or ""
    if single and single not in filters:
        filters = filters + [single]
    if not filters or not platform:
        return True
    aliases = {"xros": "visionos"}
    wanted = aliases.get(platform) or platform
    for token in filters:
        if (aliases.get(token) or token) == wanted:
            return True
    return False

# Xcode compiles a source by its file type, which an explicit type in the
# project overrides regardless of the file's extension.
_XCODE_CLANG_FILE_TYPE_LANGUAGES = {
    "sourcecode.c.c": "c",
    "sourcecode.c.objc": "objective-c",
    "sourcecode.cpp.cpp": "c++",
    "sourcecode.cpp.objcpp": "objective-c++",
}

def _xcode_extension_clang_language(path):
    for extension, language in [(".mm", "objective-c++"), (".m", "objective-c"), (".c", "c"), (".cc", "c++"), (".cpp", "c++"), (".cxx", "c++")]:
        if _ends_with(path, extension):
            return language
    return ""

def _xcode_classic_phase_path(ctx, file_paths, ref_id, file_ref, project_dir, subs, resource = False):
    if file_paths.get(ref_id):
        return file_paths[ref_id]
    authored = file_ref.get("path")
    if not authored or file_ref.get("isa") != "PBXFileReference" or file_ref.get("sourceTree") not in ["SOURCE_ROOT", "SRCROOT"]:
        return _xcode_file_ref_path(ctx, file_ref)
    # Expand roots as absolute paths so an authored root isn't anchored twice.
    path = _xcode_resolve_vars(authored, subs)
    if not path or "$(" in path or "${" in path:
        return ""
    if not path.startswith("/"):
        source_root = subs.get("SRCROOT") or ""
        if ("$(" in authored or "${" in authored) and source_root.startswith("/") and _xcode_workspace_relative(source_root).startswith("/"):
            return authored
        normalized = _xcode_normalize_path(path)
        if normalized.startswith(".struo/out/"):
            return normalized
        path = _xcode_workspace_relative(_xcode_join(project_dir, path))
        # Escapes keep their legacy spelling for package-relative consumers.
        return authored if path == ".." or path.startswith("../") or path.startswith("/") else path
    if authored == path:
        return authored
    if resource and path.rstrip("/").endswith(".bundle") and ("$(" in authored or "${" in authored):
        # The bundle pipeline filters the expanded spelling before resolving symlinks.
        return authored
    normalized = _xcode_workspace_relative(_xcode_normalize_path(path))
    return authored if normalized.startswith("/") else normalized

def _xcode_phase_path_included(path, phase_filter):
    if not phase_filter:
        return True
    if "$(" in path or "${" in path:
        path = _xcode_script_path(path, phase_filter["subs"])
    base = _basename(path)
    return not _xcode_matches_any(phase_filter["excluded"], path, base) or _xcode_matches_any(phase_filter["included"], path, base)

def _xcode_filter_classic_phase_path(ctx, path, ref_id, file_ref, file_paths, phase_filter):
    legacy = file_paths.get(ref_id) or _xcode_file_ref_path(ctx, file_ref)
    return path if _xcode_phase_path_included(legacy, phase_filter) else ""

def _xcode_classic_phase_files(ctx, objects, target, file_paths, platform = "", project_dir = "", subs = {}, phase_filter = None):
    # Classic projects list PBXBuildFile entries per phase. Resolve each back
    # to its PBXFileReference's full package-relative path (through the group
    # tree), falling back to the leaf path when the reference is not rooted in
    # a group (for example an SDK framework).
    sources = []
    metal_sources = []
    headers = []
    exported_headers = []
    private_visibility_headers = []
    resources = []
    structured_resources = []
    asset_catalogs = []
    intent_definitions = []
    frameworks = []
    sdk_dylibs = []
    source_flags = {}
    source_languages = {}
    vendored_archives = []
    for phase_id in target.get("buildPhases") or []:
        phase = objects.get(phase_id) or {}
        isa = phase.get("isa") or ""
        for build_file_id in phase.get("files") or []:
            build_file = objects.get(build_file_id) or {}
            if not _xcode_build_file_matches_platform(build_file, platform):
                continue
            file_ref_id = build_file.get("fileRef")
            file_ref = objects.get(file_ref_id) or {}
            if isa == "PBXSourcesBuildPhase" and file_ref.get("isa") == "PBXVariantGroup":
                candidates = []
                for child_id in file_ref.get("children") or []:
                    child = objects.get(child_id) or {}
                    legacy = file_paths.get(child_id) or _xcode_file_ref_path(ctx, child)
                    if _xcode_is_intent_definition(legacy):
                        candidates.append({"name": child.get("name") or "", "id": child_id})
                selected = None
                for candidate in candidates:
                    if candidate["name"] == "Base":
                        selected = candidate
                        break
                if not selected and candidates:
                    selected = candidates[0]
                if selected:
                    child_id = selected["id"]
                    child = objects[child_id]
                    path = _xcode_classic_phase_path(ctx, file_paths, child_id, child, project_dir, subs)
                    path = _xcode_filter_classic_phase_path(ctx, path, child_id, child, file_paths, phase_filter)
                    if path:
                        intent_definitions.append(path)
                continue
            if isa == "PBXResourcesBuildPhase" and file_ref.get("isa") == "PBXVariantGroup":
                for child_id in file_ref.get("children") or []:
                    child = objects.get(child_id) or {}
                    child_path = _xcode_classic_phase_path(ctx, file_paths, child_id, child, project_dir, subs, resource = True)
                    child_path = _xcode_filter_classic_phase_path(ctx, child_path, child_id, child, file_paths, phase_filter)
                    if not child_path:
                        continue
                    if _xcode_is_asset_catalog(file_paths.get(child_id) or _xcode_file_ref_path(ctx, child)):
                        asset_catalogs.append(child_path)
                    else:
                        resources.append(child_path)
                continue
            if isa in ["PBXSourcesBuildPhase", "PBXResourcesBuildPhase", "PBXHeadersBuildPhase"]:
                path = _xcode_classic_phase_path(ctx, file_paths, file_ref_id, file_ref, project_dir, subs, resource = isa == "PBXResourcesBuildPhase")
                path = _xcode_filter_classic_phase_path(ctx, path, file_ref_id, file_ref, file_paths, phase_filter)
            else:
                path = file_paths.get(file_ref_id) or _xcode_file_ref_path(ctx, file_ref)
            if not path:
                continue
            if isa == "PBXSourcesBuildPhase":
                if file_ref.get("isa") == "XCVersionGroup" and path.endswith(".xcdatamodeld"):
                    resources.append(path)
                elif _xcode_is_intent_definition(path):
                    intent_definitions.append(path)
                elif path.endswith(".metal"):
                    metal_sources.append(path)
                elif _xcode_is_source(path):
                    sources.append(path)
                    language = _XCODE_CLANG_FILE_TYPE_LANGUAGES.get(file_ref.get("explicitFileType") or "")
                    if language and _xcode_extension_clang_language(path) and language != _xcode_extension_clang_language(path):
                        source_languages[path] = language
                    compiler_flags = _xcode_setting_to_list((build_file.get("settings") or {}).get("COMPILER_FLAGS"))
                    if compiler_flags:
                        source_flags[path] = compiler_flags
                elif _xcode_is_header(path):
                    headers.append(path)
            elif isa == "PBXResourcesBuildPhase":
                if file_ref.get("sourceTree") == "BUILT_PRODUCTS_DIR":
                    continue
                if _xcode_is_asset_catalog(file_paths.get(file_ref_id) or _xcode_file_ref_path(ctx, file_ref)):
                    asset_catalogs.append(path)
                else:
                    resources.append(path)
                    file_type = file_ref.get("explicitFileType") or file_ref.get("lastKnownFileType") or ""
                    if not file_type:
                        resource_path = _xcode_resolve_vars(path, subs).rstrip("/")
                        if resource_path and not any([resource_path.endswith(suffix) for suffix in _XCODE_IMPLICIT_RESOURCE_BUNDLES]) and host_path_exists(_xcode_abs(resource_path) + "/."):
                            file_type = "folder"
                    if file_type.startswith("folder") or ((file_type == "wrapper" or file_type.startswith("wrapper.")) and file_type not in _XCODE_PROCESSED_WRAPPER_TYPES):
                        structured_resources.append(path)
            elif isa == "PBXHeadersBuildPhase":
                headers.append(path)
                attributes = _xcode_setting_to_list((build_file.get("settings") or {}).get("ATTRIBUTES"))
                if "Public" in attributes:
                    exported_headers.append(path)
                elif "Private" in attributes:
                    private_visibility_headers.append(path)
            elif isa == "PBXFrameworksBuildPhase":
                # Only SDK / system frameworks (sourceTree = SDKROOT or
                # DEVELOPER_DIR) become sdk_frameworks. Framework products
                # from other targets (sourceTree = BUILT_PRODUCTS_DIR) are
                # wired through deps, not as SDK frameworks.
                source_tree = file_ref.get("sourceTree") or ""
                if source_tree not in ["SDKROOT", "DEVELOPER_DIR"]:
                    # A static archive checked into the project links like a
                    # source input; products of other targets come through deps.
                    if source_tree != "BUILT_PRODUCTS_DIR" and _ends_with(path, ".a") and host_file_exists(_xcode_abs(path)):
                        vendored_archives.append(path)
                    continue
                name = file_ref.get("name") or _basename(path)
                if _ends_with(name, ".framework"):
                    frameworks.append(name[:len(name) - len(".framework")])
                elif _ends_with(name, ".tbd"):
                    dylib = name[:len(name) - len(".tbd")]
                    if dylib.startswith("lib"):
                        dylib = dylib[len("lib"):]
                    if dylib:
                        sdk_dylibs.append(dylib)
    return {
        "sources": _unique(sources),
        "metal_sources": _unique(metal_sources),
        "headers": _unique(headers),
        "exported_headers": _unique(exported_headers),
        "private_visibility_headers": _unique(private_visibility_headers),
        "resources": _unique(resources),
        "structured_resources": _unique(structured_resources),
        "asset_catalogs": _unique(asset_catalogs),
        "intent_definitions": _unique(intent_definitions),
        "frameworks": _unique(frameworks),
        "sdk_dylibs": _unique(sdk_dylibs),
        "source_flags": source_flags,
        "source_languages": source_languages,
        "vendored_archives": _unique(vendored_archives),
    }

def _xcode_target_files(ctx, objects, target, file_paths, project_dir, path_maps, subs, platform = "", group_walk_cache = None, phase_filter = None):
    classic = _xcode_classic_phase_files(ctx, objects, target, file_paths, platform, project_dir = project_dir, subs = subs, phase_filter = phase_filter)
    synced = _xcode_synced_group_files(ctx, objects, target, project_dir, path_maps, group_walk_cache = group_walk_cache)
    if phase_filter:
        synced = {kind: [path for path in paths if _xcode_phase_path_included(path, phase_filter)] for kind, paths in synced.items()}
    project_header_dirs = []
    for path in file_paths.values():
        if _xcode_is_header(path) and _parent_dir(path):
            project_header_dirs.append(_parent_dir(path))
    return {
        "sources": _unique(classic["sources"] + synced["sources"]),
        "metal_sources": _unique(classic["metal_sources"] + synced["metal_sources"]),
        "headers": _unique(classic["headers"] + synced["headers"]),
        "exported_headers": _unique(classic["exported_headers"] + synced["headers"]),
        "private_visibility_headers": classic["private_visibility_headers"],
        "resources": _unique(classic["resources"] + synced["resources"]),
        "structured_resources": _unique(classic["structured_resources"] + synced["structured_resources"]),
        "phase_resources": {path: True for path in classic["resources"]},
        "asset_catalogs": _unique(classic["asset_catalogs"] + synced["asset_catalogs"]),
        "intent_definitions": _unique(classic["intent_definitions"] + synced["intent_definitions"]),
        "frameworks": classic["frameworks"],
        "sdk_dylibs": classic["sdk_dylibs"],
        "source_flags": classic["source_flags"],
        "source_languages": classic["source_languages"],
        "vendored_archives": classic["vendored_archives"],
        "project_header_dirs": _unique(project_header_dirs),
    }

def _xcode_workspace_relative(path):
    root = _xcode_workspace_root()
    if root and path == root[:-1]:
        return ""
    if root and path.startswith(root):
        return path[len(root):]
    return path

def _xcode_workspace_input_path(path):
    relative = _xcode_workspace_relative(path)
    if not relative or relative.startswith("/"):
        return ""
    return relative

def _xcode_target_input_path(ctx, path):
    path = _xcode_workspace_input_path(path)
    package = ctx["label"]["package"]
    if not package or not path or path == package or path.startswith("."):
        return path
    if path.startswith(package + "/"):
        return path[len(package) + 1:]

    # Projects reach sibling directories with `../`. Express those paths
    # relative to the package, the form `glob` and `_package_relative` resolve.
    package_parts = package.split("/")
    path_parts = path.split("/")
    common = 0
    for index in range(min(len(package_parts), len(path_parts))):
        if package_parts[index] != path_parts[index]:
            break
        common = index + 1
    return "/".join([".."] * (len(package_parts) - common) + path_parts[common:])

def _xcode_lowered_attrs(ctx, attrs, kind, absolute_resource_bundles = {}):
    # Apple libraries and frameworks consume their authored map relative to
    # the workspace; system module inputs are relative to the target package.
    if kind == "apple_system_module":
        if attrs.get("modulemap"):
            attrs["modulemap"] = _xcode_target_input_path(ctx, attrs["modulemap"])
        if attrs.get("headers"):
            package = ctx["label"]["package"]
            headers = []
            for path in attrs["headers"]:
                relative = _xcode_target_input_path(ctx, path)
                # A bare dot prefix denotes a workspace path to _package_relative.
                if package and not path.startswith(".") and path.startswith(package + "/") and relative.startswith("."):
                    relative = "../" + _basename(package) + "/" + relative
                headers.append(relative)
            attrs["headers"] = headers
    for key in ["bridging_header", "prefix_header", "info_plist", "entitlements"]:
        if attrs.get(key):
            attrs[key] = _xcode_target_input_path(ctx, attrs[key])
    for key in [
        "exported_header_dirs",
        "exported_headers",
        "private_header_dirs",
        "_xcode_header_input_dirs",
        "modulemap_headers",
        "auxiliary_modulemaps",
        "asset_catalogs",
        "resources",
        "structured_resources",
    ]:
        if attrs.get(key):
            lowered = []
            for path in attrs[key]:
                if key in ["resources", "structured_resources"] and path in absolute_resource_bundles:
                    lowered.append(path)
                elif key == "private_header_dirs" and path and path == ctx["label"]["package"]:
                    # A bare dot means the workspace to _package_relative, not this package.
                    lowered.append("../" + _basename(path))
                else:
                    lowered.append(_xcode_target_input_path(ctx, path))
            attrs[key] = lowered
    if attrs.get("per_source_clang_flags"):
        attrs["per_source_clang_flags"] = {
            _xcode_target_input_path(ctx, path): flags
            for path, flags in attrs["per_source_clang_flags"].items()
        }
    return attrs

def _xcode_script_path(value, subs):
    path = _xcode_resolve_vars(value or "", subs)
    if not path or "$(" in path or "${" in path:
        return ""
    # Xcode resolves relative script input and output paths against `SRCROOT`.
    source_root = str(subs.get("SRCROOT") or "")
    if not path.startswith("/") and not _apple_is_toolchain_text(path) and source_root.startswith("/"):
        path = source_root + "/" + path
    return _xcode_workspace_relative(_xcode_normalize_path(path))

def _xcode_is_dsym_bundle_path(path, subs):
    # Struo never writes symbol bundles, and Xcode runs script phases whose
    # inputs are missing, so a dSYM input must not become a declared input.
    bundle = _xcode_script_path("$(DWARF_DSYM_FOLDER_PATH)/$(DWARF_DSYM_FILE_NAME)", subs)
    return bool(bundle) and (path == bundle or path.startswith(bundle + "/"))

def _xcode_shell_phase_paths(phase, paths_key, file_lists_key, subs, unresolved = None, missing_lists = None, list_entries = None):
    paths = []
    for value in phase.get(paths_key) or []:
        path = _xcode_script_path(value, subs)
        if path:
            paths.append(path)
        elif unresolved != None:
            unresolved.append(value)
    for value in phase.get(file_lists_key) or []:
        resolved = _xcode_resolve_vars(value, subs)
        if "$(" in resolved or "${" in resolved:
            continue
        file_list = _xcode_script_path(value, subs)
        if not file_list or not host_file_exists(_xcode_abs(file_list)):
            if missing_lists == None:
                fail("Xcode script file list does not exist: " + (file_list or value))
            missing_lists.append(file_list or value)
            continue
        entries = []
        for line in host_file_read(_xcode_abs(file_list)).split("\n"):
            entry = line.strip()
            if not entry or entry.startswith("#"):
                continue
            path = _xcode_script_path(entry, subs)
            if path:
                entries.append(path)
            elif unresolved != None:
                unresolved.append(entry)
        paths.extend(entries)
        if list_entries != None:
            list_entries[file_list] = entries
    return _unique(paths)

def _xcode_xml_attribute(text, name):
    marker = name + '="'
    start = text.find(marker)
    if start < 0:
        return ""
    start += len(marker)
    end = text.find('"', start)
    return text[start:end] if end >= 0 else ""

def _xcode_plist_string(text, key):
    marker = "<key>" + key + "</key>"
    start = text.find(marker)
    if start < 0:
        return ""
    remainder = text[start + len(marker):]
    opening = remainder.find("<string>")
    if opening < 0:
        return ""
    opening += len("<string>")
    closing = remainder.find("</string>", opening)
    return remainder[opening:closing] if closing >= 0 else ""

def _xcode_current_datamodel_contents(model, files = None, file_contents = None):
    contents = glob([model + "/**/contents"]) if files == None else [path for path in _xcode_package_files(model, files) if path.endswith("/contents")]
    if len(contents) <= 1:
        return contents
    marker = model + "/.xccurrentversion"
    if (marker not in file_contents) if file_contents != None else not host_file_exists(_xcode_abs(marker)):
        return []
    current = _xcode_plist_string(file_contents[marker] if file_contents != None else host_file_read(_xcode_abs(marker)), "_XCCurrentVersionName")
    selected = model + "/" + current + "/contents"
    return [selected] if current and selected in contents else []

def _xcode_datamodel_generated_outputs(contents, model_name, out_dir):
    model_header = contents.split("<entity")[0]
    language = _xcode_xml_attribute(model_header, "sourceLanguage")
    extension = ".swift" if language == "Swift" else ".m"
    names = []
    generated = []
    for entity in contents.split("<entity")[1:]:
        generation = _xcode_xml_attribute(entity, "codeGenerationType")
        name = _xcode_xml_attribute(entity, "name")
        if not name or not generation or name in names:
            continue
        names.append(name)
        if generation == "class":
            generated.append(name + "+CoreDataClass" + extension)
        if generation in ["class", "category"]:
            generated.append(name + "+CoreDataProperties" + extension)
    if not generated:
        return []
    generated.insert(0, model_name + "+CoreDataModel" + extension)
    if extension == ".m":
        with_headers = []
        for path in generated:
            base = path[:len(path) - len(extension)]
            with_headers.extend([base + ".h", path])
        generated = with_headers
    return [out_dir + "/" + path for path in generated]

def _xcode_datamodel_sources(ctx, resources, module_name, swift_version, target_name, files = None, contents = None):
    # `momc --action generate` is the same explicit source-generation action
    # used by Bazel's Apple rules. Derive its declared Swift outputs from the
    # versioned model metadata so the subsequent compiler action can consume
    # them without scanning an undeclared output directory.
    actions = []
    sources = []
    target_dir = ".struo/out/" + ((ctx["label"]["package"] + "/") if ctx["label"]["package"] else "") + _xcode_sanitized_target_name(target_name) + "/CoreData"
    for model in resources:
        if not model.endswith(".xcdatamodeld"):
            continue
        selected_contents = _xcode_current_datamodel_contents(model, files, contents)
        if not selected_contents:
            continue
        out_dir = target_dir + "/" + _xcode_sanitized_target_name(_basename(model))
        model_name = _basename(model)[:len(_basename(model)) - len(".xcdatamodeld")]
        text = contents[selected_contents[0]] if contents != None else host_file_read(_xcode_abs(selected_contents[0]))
        outputs = _xcode_datamodel_generated_outputs(text, model_name, out_dir)
        if not outputs:
            continue
        args = ["--action", "generate", "--module", module_name]
        if swift_version:
            args.extend(["--swift-version", swift_version])
        args.extend([model, out_dir])
        actions.append(_json_encode({"name": "Generate Core Data classes", "tool": "momc", "args": args, "inputs": [model], "outputs": outputs, "cacheable": True}))
        sources.extend(outputs)
    return {"actions": actions, "sources": _unique(sources)}

def _xcode_string_catalog_sources(ctx, resources, target_sources, settings, target_name):
    actions = []
    sources = []
    if _xcode_scalar(settings.get("STRING_CATALOG_GENERATE_SYMBOLS")).upper() != "YES" or not any([path.endswith(".swift") for path in target_sources]):
        return {"actions": actions, "sources": sources}
    out_dir = ".struo/out/" + ((ctx["label"]["package"] + "/") if ctx["label"]["package"] else "") + _xcode_sanitized_target_name(target_name) + "/StringSymbols"
    for catalog in _unique(resources):
        if not catalog.endswith(".xcstrings") or any([part.endswith(".lproj") for part in catalog.split("/")[:-1]]):
            continue
        stem = _basename(catalog)[:-len(".xcstrings")]
        output = out_dir + "/GeneratedStringSymbols_" + stem + ".swift"
        if output in sources:
            fail(ctx["label"]["id"] + ": cannot generate string symbols for multiple " + _basename(catalog) + " catalogs in the same target")
        args = ["generate-symbols", "--language", "swift", "--output-directory", out_dir, catalog]
        actions.append(_json_encode({"id": "string-symbols:" + catalog, "name": "Generate string symbols · " + _basename(catalog), "tool": "xcstringstool", "args": args, "inputs": [catalog], "outputs": [output], "cacheable": True}))
        sources.append(output)
    return {"actions": actions, "sources": sources}

# The Swift files `intentbuilderc generate -language Swift` writes for an
# intent definition, without running it: one per intent that is not a system
# intent, one per enum that generates a header, and one per custom type.
def _xcode_intent_generated_files(definition):
    model = _apple_plist_file(definition)
    if model.get("INIntentDefinitionManualCodegen") == True:
        return []
    names = [intent["INIntentName"] + "Intent" for intent in model.get("INIntents") or [] if intent.get("INIntentType") != "System"]
    names += [enum["INEnumName"] for enum in model.get("INEnums") or [] if enum.get("INEnumGeneratesHeader") == True]
    names += [kind["INTypeName"] for kind in model.get("INTypes") or []]
    return [name + ".swift" for name in names]

def _xcode_intent_sources(ctx, definitions, target_name):
    actions = []
    sources = []
    if not definitions:
        return {"actions": actions, "sources": sources}
    # With committed facts no Xcode runs during loading, so the outputs come
    # from the definition itself rather than from a dry run.
    intentbuilderc = "" if ctx.get("_xcode_facts") else host_command([host_which("xcrun"), "--find", "intentbuilderc"]).strip()
    target_dir = ".struo/out/" + ((ctx["label"]["package"] + "/") if ctx["label"]["package"] else "") + _xcode_sanitized_target_name(target_name) + "/Intents"
    for definition in definitions:
        stem = _basename(definition)
        if stem.endswith(".intentdefinition"):
            stem = stem[:len(stem) - len(".intentdefinition")]
        out_dir = target_dir + "/" + _xcode_sanitized_target_name(stem)
        outputs = []
        if intentbuilderc:
            dry_run = [intentbuilderc, "generate", "-input", _xcode_abs(definition), "-output", _xcode_abs(out_dir), "-language", "Swift", "-dryRun"]
            planned = [line.strip() for line in host_command(dry_run).split("\n")]
        else:
            planned = _xcode_intent_generated_files(_xcode_abs(definition))
        for output in planned:
            if output and output.endswith(".swift"):
                outputs.append(out_dir + "/" + _basename(output))
        if not outputs:
            fail(ctx["label"]["id"] + ": intentbuilderc did not declare generated Swift outputs for " + definition)
        args = ["generate", "-input", execution_path(definition), "-output", execution_path(out_dir), "-language", "Swift"]
        actions.append(_json_encode({"name": "Generate Intent classes", "tool": "intentbuilderc", "args": args, "inputs": [definition], "outputs": outputs, "cacheable": True}))
        sources.extend(outputs)
    return {"actions": actions, "sources": _unique(sources)}

def _xcode_shell_script_phases(ctx, objects, target, subs, project_dir, target_name, output_name = ""):
    # Shell phases run in the native target's declared order. Dependency
    # analysis is safe to cache only when the project declares both sides of
    # the action contract and does not require the phase to run every time.
    actions = []
    prepackage_actions = []
    postbuild_actions = []
    after_sources = False
    generated_sources = []
    resource_inputs = []
    structured_resource_inputs = []
    bind = ctx["attr"].get("bind") or {}
    bindings = {}
    for key in ["*", target_name]:
        for phase_name, env in (bind.get(key) or {}).items():
            bindings[phase_name] = dict(bindings.get(phase_name) or {}, **env)
    artifact_tools = []
    workspace_root_path = _xcode_workspace_root()
    project_bundle = _basename(_xcode_project_path(ctx))
    project_name = project_bundle[:-len(".xcodeproj")] if project_bundle.endswith(".xcodeproj") else project_bundle
    target_build_dir = ".struo/out/" + ((ctx["label"]["package"] + "/") if ctx["label"]["package"] else "") + _xcode_sanitized_target_name(output_name or target_name)
    derived_dir = workspace_root_path + target_build_dir
    source_root = workspace_root()
    if project_dir:
        source_root = source_root + "/" + project_dir
    script_subs = dict(subs)
    if not script_subs.get("USER_LIBRARY_DIR"):
        for phase_id in target.get("buildPhases") or []:
            phase_text = str(objects.get(phase_id) or {})
            if "USER_LIBRARY_DIR" in phase_text:
                host_home = host_env("HOME")
                if host_home:
                    script_subs["USER_LIBRARY_DIR"] = host_home + "/Library"
                break
    script_subs["SRCROOT"] = source_root
    if "SOURCE_ROOT" not in script_subs:
        script_subs["SOURCE_ROOT"] = source_root
        script_subs[None] = subs.get(None, []) + ["SOURCE_ROOT"]
    script_subs["PROJECT_DIR"] = source_root
    script_subs["DERIVED_FILE_DIR"] = derived_dir
    script_subs["TARGET_BUILD_DIR"] = derived_dir
    script_subs["BUILT_PRODUCTS_DIR"] = derived_dir
    script_subs["CONFIGURATION_BUILD_DIR"] = derived_dir
    script_subs["BUILD_DIR"] = derived_dir
    script_subs["BUILD_ROOT"] = derived_dir
    script_subs["SYMROOT"] = derived_dir
    script_subs["DERIVED_FILES_DIR"] = derived_dir
    script_subs["DERIVED_SOURCES_DIR"] = derived_dir
    script_subs["TEMP_DIR"] = derived_dir + "/Intermediates"
    script_subs["OBJROOT"] = derived_dir + "/Intermediates"
    script_subs["PROJECT_TEMP_DIR"] = derived_dir + "/Intermediates"
    script_subs["TARGET_TEMP_DIR"] = derived_dir + "/Intermediates"
    script_subs["CONFIGURATION_TEMP_DIR"] = derived_dir + "/Intermediates"
    if not script_subs.get("DWARF_DSYM_FOLDER_PATH"):
        script_subs["DWARF_DSYM_FOLDER_PATH"] = "$(CONFIGURATION_BUILD_DIR)"
    if not script_subs.get("DWARF_DSYM_FILE_NAME"):
        script_subs["DWARF_DSYM_FILE_NAME"] = "$(FULL_PRODUCT_NAME).dSYM"
    developer_dir = ctx["attr"].get("xcode_developer_dir") or ""
    if not developer_dir and "/Platforms/" in (script_subs.get("SDKROOT") or ""):
        developer_dir = script_subs["SDKROOT"].split("/Platforms/")[0]
    if not developer_dir:
        developer_dir = script_subs.get("DEVELOPER_DIR") or host_env("DEVELOPER_DIR") or ""
    if developer_dir:
        script_subs["DEVELOPER_DIR"] = developer_dir
        if not script_subs.get("TOOLCHAIN_DIR"):
            script_subs["TOOLCHAIN_DIR"] = developer_dir.rstrip("/") + "/Toolchains/XcodeDefault.xctoolchain"
    if "CODE_SIGNING_ALLOWED" not in script_subs:
        script_subs["CODE_SIGNING_ALLOWED"] = "YES"
    if "EXPANDED_CODE_SIGN_IDENTITY_NAME" not in script_subs:
        script_subs["EXPANDED_CODE_SIGN_IDENTITY_NAME"] = script_subs.get("EXPANDED_CODE_SIGN_IDENTITY") or script_subs.get("CODE_SIGN_IDENTITY") or ""
    for phase_id in target.get("buildPhases") or []:
        phase = objects.get(phase_id) or {}
        if phase.get("isa") != "PBXShellScriptBuildPhase":
            if phase.get("isa") == "PBXSourcesBuildPhase":
                after_sources = True
            elif phase.get("isa") in ["PBXFrameworksBuildPhase", "PBXHeadersBuildPhase"]:
                actions.extend(prepackage_actions + postbuild_actions)
                prepackage_actions = []
                postbuild_actions = []
            elif phase.get("isa") in ["PBXResourcesBuildPhase", "PBXCopyFilesBuildPhase"]:
                prepackage_actions.extend(postbuild_actions)
                postbuild_actions = []
            continue
        if phase.get("runOnlyForDeploymentPostprocessing") == "1":
            continue
        script = phase.get("shellScript") or ""
        if type(script) == "list":
            script = "\n".join(script)
        if not script:
            continue
        unresolved_paths = []
        missing_lists = []
        list_entries = {}
        outputs = _xcode_shell_phase_paths(phase, "outputPaths", "outputFileListPaths", script_subs, unresolved_paths, missing_lists, list_entries)
        source_outputs = [path for path in outputs if _xcode_is_source(path)]
        link_outputs = [path for path in outputs if path.endswith(".a") or path.endswith(".dylib") or path.endswith(".o")]
        script_inputs = _xcode_shell_phase_paths(phase, "inputPaths", "inputFileListPaths", script_subs, unresolved_paths, missing_lists, list_entries)
        resource_folder = script_subs.get("UNLOCALIZED_RESOURCES_FOLDER_PATH") or ""
        resource_prefix = target_build_dir + "/" + resource_folder if resource_folder else ""
        if resource_prefix and ("cp " in script or "ditto " in script):
            for output in outputs:
                if output == resource_prefix or output.startswith(resource_prefix + "/"):
                    for input in script_inputs:
                        if _basename(input) == _basename(output) and input not in resource_inputs:
                            resource_inputs.append(input)
                            # Structured resources are directory roots; a copied
                            # file packaged that way lands inside a folder of its name.
                            if not host_file_exists(_xcode_abs(input)):
                                structured_resource_inputs.append(input)
        inputs = [path for path in script_inputs if not path.startswith("/") and not _apple_is_toolchain_text(path) and not _xcode_is_dsym_bundle_path(path, script_subs)]
        env = {}
        for key in script_subs:
            if key == None:
                continue
            resolved = _xcode_expand_setting(key, script_subs)
            if not resolved.startswith("$(") and not resolved.startswith("${"):
                env[key] = resolved
        env.update({
            "SRCROOT": script_subs["SRCROOT"],
            "PROJECT_DIR": script_subs["PROJECT_DIR"],
            "DERIVED_FILE_DIR": derived_dir,
            "TARGET_BUILD_DIR": derived_dir,
            "BUILT_PRODUCTS_DIR": derived_dir,
            "TARGET_NAME": target_name,
            "PRODUCT_NAME": script_subs.get("PRODUCT_NAME") or target_name,
            "PROJECT": project_name,
            "PROJECT_NAME": project_name,
            "CONFIGURATION": script_subs.get("CONFIGURATION") or "Debug",
            "ACTION": "build",
        })
        for key in ["PATH", "HOME", "TMPDIR", "LANG", "LC_ALL", "USER", "LOGNAME", "DEVELOPER_DIR"]:
            if not env.get(key):
                value = host_env(key)
                if value:
                    env[key] = value
        direct_inputs = _xcode_shell_phase_paths(phase, "inputPaths", "", script_subs)
        direct_outputs = _xcode_shell_phase_paths(phase, "outputPaths", "", script_subs)
        for index, path in enumerate(direct_inputs):
            env["SCRIPT_INPUT_FILE_" + str(index)] = path if path.startswith("/") or _apple_is_toolchain_text(path) else workspace_root_path + path
        env["SCRIPT_INPUT_FILE_COUNT"] = str(len(direct_inputs))
        file_lists = []
        resolved_lists = {}
        unresolved_file_lists = []
        external_file_list = False
        for direction, key in [("INPUT", "inputFileListPaths"), ("OUTPUT", "outputFileListPaths")]:
            for value in phase.get(key) or []:
                resolved = _xcode_resolve_vars(value, script_subs)
                if "$(" in resolved or "${" in resolved:
                    unresolved_file_lists.append(resolved)
                    external_file_list = True
            lists = [_xcode_script_path(value, script_subs) for value in (phase.get(key) or [])]
            env["SCRIPT_" + direction + "_FILE_LIST_COUNT"] = str(len(lists))
            for index, path in enumerate(lists):
                if path in list_entries:
                    resolved_lists["SCRIPT_" + direction + "_FILE_LIST_" + str(index)] = list_entries[path]
                if path and not path.startswith("/") and path not in missing_lists:
                    file_lists.append(path)
                else:
                    external_file_list = True
        for index, path in enumerate(direct_outputs):
            env["SCRIPT_OUTPUT_FILE_" + str(index)] = path if path.startswith("/") else workspace_root_path + path
        env["SCRIPT_OUTPUT_FILE_COUNT"] = str(len(direct_outputs))
        # Xcode hands scripts absolute paths. Spelling the checkout through the
        # execution root keeps the graph and action keys the same in every
        # checkout, and the value still resolves to an absolute path at launch.
        if workspace_root():
            for key, value in list(env.items()):
                env[key] = _apple_rebase_build_value(value, workspace_root(), execution_path(""))
        phase_tools = bindings.get(phase.get("name") or "Run Script", {})
        artifact_tools.extend(phase_tools.values())
        action = {
            "id": phase_id,
            "build_dir": target_build_dir,
            "name": phase.get("name") or "Run Script",
            "shell": phase.get("shellPath") or host_which("sh"),
            "script": script,
            "inputs": _unique(inputs + file_lists),
            "outputs": outputs,
            "unresolved_file_lists": unresolved_file_lists,
            "unresolved_paths": unresolved_paths,
            "cwd": project_dir,
            "env": env,
            # A dependency file can name reads that aren't in the declared inputs.
            "cacheable": (
                not phase.get("dependencyFile") and
                bool(inputs) and bool(outputs) and len(inputs) == len(script_inputs) and
                not unresolved_paths and not external_file_list and
                not [path for path in outputs if path.startswith("/")] and
                phase.get("alwaysOutOfDate") != "1" and phase.get("basedOnDependencyAnalysis") != "0"
            ),
        }
        if missing_lists:
            action["missing_file_lists"] = missing_lists
        if resolved_lists:
            action["resolved_file_lists"] = resolved_lists
        if phase_tools:
            action["artifact_tools"] = phase_tools
        encoded = _json_encode(action)
        if source_outputs or link_outputs or [path for path in outputs if path.endswith(".xcassets")]:
            actions.extend(prepackage_actions + postbuild_actions)
            prepackage_actions = []
            postbuild_actions = []
            actions.append(encoded)
        elif after_sources:
            postbuild_actions.append(encoded)
        else:
            actions.append(encoded)
        generated_sources.extend(source_outputs)
    return {
        "actions": actions,
        "prepackage_actions": prepackage_actions,
        "postbuild_actions": postbuild_actions,
        "sources": _unique(generated_sources),
        "resource_inputs": _unique(resource_inputs),
        "structured_resource_inputs": _unique(structured_resource_inputs),
        "artifact_tools": sorted(_unique(artifact_tools)),
    }

# ---------------------------------------------------------------------------
# Swift Package Manager dependencies
# ---------------------------------------------------------------------------

def _xcode_spm_package_refs(objects):
    # Map every package reference id to its identity, URL, and version
    # requirement. Local package references are recorded with their path.
    refs = {}
    for object_id, value in objects.items():
        isa = value.get("isa") or ""
        if isa == "XCRemoteSwiftPackageReference":
            url = value.get("repositoryURL") or ""
            refs[object_id] = {
                "kind": "remote",
                "identity": _swiftpm_identity_spelling(url),
                "url": url,
                "requirement": value.get("requirement") or {},
            }
        elif isa == "XCLocalSwiftPackageReference":
            path = value.get("relativePath") or ""
            refs[object_id] = {
                "kind": "local",
                "identity": _basename(path),
                "path": path,
                "requirement": {},
            }
    return refs

def _xcode_target_spm_products(objects, target, package_refs, linked_platform = ""):
    # Resolve package products declared directly on the target and products
    # linked through its Frameworks phase. Xcode uses both forms: extensions
    # frequently carry an `XCSwiftPackageProductDependency` only as a
    # `PBXBuildFile.productRef`.
    products = []
    product_ids = []
    if not linked_platform:
        product_ids.extend(target.get("packageProductDependencies") or [])
        for dependency_id in target.get("dependencies") or []:
            product_id = (objects.get(dependency_id) or {}).get("productRef")
            if product_id and product_id not in product_ids:
                product_ids.append(product_id)
    for phase_id in target.get("buildPhases") or []:
        phase = objects.get(phase_id) or {}
        if phase.get("isa") != "PBXFrameworksBuildPhase":
            continue
        for build_file_id in phase.get("files") or []:
            build_file = objects.get(build_file_id) or {}
            if not _xcode_build_file_matches_platform(build_file, linked_platform):
                continue
            product_id = build_file.get("productRef")
            if product_id and product_id not in product_ids:
                product_ids.append(product_id)
    for product_id in product_ids:
        product = objects.get(product_id) or {}
        if product.get("isa") != "XCSwiftPackageProductDependency":
            continue
        name = product.get("productName") or ""
        if not name:
            continue
        ref = package_refs.get(product.get("package")) or {}
        products.append({
            "name": name,
            "package_identity": (ref.get("identity") or "").lower(),
        })
    return products

def _xcode_local_package_products(ctx, wanted, cache = None, packages = []):
    # Some products are consumed without a package reference in the project;
    # Xcode resolves them from `Package.swift` folders in the workspace. Discover
    # those local packages and map each wanted product to its Swift Package
    # Manager identity and directory by reading each manifest with `swift
    # package dump-package` (offline, no dependency resolution). A local
    # package identity comes from its path, not the display name in
    # `Package.swift`.
    if not wanted:
        return {}
    remaining = {}
    for name in wanted:
        remaining[name] = True
    resolved = {}
    for package in packages:
        for product in package["info"].get("products") or []:
            name = product.get("name") or ""
            if name not in remaining:
                continue
            previous = resolved.get(name)
            if previous and previous["path"] != package["path"]:
                fail("Swift package product `" + name + "` is ambiguous between `" + previous["path"] + "` and `" + package["path"] + "`; set the product's package reference explicitly")
            resolved[name] = package
    for name in resolved:
        remaining.pop(name)
    if not remaining:
        return resolved
    discovered = []
    explicit_paths = {}
    for manifest in glob(["**/Package.swift"]):
        if _xcode_is_excluded_source_path(manifest) or _xcode_is_dependency_tree_path(manifest):
            continue
        package_dir = _parent_dir(manifest)
        package = _xcode_swift_package_info(ctx, package_dir, cache = cache, discovery = True)
        if package == None:
            continue
        discovered.append(package)
        for dependency in package["info"].get("dependencies") or []:
            for local in dependency.get("fileSystem") or []:
                path = _xcode_workspace_input_path(local.get("path") or "")
                if path:
                    explicit_paths[_xcode_normalize_path(path)] = True
    candidates = {}
    for package in discovered:
        info = package["info"]
        package_dir = package["path"]
        package_identity = package["identity"]
        platforms = {}
        for entry in info.get("platforms") or []:
            name = entry.get("platformName") or ""
            version = entry.get("version") or ""
            if name and version:
                platforms[name] = version
        for product in info.get("products") or []:
            product_name = product.get("name") or ""
            if product_name in remaining:
                if product_name not in candidates:
                    candidates[product_name] = []
                candidates[product_name].append({"identity": package_identity, "path": package_dir, "platforms": platforms, "info": info})
    for name, matches in candidates.items():
        explicit = [package for package in matches if explicit_paths.get(_xcode_normalize_path(package["path"]))]
        selected = explicit or matches
        if len(selected) > 1:
            fail("Swift package product `" + name + "` is ambiguous between " + ", ".join(["`" + package["path"] + "`" for package in selected]) + "; add an explicit local package reference or .package(path:) dependency to select its source")
        resolved[name] = selected[0]
    return resolved

def _xcode_path_is_within(path, roots):
    for root in roots:
        root = _xcode_normalize_path(root)
        if not root or path == root or path.startswith(root + "/"):
            return True
    return False

# Wrapper file types Struo compiles itself; every other wrapper is copied whole.
_XCODE_PROCESSED_WRAPPER_TYPES = ["wrapper.xcdatamodel", "wrapper.xcdatamodeld", "wrapper.xcmappingmodel", "wrapper.nib", "wrapper.storyboardc", "wrapper.scnassets", "wrapper.xcassets", "wrapper.xcstrings"]

_XCODE_IMPLICIT_RESOURCE_BUNDLES = [".xcassets", ".xcdatamodeld", ".xcdatamodel", ".xcmappingmodel", ".nib"]
_XCODE_IMPLICIT_RESOURCE_FILES = [".xib", ".storyboard", ".xcstrings"]

def _xcode_implicit_resource_root(relative):
    parts = relative.split("/")
    for index in range(len(parts)):
        if parts[index].startswith(".") or any([parts[index].endswith(suffix) for suffix in [".xcodeproj", ".xcworkspace", ".playground"]]):
            return ""
        if any([parts[index].endswith(suffix) for suffix in _XCODE_IMPLICIT_RESOURCE_BUNDLES]):
            return "/".join(parts[:index + 1])
    if any([relative.endswith(suffix) for suffix in _XCODE_IMPLICIT_RESOURCE_FILES]):
        return relative
    # Like Swift Package Manager, any other file directly inside an `.lproj`
    # directory is a localized resource unless a source rule claims it.
    if len(parts) > 1 and parts[-2].endswith(".lproj") and not any([relative.endswith(suffix) for suffix in _XCODE_LPROJ_NON_RESOURCE_FILES]):
        return relative
    return ""

_XCODE_LPROJ_NON_RESOURCE_FILES = [".swift", ".c", ".cc", ".cpp", ".cxx", ".m", ".mm", ".s", ".S", ".h", ".hh", ".hpp", ".hxx", ".h++", ".hp", ".H", ".ipp", ".def", ".modulemap", ".apinotes", ".docc"]

def _xcode_swift_package_implicit_resource_roots(target_path, target_absolute, files = None):
    paths = []
    if files != None:
        prefix = _xcode_normalize_path(target_path)
        prefix = prefix + "/" if prefix else ""
        paths = [path[len(prefix):] for path in files if path.startswith(prefix)]
    elif target_path.startswith(".struo/"):
        names = []
        for suffix in _XCODE_IMPLICIT_RESOURCE_BUNDLES + _XCODE_IMPLICIT_RESOURCE_FILES:
            names.extend(["-o", "-name", "*" + suffix] if names else ["-name", "*" + suffix])
        names.extend(["-o", "(", "-path", "*.lproj/*", "-type", "f", ")"])
        for path in sorted(host_command([host_which("find"), target_absolute, "("] + names + [")", "-prune", "-print"], check = False).split("\n")):
            if path.startswith(target_absolute + "/"):
                paths.append(path[len(target_absolute) + 1:])
    else:
        prefix = target_path + "/" if target_path else ""
        for path in glob([prefix + "**"]):
            if path.startswith(prefix):
                paths.append(path[len(prefix):])
    roots = []
    for path in paths:
        root = _xcode_implicit_resource_root(path)
        if root and root not in roots:
            roots.append(root)
    return roots

def _xcode_swift_package_with_implicit_resources(package_dir, absolute, info, files = None):
    tools_version = _xcode_version_key((info.get("toolsVersion") or {}).get("_version") or "5.3")
    if tools_version < _xcode_version_key("5.3"):
        return info
    targets = []
    changed = False
    for target in info.get("targets") or []:
        if (target.get("type") or "") not in ["regular", "executable", "test"]:
            targets.append(target)
            continue
        relative_target = _xcode_swift_package_target_path(target)
        target_path = _xcode_join(package_dir, relative_target)
        resources = list(target.get("resources") or [])
        declared = [_xcode_join(target_path, resource["path"]) for resource in resources if resource.get("path")]
        excluded = [_xcode_join(target_path, path) for path in (target.get("exclude") or []) + (target.get("sources") or [])]
        for root in _xcode_swift_package_implicit_resource_roots(target_path, _xcode_join(absolute, relative_target), files):
            if root.endswith(".xcstrings") and tools_version < _xcode_version_key("5.9"):
                continue
            candidate = _xcode_join(target_path, root)
            if not _xcode_path_is_within(candidate, declared + excluded):
                resources.append({"path": root, "rule": {"process": {}}})
                declared.append(candidate)
        if len(resources) != len(target.get("resources") or []):
            target = dict(target)
            target["resources"] = resources
            changed = True
        targets.append(target)
    if not changed:
        return info
    info = dict(info)
    info["targets"] = targets
    return info

def _swift_package_metadata(argv, absolute, env = {}, check = True):
    # Since Swift 6.4, even read-only `swift package` subcommands create
    # `.build` state in the package. Point them at Struo's scratch tree so
    # graph loading never mutates the package directory.
    index = argv.index("--package-path") + 2
    argv = argv[:index] + ["--scratch-path", workspace_root() + "/.struo/tmp/swiftpm-metadata/" + _swiftpm_sanitize(absolute)] + argv[index:]
    if absolute != workspace_root() and not absolute.startswith(_xcode_workspace_root()):
        return host_command(argv, env = env, check = check)
    inputs = [
        _xcode_abs(path)
        for path in walk_workspace_files(_xcode_workspace_input_path(absolute), excluded_names = [".git", ".build", ".struo"])
        if host_file_exists(_xcode_abs(path))
    ]
    return host_cached_command(argv, inputs = inputs, env = env, check = check)

def _xcode_swift_package_with_resolved_paths(info, swift, absolute, env = {}):
    unresolved = [
        target
        for target in info.get("targets") or []
        if not target.get("path") and (target.get("type") or "") != "binary" and not host_path_exists(absolute + "/" + _xcode_swift_package_target_path(target))
    ]
    if not unresolved:
        return info
    output = _swift_package_metadata([
        swift,
        "package",
        "--package-path",
        absolute,
        "--disable-automatic-resolution",
        "describe",
        "--type",
        "json",
    ], absolute, env = env, check = False).strip()
    description = json_decode(output) if output.startswith("{") else {}
    paths = {}
    for target in description.get("targets") or []:
        name = target.get("name") or ""
        path = target.get("path") or ""
        if name and path:
            paths[name] = path
    targets = []
    for target in info.get("targets") or []:
        path = paths.get(target.get("name") or "")
        if not target.get("path") and path:
            target = dict(target)
            target["path"] = path
        targets.append(target)
    info = dict(info)
    info["targets"] = targets
    return info

def _xcode_swift_package_info(ctx, package_dir, identity = "", cache = None, discovery = False):
    # `swift package dump-package` starts Swift and reparses the whole
    # manifest for every call, and a typical Xcode workspace passes the same
    # package directory in more than once — the same registry entry appears
    # in Package.resolved and in a nested package's own dependency list, or
    # a workspace resolver expands the transitive graph in more than one
    # pass. `cache`, when supplied, is a mutable dict keyed by absolute
    # package directory so the second visit skips the subprocess and reuses
    # the parsed manifest. Callers that iterate many packages create a fresh
    # dict at their top level and thread it through; leaving `cache` as
    # `None` opts out and preserves the original one-shot semantics.
    absolute = _xcode_abs(package_dir) if package_dir else _xcode_workspace_root()
    if cache != None:
        cached = cache.get(absolute)
        if cached != None:
            resolved_identity = identity or _basename(package_dir) or (cached["info"].get("name") or "Package")
            return {
                "identity": resolved_identity,
                "path": package_dir,
                "info": cached["info"],
            }
    host_environment_sha256()
    xcrun = host_which("xcrun")
    swift = host_command([xcrun, "--find", "swift"]).strip()
    output = _swift_package_metadata([swift, "package", "dump-package", "--package-path", absolute], absolute, check = not discovery)
    if discovery and not output.strip().startswith("{"):
        analysis_warning("skipping unreadable Swift package manifest `" + package_dir + "/Package.swift` during product discovery; run `swift package dump-package --package-path " + absolute + "` to diagnose it")
        return None
    info = _xcode_swift_package_with_resolved_paths(json_decode(output), swift, absolute)
    info = _xcode_swift_package_with_implicit_resources(package_dir, absolute, info)
    if cache != None:
        cache[absolute] = {"info": info}
    return {
        "identity": identity or _basename(package_dir) or (info.get("name") or "Package"),
        "path": package_dir,
        "info": info,
    }

def _xcode_local_swift_package_infos(ctx, project_dir, package_refs, cache = None):
    # Package metadata is analysis input only. Compilation remains entirely in
    # Struo's Apple target kinds. Follow only local package references declared
    # by the project, rather than every Package.swift in the repository: a
    # nested developer tool is a separate workspace unless Xcode references it.
    # `cache` is a manifest-dedupe map threaded down from the resolver.
    infos = []
    seen = {}
    for ref in package_refs.values():
        if ref.get("kind") != "local":
            continue
        package_dir = _xcode_join(project_dir, ref.get("path") or "")
        if package_dir in seen:
            continue
        seen[package_dir] = True
        manifest = _xcode_join(package_dir, "Package.swift")
        if not host_file_exists(_xcode_abs(manifest)):
            continue
        info = _xcode_swift_package_info(ctx, package_dir, cache = cache)
        infos.append(info)
    return infos

def _xcode_workspace_resolved_path(workspace_path):
    bundle = _parent_dir(workspace_path) if _ends_with(workspace_path, "/contents.xcworkspacedata") else workspace_path
    return bundle + "/xcshareddata/swiftpm/Package.resolved"

def _xcode_workspace_resolved_candidates():
    root = _xcode_workspace_root()
    if not root:
        return []
    find = host_which("find")
    return sorted([
        _xcode_workspace_relative(path)
        for path in host_command([find, root, "-type", "f", "-path", "*.xcworkspace/xcshareddata/swiftpm/Package.resolved"]).split("\n")
        if path
    ])

def _xcode_resolved_pins_from_path(path):
    if not path:
        return {}
    absolute = _xcode_abs(path)
    if not host_file_exists(absolute):
        return {}
    pins = {}
    data = json_decode(host_file_read(absolute))
    for pin in data.get("pins") or (data.get("object") or {}).get("pins") or []:
        identity = (pin.get("identity") or pin.get("package") or "").lower()
        if identity:
            pins[identity] = pin
    return pins

def _xcode_pins_match_package_refs(pins, package_refs):
    if not package_refs:
        return True
    for ref in package_refs.values():
        identity = (ref.get("identity") or "").lower()
        if identity and pins.get(identity):
            return True
    return False

def _xcode_package_resolved_pins(ctx, entry_path, project_path, package_refs):
    bundle = project_path
    if _ends_with(bundle, "/project.pbxproj") or _ends_with(bundle, "/project.xcproj"):
        bundle = _parent_dir(bundle)
    candidates = []
    if _xcode_is_workspace(entry_path):
        candidates.append(_xcode_workspace_resolved_path(entry_path))
    candidates.extend([
        bundle + "/project.xcworkspace/xcshareddata/swiftpm/Package.resolved",
        bundle + "/project.workspace/xcshareddata/swiftpm/Package.resolved",
    ])
    candidates.extend(_xcode_workspace_resolved_candidates())
    seen = {}
    fallback = {}
    for candidate in candidates:
        if candidate in seen:
            continue
        seen[candidate] = True
        pins = _xcode_resolved_pins_from_path(candidate)
        if not pins:
            continue
        if _xcode_pins_match_package_refs(pins, package_refs):
            return pins
        if not fallback:
            fallback = pins
    return fallback

def _xcode_registry_swift_package_info(ctx, identity, pin, resolve_state = None, cache = None):
    version = (pin.get("state") or {}).get("version") or ""
    package_dir = _swiftpm_registry_relative_dir({
        "raw_identity": identity,
        "version": version,
    })
    if not package_dir:
        return None
    manifest = _xcode_abs(package_dir) + "/Package.swift"
    if not host_file_exists(manifest):
        fail(ctx["label"]["id"] + ": registry Swift package `" + identity + "@" + version + "` requires graph-owned registry acquisition, which is not yet supported; native dependency selection is not permitted")
    info = _xcode_swift_package_info(ctx, package_dir, identity, cache = cache)
    if info:
        info = dict(info)
        info["pin"] = pin
    return info

def _xcode_acquire_remote_swift_packages(packages, checkout_root = ".struo/xcode-packages"):
    repositories = []
    for package in packages:
        pin = package["pin"]
        revision = (pin.get("state") or {}).get("revision") or ""
        if pin.get("kind") == "registry" or not revision:
            continue
        repositories.append({
            "url": package.get("url") or pin.get("location") or "",
            "revision": revision,
            "path": _xcode_abs(checkout_root + "/" + _xcode_sanitized_target_name(package["identity"])),
        })
    if repositories:
        cache_root = host_env("XDG_CACHE_HOME") or host_env("HOME") + "/.cache"
        host_git_checkouts(repositories, cache_root = cache_root + "/struo/repositories")

def _xcode_remote_swift_package_info(ctx, identity, pin, url = "", checkout_root = ".struo/xcode-packages", cache = None, acquired = False):
    state = pin.get("state") or {}
    revision = state.get("revision") or ""
    if not revision:
        return None
    package_dir = checkout_root + "/" + _xcode_sanitized_target_name(identity)
    if not acquired:
        _xcode_acquire_remote_swift_packages([{"identity": identity, "pin": pin, "url": url}], checkout_root)
    info = _xcode_swift_package_info(ctx, package_dir, identity, cache = cache)
    if info:
        info = dict(info)
        info["pin"] = pin
    return info

def _xcode_package_resolved_pins_at(package_path):
    if not package_path:
        return {}
    return _xcode_resolved_pins_from_path(package_path + "/Package.resolved")

def _xcode_same_package_path(left, right):
    if left == right:
        return True
    left = _xcode_abs(left)
    right = _xcode_abs(right)
    return host_path_exists(left) and host_path_exists(right) and host_path_is_within(left, right) and host_path_is_within(right, left)

def _xcode_expand_swift_package_infos(ctx, initial_infos, cache = None, follow_resolved = True):
    infos = list(initial_infos)
    known = {}
    for info in infos:
        key = (info.get("identity") or "").lower()
        path = _xcode_normalize_path(info["path"])
        if key in known and not _xcode_same_package_path(known[key], path):
            fail("Swift package identity `" + key + "` refers to both `" + known[key] + "` and `" + path + "`; remove the stale package reference or give the dependencies distinct identities")
        known[key] = path
    pending = list(infos)
    resolve_state = {"attempted": False}
    # Swift package dependency graphs are shallow in practice, but the bound
    # prevents a malformed lockfile from making analysis unbounded.
    for _ in range(32):
        discovered = []
        remote = []
        for package in pending:
            for dependency in package["info"].get("dependencies") or []:
                for local in dependency.get("fileSystem") or []:
                    path = _xcode_workspace_input_path(local.get("path") or "")
                    if not path:
                        _xcode_fail_outside_workspace_package(package, local.get("path") or "")
                    identity = local.get("nameForTargetDependencyResolutionOnly") or local.get("identity") or _basename(path)
                    key = identity.lower()
                    path = _xcode_normalize_path(path)
                    if path and key in known and not _xcode_same_package_path(known[key], path):
                        fail("Swift package identity `" + key + "` refers to both `" + known[key] + "` and explicit .package(path: \"" + path + "\"); remove the stale package reference or give the dependencies distinct identities")
                    if not path or key in known or not host_file_exists(_xcode_abs(path + "/Package.swift")):
                        continue
                    info = _xcode_swift_package_info(ctx, path, identity, cache = cache)
                    discovered.append(info)
                    known[key] = path
            pins = _xcode_package_resolved_pins_at(package.get("path") or "") if follow_resolved else {}
            for identity, pin in pins.items():
                kind = pin.get("kind")
                if kind not in ["remoteSourceControl", "registry"] or identity in known:
                    continue
                if kind == "registry":
                    info = _xcode_registry_swift_package_info(ctx, pin.get("identity") or identity, pin, resolve_state, cache = cache)
                elif (pin.get("state") or {}).get("revision"):
                    remote_identity = pin.get("identity") or identity
                    remote.append({"identity": remote_identity, "pin": pin, "index": len(discovered)})
                    known[identity] = ".struo/xcode-packages/" + _xcode_sanitized_target_name(remote_identity)
                    discovered.append(None)
                    continue
                else:
                    continue
                if info:
                    discovered.append(info)
                    known[identity] = _xcode_normalize_path(info["path"])
        _xcode_acquire_remote_swift_packages(remote)
        for package in remote:
            discovered[package["index"]] = _xcode_remote_swift_package_info(ctx, package["identity"], package["pin"], cache = cache, acquired = True)
        if not discovered:
            break
        infos.extend(discovered)
        pending = discovered
    return infos

def _xcode_fail_outside_workspace_package(package, raw_path):
    # Graph inputs must be workspace-relative, so a package outside the root
    # would otherwise drop its products from the graph without any error.
    root = workspace_root()
    path = _xcode_normalize_path(raw_path)
    if not path.startswith("/") or path == root or not host_file_exists(path + "/Package.swift"):
        return
    _diagnostic_fail(
        "swift_package_path_outside_workspace",
        "srcs",
        "Swift package `" + (package.get("identity") or "") + "` depends on .package(path:) `" + path + "`, which is outside the workspace root `" + root + "`",
        _xcode_common_parent_repair(root, path),
    )

def _xcode_common_parent_repair(root, path):
    common = []
    for left, right in zip(root.split("/"), path.split("/")):
        if left != right:
            break
        common.append(left)
    parent = "/".join(common) or "/"
    projects = ["/".join(directory.split("/")[len(common):]) or "." for directory in [root, path]]
    return "Declare `workspace(projects = " + _json_encode(projects) + ")` in `" + parent.rstrip("/") + "/struo.star`, then run `struo -C " + parent + "`"

def _xcode_swift_package_target_id(identity, target_name, target_prefix = "SwiftPackage"):
    return target_prefix + "_" + _xcode_sanitized_target_name(identity) + "_" + _xcode_sanitized_target_name(target_name)

def _xcode_swift_package_host_target_id(identity, target_name, target_prefix = "SwiftPackage"):
    return _xcode_swift_package_target_id(identity, target_name, target_prefix) + "_MacroHost"

def _xcode_host_directory_exists(path):
    parent = _parent_dir(path)
    if not parent or not host_path_exists(parent):
        return False
    return bool(host_command([host_which("find"), parent, "-maxdepth", "1", "-type", "d", "-name", _basename(path)]).strip())

def _xcode_swift_package_target_path_is_excluded(root, target_path, excluded, path):
    target_root = _xcode_join(root, target_path)
    normalized_path = _xcode_normalize_path(path)
    for exclude in excluded:
        excluded_path = _xcode_join(target_root, exclude)
        if normalized_path == excluded_path or normalized_path.startswith(excluded_path + "/"):
            return True
    return False

def _xcode_swift_package_target_path(target):
    path = target.get("path") or ""
    if path:
        return path
    directory = "Tests" if (target.get("type") or "") == "test" else "Sources"
    return directory + "/" + (target.get("name") or "")

def _xcode_swift_package_with_conventional_paths(package_dir, info, files):
    # A target without `path` lives in the first conventional directory the
    # package has, which is not always `Sources`.
    found = {}
    for tests in [False, True]:
        for directory in (["Tests"] if tests else []) + ["Sources", "Source", "src", "srcs"]:
            if _xcode_package_is_directory(_xcode_join(package_dir, directory), files):
                found[tests] = directory
                break
    targets = []
    changed = False
    for target in info.get("targets") or []:
        kind = target.get("type") or ""
        directory = found.get(kind == "test")
        if directory and not target.get("path") and kind in ["regular", "executable", "test", "macro", "system"]:
            candidate = directory + "/" + (target.get("name") or "")
            if candidate != _xcode_swift_package_target_path(target):
                target = dict(target, path = candidate)
                changed = True
        targets.append(target)
    return dict(info, targets = targets) if changed else info

def _xcode_package_files(path, files = None):
    if files != None:
        path = _xcode_normalize_path(path)
        normalized = [_xcode_normalize_path(file) for file in files]
        return _unique([file for file in normalized if not path or file == path or file.startswith(path + "/")])
    if not host_path_exists(_xcode_abs(path)):
        return []
    if host_file_exists(_xcode_abs(path)):
        return [path]
    return walk_workspace_files(path)

def _xcode_package_is_directory(path, files = None):
    if files != None:
        path = _xcode_normalize_path(path)
        return any([not path or _xcode_normalize_path(file).startswith(path + "/") for file in files])
    return _xcode_host_directory_exists(_xcode_abs(path))

def _xcode_swift_package_target_sources(package_path, target, files = None):
    target_path = _xcode_swift_package_target_path(target)
    root = package_path + "/" if package_path else ""
    excluded = target.get("exclude") or []
    declared_sources = target.get("sources") or []
    source_paths = [target_path]
    if declared_sources:
        source_paths = [_xcode_join(target_path, source) for source in declared_sources]
    paths = []
    for source_path in source_paths:
        candidate = root + source_path
        if files != None:
            paths.extend(_xcode_package_files(candidate, files))
        elif not package_path.startswith(".struo/"):
            paths.extend(_xcode_package_files(candidate))
    if files == None and package_path.startswith(".struo/"):
        paths = []
        for source_path in source_paths:
            absolute = _xcode_abs(root + source_path)
            if not host_path_exists(absolute):
                continue
            if _xcode_host_directory_exists(absolute):
                paths.extend([_xcode_workspace_relative(path) for path in host_command([host_which("find"), "-L", absolute, "-type", "f"]).split("\n") if path])
            else:
                paths.append(_xcode_workspace_relative(absolute))
    result = []
    for path in paths:
        if not _xcode_swift_package_target_path_is_excluded(root, target_path, excluded, path) and not _xcode_is_documentation_path(path) and _xcode_is_source(path):
            result.append(path)
    return _unique(result)

def _xcode_swift_package_requires_cxx_runtime(sources):
    for source in sources:
        for extension in [".cc", ".cpp", ".cxx", ".c++", ".mm"]:
            if _ends_with(source, extension):
                return True
    return False

def _xcode_is_documentation_path(path):
    # Swift package documentation catalogs frequently contain illustrative
    # `.swift` snippets. They are resources for DocC, never target sources.
    return ".docc/" in path.lower()

def _xcode_swift_package_public_headers_path(target):
    # An explicit empty `publicHeadersPath` makes the target directory itself the
    # public headers directory, so only a missing key falls back to `include`.
    path = target.get("publicHeadersPath")
    return "include" if path == None else path

def _xcode_swift_package_target_headers(package_path, target, files = None):
    target_path = _xcode_swift_package_target_path(target)
    root = package_path + "/" if package_path else ""
    public_headers_path = _xcode_join(root + target_path, _xcode_swift_package_public_headers_path(target))
    excluded = target.get("exclude") or []
    if files == None and package_path.startswith(".struo/"):
        absolute = _xcode_abs(root + target_path)
        if not host_path_exists(absolute):
            return []
        public_absolute = _xcode_abs(public_headers_path)
        if not _xcode_host_directory_exists(public_absolute):
            return []
        public_headers = [_xcode_workspace_relative(path) for path in host_command([host_which("find"), "-L", public_absolute, "-name", "*.h", "-type", "f"]).split("\n") if path]
        return [path for path in public_headers if not _xcode_swift_package_target_path_is_excluded(root, target_path, excluded, path)]
    return [path for path in _xcode_package_files(public_headers_path, files) if path.endswith(".h") and not _xcode_swift_package_target_path_is_excluded(root, target_path, excluded, path)]

def _xcode_swift_package_target_modulemap(package_path, target, files = None):
    target_path = _xcode_swift_package_target_path(target)
    root = package_path + "/" if package_path else ""
    public_headers_path = _xcode_join(root + target_path, _xcode_swift_package_public_headers_path(target))
    candidate = public_headers_path + "/module.modulemap"
    if files != None:
        return candidate if candidate in files else ""
    return candidate if host_file_exists(_xcode_abs(candidate)) else ""

def _xcode_swift_package_system_modulemap(package_path, target, files = None):
    target_path = _xcode_swift_package_target_path(target)
    candidate = _xcode_join(_xcode_join(package_path, target_path), "module.modulemap")
    if files != None:
        return candidate if candidate in files else ""
    return candidate if host_file_exists(_xcode_abs(candidate)) else ""

def _xcode_swift_package_system_module_headers(package_path, target, files = None):
    target_path = _xcode_swift_package_target_path(target)
    root = package_path + "/" if package_path else ""
    target_root = root + target_path
    absolute = _xcode_abs(target_root)
    if files == None and package_path.startswith(".struo/"):
        paths = [_xcode_workspace_relative(path) for path in host_command([host_which("find"), "-L", absolute, "-type", "f", "-name", "*.h"]).split("\n") if path]
    else:
        paths = [path for path in _xcode_package_files(target_root, files) if path.endswith(".h")]
    return _unique(paths)

def _xcode_swift_package_system_module_libraries(modulemap, contents = None):
    if not modulemap or (contents == None and not host_file_exists(_xcode_abs(modulemap))):
        return []
    libraries = []
    text = contents[modulemap] if contents != None else host_file_read(_xcode_abs(modulemap))
    for raw_line in text.split("\n"):
        line = raw_line.strip()
        if not line.startswith("link "):
            continue
        opening = line.find('"')
        closing = line.find('"', opening + 1) if opening >= 0 else -1
        if closing > opening:
            library = line[opening + 1:closing]
            if library and library not in libraries:
                libraries.append(library)
    return libraries

def _xcode_swift_package_include_dirs(package_path, target, files = None):
    target_path = _xcode_swift_package_target_path(target)
    include_dir = _xcode_join(package_path + "/" + target_path, _xcode_swift_package_public_headers_path(target))
    if files == None and package_path.startswith(".struo/"):
        include_absolute = _xcode_abs(include_dir)
        if _xcode_host_directory_exists(include_absolute) and host_command([host_which("find"), "-L", include_absolute, "-name", "*.h", "-type", "f"]).strip():
            return [include_dir]
        return []
    if any([path.endswith(".h") for path in _xcode_package_files(include_dir, files)]):
        return [include_dir]
    return []

def _xcode_swift_package_target_header_dirs(package_path, target, files = None):
    target_path = _xcode_swift_package_target_path(target)
    root = package_path + "/" if package_path else ""
    excluded = target.get("exclude") or []
    if files == None and package_path.startswith(".struo/"):
        absolute = _xcode_abs(root + target_path)
        if not host_path_exists(absolute):
            return []
        headers = [_xcode_workspace_relative(path) for path in host_command([host_which("find"), absolute, "-name", "*.h", "-type", "f"]).split("\n") if path]
    else:
        headers = [path for path in _xcode_package_files(root + target_path, files) if path.endswith(".h")]
    return _unique([_parent_dir(header) for header in headers if _parent_dir(header) and not _xcode_swift_package_target_path_is_excluded(root, target_path, excluded, header)])

def _xcode_swift_package_target_private_headers(package_path, target, files = None):
    target_path = _xcode_swift_package_target_path(target)
    root = package_path + "/" if package_path else ""
    excluded = target.get("exclude") or []
    absolute = _xcode_abs(root + target_path)
    if files == None and package_path.startswith(".struo/"):
        headers = [_xcode_workspace_relative(path) for path in host_command([host_which("find"), absolute, "-name", "*.h", "-type", "f"]).split("\n") if path]
    else:
        headers = [path for path in _xcode_package_files(root + target_path, files) if path.endswith(".h")]
    return _unique([header for header in headers if not _xcode_swift_package_target_path_is_excluded(root, target_path, excluded, header)])

def _xcode_swift_package_target_datamodels(package_path, target, files = None):
    target_path = _xcode_swift_package_target_path(target)
    root = package_path + "/" + target_path
    if files != None:
        models = []
        for file in _xcode_package_files(root, files):
            parts = file.split("/")
            models.extend(["/".join(parts[:index + 1]) for index in range(len(parts)) if parts[index].endswith(".xcdatamodeld")])
        return _unique(models)
    absolute = _xcode_abs(root)
    if not _xcode_host_directory_exists(absolute):
        return []
    return [_xcode_workspace_relative(path) for path in host_command([host_which("find"), absolute, "-type", "d", "-name", "*.xcdatamodeld"]).split("\n") if path]

def _xcode_swift_package_binary_artifact(ctx, package_path, target_id, target, files = None):
    name = target.get("name") or ""
    url = target.get("url") or ""
    checksum = target.get("checksum") or ""
    if name and url and checksum:
        artifact_target = target_id + "_Artifact"
        package = ctx["label"].get("package") or ""
        output = ".struo/out/" + ((package + "/") if package else "") + artifact_target + "/archive"
        if ".artifactbundle" in url.split("?")[0]:
            return {
                "target": artifact_target,
                "kind": "apple_artifact_bundle_import",
                "bundle": output,
                "url": url,
                "sha256": checksum,
            }
        return {
            "target": artifact_target,
            "bundle": output + "/" + name + ".xcframework",
            "url": url,
            "sha256": checksum,
        }
    target_path = target.get("path") or ""
    if target_path.lower().endswith(".zip"):
        artifact_target = target_id + "_Artifact"
        package = ctx["label"].get("package") or ""
        return {
            "target": artifact_target,
            "bundle": ".struo/out/" + ((package + "/") if package else "") + artifact_target + "/archive",
            "archive": _xcode_join(package_path, target_path),
        }
    if target_path.endswith(".artifactbundle"):
        candidate = _xcode_join(package_path, target_path)
        if _xcode_package_is_directory(candidate, files):
            return {"kind": "apple_artifact_bundle_import", "bundle": candidate}
    if target_path.endswith(".xcframework"):
        candidate = package_path + "/" + target_path
        absolute = _xcode_abs(candidate)
        if _xcode_package_is_directory(candidate, files):
            return {"bundle": candidate}
    root = package_path or "."
    if files != None:
        bundles = []
        for file in _xcode_package_files(root, files):
            parts = file.split("/")
            bundles.extend(["/".join(parts[:index + 1]) for index in range(len(parts)) if parts[index] == name + ".xcframework"])
        bundles = _unique(bundles)
        return {"bundle": bundles[0]} if len(bundles) == 1 else None
    absolute = _xcode_abs(root)
    if not _xcode_host_directory_exists(absolute):
        return None
    bundles = [_xcode_workspace_relative(path) for path in host_command([host_which("find"), absolute, "-type", "d", "-name", name + ".xcframework"]).split("\n") if path]
    if len(bundles) == 1:
        return {"bundle": bundles[0]}
    return None

def _xcode_include_flags(paths):
    flags = []
    for path in paths:
        flags.extend(["-I", path])
    return flags

def _xcode_swift_package_resource_bundle_name(package, target):
    package_name = _xcode_sanitized_target_name(package["info"].get("name") or package["identity"])
    target_name = _xcode_sanitized_target_name(target.get("name") or "Resources")
    return package_name + "_" + target_name + ".bundle"

def _xcode_swift_package_resource_paths(package_path, target, allows_sibling_resources, files = None):
    target_root = _xcode_join(package_path, _xcode_swift_package_target_path(target))
    prefix = target_root + "/" if target_root else ""
    paths = []
    structured = []
    for resource in target.get("resources") or []:
        path = resource.get("path") or ""
        if not path:
            continue
        candidate = _xcode_join(target_root, path)
        if not candidate or candidate.startswith("/") or candidate == ".." or candidate.startswith("../") or not _xcode_path_is_within(candidate, [package_path]):
            _diagnostic_fail(
                "swift_package_resource_outside_package",
                "resources",
                "Swift package resource `" + path + "` in target `" + target["name"] + "` must name a path inside its package",
                "Move the resource into the package and declare its path relative to the target directory",
            )
        within_target = _xcode_path_is_within(candidate, [target_root])
        if not within_target and not allows_sibling_resources:
            continue
        rule = resource.get("rule") or {}
        if "process" in rule and within_target and _xcode_package_is_directory(candidate, files):
            for file in _xcode_package_files(candidate, files):
                resource_root = _xcode_implicit_resource_root(file[len(prefix):]) if file.startswith(prefix) else ""
                paths.append(prefix + resource_root if resource_root else file)
        else:
            paths.append(candidate)
            if "copy" in rule and _xcode_package_is_directory(candidate, files):
                structured.append(candidate)
    return _unique(paths), _unique(structured)

def _xcode_swift_package_resource_accessor(bundle_name, target_id, fallback_to_containing_bundle = False):
    output = ".struo/out/" + target_id + "/resource_bundle_accessor.swift"
    contents = """import Foundation

private final class BundleFinder {}

extension Bundle {
    static let module: Bundle = {
        let paths = [
            Bundle.main.resourceURL?.appendingPathComponent(""" + repr(bundle_name) + """),
            Bundle(for: BundleFinder.self).resourceURL?.appendingPathComponent(""" + repr(bundle_name) + """),
            Bundle.main.bundleURL.appendingPathComponent(""" + repr(bundle_name) + """),
            Bundle(for: BundleFinder.self).bundleURL.appendingPathComponent(""" + repr(bundle_name) + """),
        ].compactMap { $0 }
        for path in paths {
            if let bundle = Bundle(url: path) {
                return bundle
            }
        }
        """ + ("return Bundle(for: BundleFinder.self)" if fallback_to_containing_bundle else "fatalError(" + repr("unable to find resource bundle " + bundle_name) + ")") + """
    }()
}
"""
    return _json_encode({
        "name": "swift-package-resource-accessor",
        "contents": contents,
        "outputs": [output],
    })

def _xcode_swift_package_objc_resource_accessor(bundle_name, target_id):
    # Like Xcode, Objective-C sources of a package target with resources get a
    # generated header, included into each of their compilations, that imports
    # Foundation and defines `SWIFTPM_MODULE_BUNDLE`.
    bundle_name = bundle_name[:-len(".bundle")]
    function = _xcode_c_identifier(bundle_name) + "_SWIFTPM_MODULE_BUNDLE"
    header = ".struo/out/" + target_id + "/resource_bundle_accessor.h"
    implementation = ".struo/out/" + target_id + "/resource_bundle_accessor.m"
    header_contents = """#import <Foundation/Foundation.h>

__BEGIN_DECLS

NSBundle* """ + function + """(void);

#define SWIFTPM_MODULE_BUNDLE """ + function + """()

__END_DECLS
"""
    implementation_contents = """#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

@interface """ + function + """_FINDER : NSObject
@end

@implementation """ + function + """_FINDER
@end

NSBundle* """ + function + """() {
    NSString *bundleName = @""" + _json_encode(bundle_name) + """;

    NSArray<NSURL*> *candidates = @[
        NSBundle.mainBundle.resourceURL,
        [NSBundle bundleForClass:[""" + function + """_FINDER class]].resourceURL,
        NSBundle.mainBundle.bundleURL
    ];

    for (NSURL* candidate in candidates) {
        NSURL *bundlePath = [candidate URLByAppendingPathComponent:[NSString stringWithFormat:@"%@.bundle", bundleName]];

        NSBundle *bundle = [NSBundle bundleWithURL:bundlePath];
        if (bundle != nil) {
            return bundle;
        }
    }

    @throw [[NSException alloc] initWithName:@"SwiftPMResourcesAccessor" reason:[NSString stringWithFormat:@"unable to find bundle named %@", bundleName] userInfo:nil];
}

NS_ASSUME_NONNULL_END
"""
    actions = [
        _json_encode({"name": "swift-package-objc-resource-accessor-header", "contents": header_contents, "outputs": [header]}),
        _json_encode({"name": "swift-package-objc-resource-accessor", "contents": implementation_contents, "outputs": [implementation]}),
    ]
    return actions, header, implementation

def _xcode_c_identifier(value):
    identifier = ""
    for index in range(len(value)):
        character = value[index]
        identifier += character if character.isalnum() else "_"
    if identifier and identifier[0].isdigit():
        identifier = "_" + identifier[1:]
    return identifier

def _xcode_package_condition_allows(condition, platform, enabled_traits = []):
    names = (condition or {}).get("platformNames") or []
    if names:
        wanted = "macos" if platform == "macosx" else platform
        if wanted.lower() not in [name.lower() for name in names]:
            return False
    traits = (condition or {}).get("traits") or []
    return not traits or any([trait in enabled_traits for trait in traits])

def _xcode_swift_package_dependencies(target, identity, target_ids, product_ids, platform, enabled_traits = [], lazy_products = {}, lazy_dependency = "", package_aliases = {}):
    deps = []
    for dependency in target.get("dependencies") or []:
        for key in ["byName", "product", "target"]:
            values = dependency.get(key) or []
            if not values:
                continue
            condition = {}
            for value in values[1:]:
                if type(value) == "dict" and (value.get("platformNames") or value.get("traits")):
                    condition = value
            if not _xcode_package_condition_allows(condition, platform, enabled_traits):
                continue
            package_identity = identity
            if key == "product" and len(values) > 1 and type(values[1]) == "string" and values[1]:
                package_identity = values[1]
            name = values[0]
            product_targets = product_ids.get(package_identity + "\x1f" + name) or product_ids.get(package_identity.lower() + "\x1f" + name)
            alias = package_aliases.get(package_identity.lower()) if key == "product" else None
            if not product_targets and alias:
                package_identity = alias
                product_targets = product_ids.get(alias + "\x1f" + name) or product_ids.get(alias.lower() + "\x1f" + name)
            if key == "product":
                dependency_ids = product_targets
                if len(values) < 2 or not values[1]:
                    dependency_ids = dependency_ids or product_ids.get(name)
            else:
                dependency_ids = target_ids.get(identity + "\x1f" + name) or target_ids.get(identity.lower() + "\x1f" + name)
                if key == "byName":
                    dependency_ids = dependency_ids or product_targets or product_ids.get(name)
            if dependency_ids and type(dependency_ids) != "list":
                dependency_ids = [dependency_ids]
            if dependency_ids:
                for dep_id in dependency_ids:
                    if dep_id and "./" + dep_id not in deps:
                        deps.append("./" + dep_id)
            elif lazy_dependency and lazy_products.get(package_identity.lower() + "\x1f" + name) and "./" + lazy_dependency not in deps:
                deps.append("./" + lazy_dependency)
    return deps

def _xcode_swift_package_dependency_aliases(info):
    # `.package(name:url:)` lets a target name a remote dependency by something
    # other than its identity, as in `.product(name: "AppAuth", package: "AppAuth")`
    # for `AppAuth-iOS`.
    aliases = {}
    for dependency in info.get("dependencies") or []:
        for kind in ["sourceControl", "fileSystem", "registry"]:
            for entry in dependency.get(kind) or []:
                name = entry.get("nameForTargetDependencyResolutionOnly") or ""
                identity = entry.get("identity") or ""
                if name and identity and name.lower() != identity.lower():
                    aliases[name.lower()] = identity
    return aliases

def _xcode_swift_package_depends_on_macro(target, identity, target_ids, product_ids, platform, macro_target_ids, enabled_traits = [], lazy_products = {}, lazy_dependency = "", package_aliases = {}):
    for dependency in _xcode_swift_package_dependencies(target, identity, target_ids, product_ids, platform, enabled_traits, lazy_products, lazy_dependency, package_aliases):
        if macro_target_ids.get(dependency[2:]):
            return True
    return False

def _xcode_swift_bare_regex_end(source, start):
    if start > 0 and source[start - 1] not in b" \t\r\n([{=,:;" and source[start - 2:start] != b"*/":
        return 0
    if start + 1 == len(source) or source[start + 1] in b" \t\r\n/*":
        return 0
    slash, backslash = ord("/"), ord("\\")
    open_class, close_class = ord("["), ord("]")
    open_group, close_group = ord("("), ord(")")
    escaped = False
    classes = 0
    groups = 0
    trailing_space = False
    for index in range(start + 1, len(source)):
        ch = source[index]
        if ch in b"\r\n":
            return 0
        if escaped:
            escaped = False
            trailing_space = False
        elif ch == slash:
            return index + 1 if not classes and not groups and not trailing_space and (index + 1 == len(source) or source[index + 1] not in b"/*") else 0
        else:
            if ch == open_class:
                classes += 1
            elif ch == close_class and classes:
                classes -= 1
            elif not classes and ch == open_group:
                groups += 1
            elif not classes and ch == close_group:
                groups -= 1
                if groups < 0:
                    return 0
            escaped = ch == backslash
            trailing_space = ch in b" \t"
    return 0

def _xcode_swift_delimiter_suffix_matches(source, cursor, delimiter):
    if cursor + len(delimiter) > len(source):
        return False
    for offset in range(1, len(delimiter)):
        if source[cursor + offset] != delimiter[offset]:
            return False
    return True

def _xcode_swift_import_source(source, strip_inline_strings = False):
    if "/" not in source and '"""' not in source and (not strip_inline_strings or '"' not in source):
        return source
    # Swift's delimiters are ASCII. Byte offsets avoid rescanning the prefix
    # for every lookup, and retained spans still start and end at UTF-8 boundaries.
    source = bytes(source)
    length = len(source)
    newline, slash, star, quote, hash_sign, backslash = ord("\n"), ord("/"), ord("*"), ord('"'), ord("#"), ord("\\")
    open_group, close_group = ord("("), ord(")")
    parts = []
    start = 0
    cursor = 0
    block_depth = 0
    line_comment = False
    closing_quote = b""
    escape = b""
    hashes = 0
    interpolations = []
    for _ in range(length):
        if cursor >= length:
            break
        ch = source[cursor]
        if block_depth:
            if ch == newline:
                parts.append("\n")
            elif ch in b"/*" and cursor + 1 < length:
                following = source[cursor + 1]
                if ch == slash and following == star:
                    block_depth += 1
                    cursor += 2
                    continue
                if ch == star and following == slash:
                    block_depth -= 1
                    cursor += 2
                    if block_depth == 0 and not interpolations:
                        start = cursor
                    continue
        elif line_comment:
            if ch == newline:
                line_comment = False
                if interpolations:
                    parts.append("\n")
                else:
                    start = cursor
        elif closing_quote:
            if ch == closing_quote[0] and _xcode_swift_delimiter_suffix_matches(source, cursor, closing_quote):
                cursor += len(closing_quote)
                closing_quote = b""
                if not interpolations:
                    start = cursor
                continue
            if ch == backslash and _xcode_swift_delimiter_suffix_matches(source, cursor, escape):
                cursor += len(escape)
                if closing_quote[0] != slash and cursor < length and source[cursor] == open_group:
                    interpolations.append([closing_quote, escape, 1])
                    closing_quote = b""
                cursor += 1
                continue
            if ch == newline:
                parts.append("\n")
        elif ch == hash_sign:
            hashes += 1
        else:
            if ch == slash:
                if hashes:
                    if not interpolations:
                        parts.extend([str(source[start:cursor - hashes]), " "])
                    closing_quote = b"/" + b"#" * hashes
                    escape = b"\\"
                else:
                    following = source[cursor + 1] if cursor + 1 < length else 0
                    if following == slash:
                        if not interpolations:
                            parts.append(str(source[start:cursor]))
                        line_comment = True
                    elif following == star:
                        if not interpolations:
                            parts.extend([str(source[start:cursor]), " "])
                        block_depth = 1
                        cursor += 2
                        continue
                    else:
                        regex_end = _xcode_swift_bare_regex_end(source, cursor)
                        if regex_end:
                            if not interpolations:
                                parts.extend([str(source[start:cursor]), " "])
                                start = regex_end
                            cursor = regex_end
                            continue
            elif ch == quote:
                if not interpolations:
                    parts.extend([str(source[start:cursor - hashes]), " "])
                delimiter = b'"""' if source[cursor:cursor + 3] == b'"""' else b'"'
                closing_quote = delimiter + b"#" * hashes
                escape = b"\\" + b"#" * hashes
                cursor += len(delimiter)
                hashes = 0
                continue
            elif interpolations:
                if ch == open_group:
                    interpolations[-1][2] += 1
                elif ch == close_group:
                    interpolations[-1][2] -= 1
                    if interpolations[-1][2] == 0:
                        closing_quote, escape, _depth = interpolations.pop()
                elif ch == newline:
                    parts.append("\n")
            hashes = 0
        cursor += 1
    if not block_depth and not line_comment and not closing_quote and not interpolations:
        parts.append(str(source[start:]))
    return "".join(parts)

def _xcode_swift_imports(sources, public_only = False):
    modules = []
    for source in sources:
        if not source.endswith(".swift") or not host_file_exists(_xcode_abs(source)):
            continue
        contents = host_file_read(_xcode_abs(source))
        if "import" not in contents:
            continue
        if public_only:
            contents = _xcode_swift_import_source(contents)
        _xcode_collect_swift_source_imports(contents, modules, public_only = public_only)
    return modules

def _xcode_collect_swift_source_imports(contents, modules, public_only = False):
    modifiers = []
    pending = []
    for line in contents.split("\n"):
        words = pending + [word for word in line.strip().replace("\t", " ").split(" ") if word]
        pending = []
        if public_only and all([word in ["public", "package", "internal", "fileprivate", "private", "@_exported", "@_implementationOnly", "@preconcurrency", "@testable"] for word in words]):
            modifiers.extend(words)
            continue
        prefix = modifiers
        modifiers = []
        if "import" not in words:
            continue
        index = words.index("import")
        if public_only and [word for word in prefix + words[:index] if word != "@preconcurrency"] not in [[], ["public"], ["@_exported"]]:
            continue
        module_index = index + 1
        if module_index < len(words) and words[module_index] in ["typealias", "struct", "class", "enum", "protocol", "let", "var", "func"]:
            module_index += 1
        if module_index == len(words):
            pending = prefix + words
            continue
        if module_index < len(words):
            module = words[module_index].split(".")[0].strip("`")
            if module and module not in modules:
                modules.append(module)

def _xcode_swift_identifier(value):
    if not value or not (value[0].isalpha() or value[0] == "_"):
        return False
    return all([char.isalnum() or char == "_" for char in value.elems()])

def xcode_export_manifest(path, source, markers, manifests):
    # A graph reproduction keeps only the modules the resolver's import scans
    # read from a Swift source, so import-inferred edges survive without the
    # code. Each module keeps the form the scans see it in: `import` when
    # public, `internal import` when only compiled, and a comment otherwise.
    # Tokens that cannot name a module are dropped so no other text leaks.
    if type(path) == "list" or source == None:
        return None
    name = _basename(path)
    if name == "Package.swift" or (name.startswith("Package@swift-") and name.endswith(".swift")):
        return source
    if "import" not in source:
        return ""
    raw = []
    _xcode_collect_swift_source_imports(source, raw)
    public = []
    _xcode_collect_swift_source_imports(_xcode_swift_import_source(source), public, public_only = True)
    compiled = []
    _xcode_collect_swift_source_imports(_xcode_swift_import_source(source, strip_inline_strings = True).replace(";", "\n"), compiled)
    lines = []
    covered = []
    for module in raw:
        base = module.split(";")[0]
        if not _xcode_swift_identifier(base):
            continue
        token = base + ";" if ";" in module else base
        if module in public:
            lines.append("import " + token)
            covered.append(base)
        elif base in compiled:
            lines.append("internal import " + token)
            covered.append(base)
        else:
            lines.append("// import " + token)
    for module in public:
        if module not in covered and _xcode_swift_identifier(module):
            # The raw scan reads the commented placeholder; the public and
            # compiled scans skip the comment and read the module.
            lines.append("/* import - */ import " + module)
            covered.append(module)
    for module in compiled:
        if module not in covered and _xcode_swift_identifier(module):
            # Only the compiled scan splits on `;`.
            lines.append(";import " + module)
    output = "\n".join(lines) + "\n" if lines else ""
    if "import Testing" in source and "import Testing" not in output:
        output += "//_import Testing\n"
    elif "import Testing" not in source:
        output = output.replace("import Testing", "import\tTesting")
    return output

def _xcode_swift_package_minimum_os(package, platform, fallback, use_declared = False):
    wanted = "macos" if platform == "macosx" else platform
    for declaration in package["info"].get("platforms") or []:
        if (declaration.get("platformName") or "").lower() == wanted:
            declared = declaration.get("version") or fallback
            return declared if use_declared or _xcode_version_key(declared) > _xcode_version_key(fallback) else fallback
    return fallback

def _xcode_swift_package_language_mode(package):
    versions = package["info"].get("swiftLanguageVersions") or []
    if versions:
        value = versions[-1]
        if type(value) == "dict":
            return value.get("_version") or value.get("version") or ""
        return value
    tools_version = ((package["info"].get("toolsVersion") or {}).get("_version") or "5").split(".")[0]
    return "6" if _xcode_digits(tools_version) >= 6 else "5"

def _xcode_swift_package_name_flags(package):
    tools_version = (package["info"].get("toolsVersion") or {}).get("_version") or "5.0"
    if _xcode_version_key(tools_version) < _xcode_version_key("5.9"):
        return []
    return ["-package-name", package["info"].get("name") or package["identity"]]

def _xcode_swift_package_target_flags(target, platform, default_language_mode, enabled_traits = [], configuration = "debug", swift_source_count = 0):
    swift_flags = []
    clang_flags = []
    clang_options = {"c": [], "cxx": []}
    link_flags = []
    header_search_paths = []
    swift_language_mode = default_language_mode
    for setting in target.get("settings") or []:
        condition = setting.get("condition") or {}
        if condition.get("config") and condition["config"] != configuration:
            continue
        if not _xcode_package_condition_allows(condition, platform, enabled_traits):
            continue
        kind = setting.get("kind") or {}
        flags = (kind.get("unsafeFlags") or {}).get("_0") or []
        warning_level = (kind.get("treatAllWarnings") or {}).get("_0") or ""
        if setting.get("tool") == "swift":
            swift_flags.extend(flags)
            if warning_level:
                swift_flags.append("-warnings-as-errors" if warning_level == "error" else "-no-warnings-as-errors")
            language_mode = (kind.get("swiftLanguageMode") or {}).get("_0") or ""
            if language_mode:
                swift_language_mode = language_mode
            definition = (kind.get("define") or {}).get("_0") or ""
            if definition:
                swift_flags.extend(["-D", definition])
            upcoming = (kind.get("enableUpcomingFeature") or {}).get("_0") or ""
            if upcoming:
                swift_flags.extend(["-enable-upcoming-feature", upcoming])
            experimental = (kind.get("enableExperimentalFeature") or {}).get("_0") or ""
            if experimental:
                swift_flags.extend(["-enable-experimental-feature", experimental])
            isolation = (kind.get("defaultIsolation") or {}).get("_0") or ""
            if isolation:
                swift_flags.extend(["-default-isolation", isolation])
        elif setting.get("tool") in ["c", "cxx"]:
            tool = setting["tool"]
            clang_options[tool].extend(flags)
            if warning_level:
                clang_options[tool].append("-Werror" if warning_level == "error" else "-Wno-error")
            disabled_warning = (kind.get("disableWarning") or {}).get("_0") or ""
            if disabled_warning:
                clang_options[tool].append("-Wno-" + disabled_warning)
            definition = (kind.get("define") or {}).get("_0") or ""
            if definition:
                clang_flags.append("-D" + definition)
            header_path = (kind.get("headerSearchPath") or {}).get("_0") or ""
            if header_path:
                header_search_paths.append(header_path)
        elif setting.get("tool") == "linker":
            link_flags.extend(flags)
            library = (kind.get("linkedLibrary") or {}).get("_0") or ""
            if library:
                link_flags.append("-l" + library)
            framework = (kind.get("linkedFramework") or {}).get("_0") or ""
            if framework:
                link_flags.extend(["-framework", framework])
    if not any([flag in swift_flags for flag in ["-whole-module-optimization", "-wmo", "-Owholemodule"]]):
        swift_flags = ["-enable-batch-mode"] + swift_flags
        if _apple_swift_driver_job_value(swift_flags, start = 0) == None:
            jobs = _apple_swift_package_jobs(swift_source_count) if _apple_swift_needs_batch_map(swift_flags) else 1
            swift_flags = ["-j" + str(jobs)] + swift_flags
    return {
        "swift": swift_flags,
        "clang": clang_flags + clang_options["c"] + clang_options["cxx"],
        "link": link_flags,
        "header_search_paths": header_search_paths,
        "language_mode": swift_language_mode,
    }

def _xcode_swift_package_trait_flags(traits):
    flags = []
    for trait in traits:
        flags.extend(["-D", trait])
    return flags

def _xcode_swift_package_tools_version(info):
    parts = ((info.get("toolsVersion") or {}).get("_version") or "5.3.0").split(".")
    return [_xcode_digits(parts[index]) if index < len(parts) else 0 for index in range(3)]

def _xcode_swift_package_target_dependency_names(package, target, platform, traits):
    # Each dependency a target declares for this platform, as a sibling target
    # or as a product and the identity of the package that vends it.
    siblings = {sibling.get("name"): True for sibling in package["info"].get("targets") or []}
    aliases = _xcode_swift_package_dependency_aliases(package["info"])
    names = []
    for dependency in target.get("dependencies") or []:
        for key in ["byName", "product", "target"]:
            values = dependency.get(key) or []
            if not values:
                continue
            condition = {}
            for value in values[1:]:
                if type(value) == "dict" and (value.get("platformNames") or value.get("traits")):
                    condition = value
            if not _xcode_package_condition_allows(condition, platform, traits):
                continue
            if key == "target" or (key == "byName" and values[0] in siblings):
                names.append(["target", values[0]])
            else:
                owner = values[1] if key == "product" and len(values) > 1 and type(values[1]) == "string" else ""
                names.append(["product", values[0], aliases.get(owner.lower()) or owner])
    return names

def _xcode_swift_package_plugin_description(package, platform, traits, with_files):
    # What a build-tool plugin is told about one package. File lists are kept
    # for the package whose target the plugin runs on; a plugin sees its
    # dependencies' packages, products, and targets without their files.
    info = package["info"]
    package_path = package["path"]
    files = package.get("files")
    tools_version = _xcode_swift_package_tools_version(info)
    allows_sibling_resources = tools_version[0] >= 6
    kinds = {}
    targets = []
    for target in info.get("targets") or []:
        kind = target.get("type") or ""
        name = target.get("name") or ""
        if not name or kind not in ["regular", "library", "executable", "test", "macro", "system", "binary"]:
            continue
        kinds[name] = kind
        target_path = _xcode_swift_package_target_path(target)
        directory = _xcode_join(package_path, target_path)
        record = {
            "name": name,
            "type": kind,
            "path": directory,
            "module": _apple_swift_module_name(name),
            "dependencies": _xcode_swift_package_target_dependency_names(package, target, platform, traits),
        }
        if kind == "system":
            record["pkg_config"] = target.get("pkgConfig")
        elif kind == "binary":
            url = target.get("url") or ""
            record["url"] = url
            record["artifact"] = _xcode_join(package_path, target.get("path") or name + (".artifactbundle" if ".artifactbundle" in url else ".xcframework"))
        elif with_files:
            sources = _xcode_swift_package_target_sources(package_path, target, files)
            resources = _xcode_swift_package_resource_paths(package_path, target, allows_sibling_resources, files)[0]
            claimed = {path: True for path in sources}
            entries = [[path, "source"] for path in sources] + [[path, "resource"] for path in resources]
            root = package_path + "/" if package_path else ""
            for path in _xcode_package_files(directory, files):
                if path in claimed or any([path == resource or path.startswith(resource + "/") for resource in resources]):
                    continue
                if not _xcode_swift_package_target_path_is_excluded(root, target_path, target.get("exclude") or [], path):
                    entries.append([path, "unknown"])
            record["files"] = entries
            if sources and not any([source.endswith(".swift") for source in sources]):
                record["clang"] = True
                record["public_headers"] = _xcode_join(directory, _xcode_swift_package_public_headers_path(target))
        targets.append(record)
    products = []
    for product in info.get("products") or []:
        kind = product.get("type") or {}
        members = [name for name in product.get("targets") or [] if name in kinds]
        mains = [name for name in members if kinds[name] == "executable"]
        if "executable" in kind and mains:
            products.append({"name": product.get("name") or "", "type": "executable", "main": mains[0], "targets": members})
        elif "library" in kind:
            products.append({"name": product.get("name") or "", "type": "library", "linkage": (kind.get("library") or ["automatic"])[0], "targets": members})
    pin = package.get("pin") or {}
    state = pin.get("state") or pin
    origin = ["local"]
    if not pin or pin.get("root"):
        origin = ["root"]
    elif pin.get("kind") == "registry":
        origin = ["registry", package["identity"], state.get("version") or ""]
    elif pin.get("kind") in ["localSourceControl", "remoteSourceControl"]:
        origin = ["repository", pin.get("location") or "", state.get("version") or "", state.get("revision") or ""]
    return {
        "identity": package["identity"],
        "name": info.get("name") or package["identity"],
        "path": package_path,
        "origin": origin,
        "tools_version": tools_version,
        "dependencies": [entry["identity"] for dependency in info.get("dependencies") or [] for kind in ["sourceControl", "fileSystem", "registry"] for entry in dependency.get(kind) or [] if entry.get("identity")],
        "products": products,
        "targets": targets,
    }

def _xcode_swift_package_plugin_plan(package, packages, target, target_ids, product_ids, platform, resolved_traits, descriptions):
    # A target's build-tool plugins, in the order it applies them, with the
    # package graph each one is told about. The plugins are compiled once by
    # their own targets; this target only runs them.
    identity = package["identity"]
    plugins = []
    missing = []
    for usage in target.get("pluginUsages") or []:
        values = usage.get("plugin") or []
        if not values:
            continue
        owner = values[1] if len(values) > 1 else None
        dependency = {"product": [values[0], owner]} if owner else {"byName": [values[0], None]}
        labels = _xcode_swift_package_dependencies({"dependencies": [dependency]}, identity, target_ids, product_ids, "macos", [], {}, "", _xcode_swift_package_dependency_aliases(package["info"]))
        if labels:
            plugins.append({"name": values[0], "label": labels[0]})
        else:
            missing.append(values[0])
    by_identity = {entry["identity"].lower(): entry for entry in packages}
    by_identity[identity.lower()] = package
    order = [identity.lower()]
    for index in range(len(by_identity)):
        if index >= len(order):
            break
        reached = []
        for dependency in by_identity[order[index]]["info"].get("dependencies") or []:
            for kind in ["sourceControl", "fileSystem", "registry"]:
                for source in dependency.get(kind) or []:
                    name = (source.get("identity") or "").lower()
                    if name in by_identity and name not in order and name not in reached:
                        reached.append(name)
        order = order + reached
    described = []
    for current in order:
        key = (current, current == identity.lower(), platform)
        if key not in descriptions:
            descriptions[key] = _xcode_swift_package_plugin_description(by_identity[current], platform, resolved_traits.get(current) or [], key[1])
        described.append(descriptions[key])

    # A package at the workspace root takes its identity from the checkout
    # directory's name. The plan leaves that identity empty, so the graph does
    # not depend on where the workspace is checked out; the plugin request
    # fills it in.
    rooted = {entry["identity"].lower(): True for entry in described if not entry["path"]}
    described = [dict(
        entry,
        identity = "" if entry["identity"].lower() in rooted else entry["identity"],
        dependencies = ["" if name.lower() in rooted else name for name in entry["dependencies"]],
    ) for entry in described]
    return {
        "package": "" if identity.lower() in rooted else identity,
        "plugins": plugins,
        "missing": missing,
        "run_output_free": _xcode_swift_package_tools_version(package["info"])[0] >= 6,
        "packages": described,
    }

def _xcode_swift_package_plugin_spec(ctx, package, target, target_id, target_ids, host_target_ids, host_product_ids, traits, lazy_products, lazy_dependency):
    # A build-tool plugin compiles once, for every target that applies it. The
    # tools its commands run are its dependencies, built for the host.
    capability = target.get("pluginCapability")
    if type(capability) != "dict" or "buildTool" not in capability:
        return None
    identity = package["identity"]
    package_path = package["path"]
    files = package.get("files")
    name = target["name"]
    sources = [path for path in _xcode_swift_package_target_sources(package_path, target if target.get("path") else dict(target, path = "Plugins/" + name), files) if path.endswith(".swift")]
    siblings = {sibling.get("name"): sibling for sibling in package["info"].get("targets") or []}
    tools = []
    deps = []
    for dependency in target.get("dependencies") or []:
        values = dependency.get("byName") or dependency.get("target") or dependency.get("product") or []
        if not values:
            continue
        sibling = None if dependency.get("product") else siblings.get(values[0])
        if sibling and (sibling.get("type") or "") == "binary":
            artifact = _xcode_swift_package_binary_artifact(ctx, package_path, target_ids[identity + "\x1f" + values[0]], sibling, files)
            if artifact and artifact.get("kind") == "apple_artifact_bundle_import":
                tools.append({"bundle": artifact["bundle"]})
                if artifact.get("target"):
                    deps.append("./" + artifact["target"])
            continue
        labels = _xcode_swift_package_dependencies({"dependencies": [dependency]}, identity, host_target_ids, host_product_ids, "macos", traits, lazy_products, lazy_dependency, _xcode_swift_package_dependency_aliases(package["info"]))
        if labels:
            tools.append({"name": values[0], "deps": labels})
            deps.extend(labels)
    return {
        "name": target_id,
        "kind": "swift_package_plugin",
        "deps": _unique(deps),
        "srcs": sources,
        "attrs": {
            "package_path": package_path or ".",
            "plugin_name": name,
            "tools_version": ".".join([str(part) for part in _xcode_swift_package_tools_version(package["info"])]),
            "tools": _json_encode(tools),
            "xcode_developer_dir": (ctx.get("attrs") or ctx.get("attr") or {}).get("xcode_developer_dir") or "",
        },
    }

def _xcode_swift_package_build_tools_spec(ctx, package, packages, target_name, target_id, traits, role, platform, minimum_os, sdk_variant, configuration, clang_warnings, plan):
    dependencies = {}
    for entry in packages:
        pin = entry.get("pin")
        if pin and entry["identity"].lower() != package["identity"].lower():
            locations = [pin.get("location") or ""]
            for parent in packages:
                for dependency in parent["info"].get("dependencies") or []:
                    for source in dependency.get("sourceControl") or []:
                        if (source.get("identity") or "").lower() == entry["identity"].lower():
                            location = source.get("location") or {}
                            for kind in ["remote", "local"]:
                                locations.extend([value.get("urlString") if type(value) == "dict" else value for value in location.get(kind) or []])
            dependencies[entry["identity"].lower()] = _json_encode({"path": entry["path"], "pin": pin, "locations": _unique([location for location in locations if location])})
    return {
        "name": target_id + "_BuildTools",
        "kind": "swift_package_build_tools",
        "deps": _unique([plugin["label"] for plugin in plan["plugins"]]),
        "srcs": [],
        "attrs": {
            "package_path": package["path"] or ".",
            "target_name": target_name,
            "plugin_plan": _json_encode(plan),
            "dependencies": dependencies,
            "per_language_clang_flags": {language: _json_encode(flags) for language, flags in clang_warnings.items()},
            "traits": traits,
            "declares_traits": bool(package["info"].get("traits")),
            "build_role": role,
            "platform": platform,
            "minimum_os": minimum_os,
            "sdk_variant": sdk_variant,
            "configuration": configuration,
            "xcode_developer_dir": (ctx.get("attrs") or ctx.get("attr") or {}).get("xcode_developer_dir") or "",
        },
    }

def _xcode_swift_package_external_prefix(owner_package, path):
    if not owner_package or path.startswith(".struo/"):
        return ""
    if path == owner_package or path.startswith(owner_package + "/"):
        return ""
    return "../" * len(owner_package.split("/")) + path + "/"

def _xcode_local_swift_package_specs(ctx, package_infos, platform, minimum_os, sdk_variant, configuration = "Debug", lazy_products = {}, lazy_dependency = "", target_prefix = "SwiftPackage", root_identities = None, owner_package = None, lower_identities = None, resolved_traits = None, module_aliases = {}, host_module_aliases = None, use_declared_minimum_os = False):
    # Lower source package targets as ordinary Apple libraries. Products group
    # one or more targets, so consumers receive the complete product closure.
    target_ids = {}
    product_ids = {}
    host_target_ids = {}
    host_product_ids = {}
    module_ids = {}
    macro_target_ids = {}
    if resolved_traits == None:
        resolved_traits = _xcode_swift_package_resolved_traits(package_infos, root_identities)
    if host_module_aliases == None:
        host_module_aliases = module_aliases
    for package in package_infos:
        identity = package["identity"]
        # Sources are owner-relative, so an owner cannot lower a local package
        # outside its directory. Depend on the targets that package's own
        # native project emits instead, which it names after its manifest.
        external = _xcode_swift_package_external_prefix(owner_package, package["path"])
        id_identity = (package["info"].get("name") or _basename(package["path"])) if external else identity
        for target in package["info"].get("targets") or []:
            name = target.get("name") or ""
            if name:
                target_id = external + ((package.get("target_names") or {}).get(name) or _xcode_swift_package_target_id(id_identity, name, target_prefix))
                host_target_id = target_id if (target.get("type") or "") in ["binary", "macro", "test", "system"] else target_id + "_MacroHost"
                if (target.get("type") or "") == "macro":
                    macro_target_ids[target_id] = True
                target_ids[identity + "\x1f" + name] = target_id
                target_ids[identity.lower() + "\x1f" + name] = target_id
                host_target_ids[identity + "\x1f" + name] = host_target_id
                host_target_ids[identity.lower() + "\x1f" + name] = host_target_id
                if not external:
                    module_ids[name] = target_id
        for product in package["info"].get("products") or []:
            targets = product.get("targets") or []
            if targets:
                product_name = product.get("name") or ""
                product_target_ids = []
                host_product_target_ids = []
                for target_name in targets:
                    product_target_id = target_ids.get(identity + "\x1f" + target_name) or ""
                    if product_target_id and product_target_id not in product_target_ids:
                        product_target_ids.append(product_target_id)
                    host_product_target_id = host_target_ids.get(identity + "\x1f" + target_name) or ""
                    if host_product_target_id and host_product_target_id not in host_product_target_ids:
                        host_product_target_ids.append(host_product_target_id)
                product_id = product_target_ids[0] if len(product_target_ids) == 1 else product_target_ids
                host_product_id = host_product_target_ids[0] if len(host_product_target_ids) == 1 else host_product_target_ids
                product_ids[identity + "\x1f" + product_name] = product_id
                product_ids[identity.lower() + "\x1f" + product_name] = product_id
                product_ids[product_name] = product_id
                host_product_ids[identity + "\x1f" + product_name] = host_product_id
                host_product_ids[identity.lower() + "\x1f" + product_name] = host_product_id
                host_product_ids[product_name] = host_product_id

    specs = []
    plugin_descriptions = {}
    package_configuration = _xcode_swift_package_configuration(configuration)
    debug_defines = ["DEBUG"] if package_configuration == "debug" else []
    destination_specs = {}
    inherited_minima = {}
    for package in package_infos:
        if lower_identities != None and package["identity"] not in lower_identities:
            continue
        if _xcode_swift_package_external_prefix(owner_package, package["path"]):
            continue
        identity = package["identity"]
        package_path = package["path"]
        files = package.get("files")
        contents = package.get("contents")
        inventory_start = len(specs)
        package_traits = resolved_traits[identity.lower()]
        package_aliases = _xcode_swift_package_dependency_aliases(package["info"])
        allows_sibling_resources = _xcode_version_key((package["info"].get("toolsVersion") or {}).get("_version") or "5.3") >= _xcode_version_key("6.0")
        declared = _xcode_swift_package_minimum_os(package, platform, "", use_declared = True) if use_declared_minimum_os else ""
        package_minimum_os = declared or _xcode_swift_package_minimum_os(package, platform, minimum_os)
        package_host_minimum_os = _xcode_swift_package_minimum_os(package, "macos", "13.0")
        for target in package["info"].get("targets") or []:
            target_type = target.get("type") or ""
            name = target.get("name") or ""
            if name and target_type == "plugin":
                spec = _xcode_swift_package_plugin_spec(ctx, package, target, target_ids[identity + "\x1f" + name], target_ids, host_target_ids, host_product_ids, package_traits, lazy_products, lazy_dependency)
                if spec:
                    specs.append(spec)
                continue
            if not name or target_type not in ["regular", "library", "test", "executable", "binary", "macro", "system"]:
                continue
            target_id = target_ids[identity + "\x1f" + name]
            aliases = (host_module_aliases if target_type == "macro" else module_aliases).get((identity.lower(), name)) or {}
            module_name = aliases.get(name) or name
            alias_flags = [flag for old, new in sorted(aliases.items()) for flag in ["-module-alias", old + "=" + new]]
            has_build_tools = bool(target.get("pluginUsages"))
            if target_type == "system":
                modulemap = _xcode_swift_package_system_modulemap(package_path, target, files)
                if not modulemap:
                    fail("Swift package system target `" + identity + "/" + name + "` has no module.modulemap")
                dependencies = _xcode_swift_package_dependencies(target, identity, target_ids, product_ids, platform, package_traits, lazy_products, lazy_dependency, package_aliases)
                headers = _xcode_swift_package_system_module_headers(package_path, target, files)
                specs.append({
                    "name": target_id,
                    "kind": "apple_system_module",
                    "deps": dependencies,
                    "srcs": [modulemap] + headers,
                    "attrs": {
                        "modulemap": modulemap,
                        "headers": headers,
                        "sdk_dylibs": _xcode_swift_package_system_module_libraries(modulemap, contents),
                    },
                })
                continue
            if target_type == "binary":
                artifact = _xcode_swift_package_binary_artifact(ctx, package_path, target_id, target, files)
                if artifact != None:
                    artifact_target = artifact.get("target") or ""
                    if artifact.get("archive"):
                        archive = _xcode_target_input_path(ctx, artifact["archive"])
                        specs.append({
                            "name": artifact_target,
                            "kind": "archive_extract",
                            "deps": [],
                            "srcs": [archive],
                            "attrs": {"source": archive},
                        })
                    elif artifact_target:
                        artifact_attrs = {
                            "url": artifact["url"],
                            "sha256": artifact["sha256"],
                        }
                        authorization_env = ctx["attr"].get("binary_artifact_authorization_env") or ""
                        if authorization_env:
                            artifact_attrs["authorization_env"] = authorization_env
                        specs.append({
                            "name": artifact_target,
                            "kind": "archive_download",
                            "deps": [],
                            "srcs": [],
                            "attrs": artifact_attrs,
                        })
                    specs.append({
                        "name": target_id,
                        "kind": artifact.get("kind") or "apple_xcframework_import",
                        "deps": ["./" + artifact_target] if artifact_target else [],
                        "srcs": [],
                        "attrs": {
                            "bundle": artifact["bundle"],
                            "platform": platform,
                            "sdk_variant": sdk_variant,
                            "_dependency_inventory": _apple_prebuilt_inventory(ctx, artifact["bundle"]),
                        },
                    })
                continue
            sources = _xcode_swift_package_target_sources(package_path, target, files)
            if not sources and not has_build_tools:
                continue
            default_language_mode = _xcode_swift_package_language_mode(package)
            testing_imports = _xcode_detect_xctest_usage(sources, contents = contents)
            swift_source_count = len(_filter_swift_sources(sources))
            if target_type == "macro":
                flags = _xcode_swift_package_target_flags(target, "macos", default_language_mode, package_traits, package_configuration, swift_source_count)
                build_tools = []
                if has_build_tools:
                    spec = _xcode_swift_package_build_tools_spec(ctx, package, package_infos, name, target_id, package_traits, "tools", "macos", package_host_minimum_os, "simulator", configuration, {}, _xcode_swift_package_plugin_plan(package, package_infos, target, target_ids, product_ids, "macos", resolved_traits, plugin_descriptions))
                    specs.append(spec)
                    build_tools = ["./" + spec["name"]]
                dependencies = _xcode_swift_package_dependencies(target, identity, host_target_ids, host_product_ids, "macos", package_traits, lazy_products, lazy_dependency, package_aliases) + build_tools
                specs.append({
                    "name": target_id,
                    "kind": "swift_macro",
                    "deps": dependencies,
                    "srcs": sources,
                    "attrs": {
                        "minimum_os": package_host_minimum_os,
                        "module_name": module_name,
                        "swift_flags": ["-D", "SWIFT_PACKAGE"] + _xcode_swift_package_trait_flags(debug_defines + package_traits) + _xcode_swift_package_name_flags(package) + ["-swift-version", flags["language_mode"]] + flags["swift"] + alias_flags,
                    },
                })
                continue
            # A test target that depends on a macro links the macro's code, and
            # a macro is only ever built for the host. Swift Package Manager
            # answers that by building such a test target for the host too,
            # which carries every one of its dependencies to the host as well.
            # Anything less mixes host and destination builds of the same
            # module in one link.
            tests_a_macro = target_type == "test" and _xcode_swift_package_depends_on_macro(
                target,
                identity,
                target_ids,
                product_ids,
                platform,
                macro_target_ids,
                package_traits,
                lazy_products,
                lazy_dependency,
                package_aliases,
            )
            variants = [{
                "id": target_id,
                "role": "tools" if tests_a_macro else "destination",
                "platform": "macos" if tests_a_macro else platform,
                "minimum_os": package_host_minimum_os if tests_a_macro else package_minimum_os,
                "sdk_variant": "simulator" if tests_a_macro else sdk_variant,
                "target_ids": host_target_ids if tests_a_macro else target_ids,
                "product_ids": host_product_ids if tests_a_macro else product_ids,
            }]
            if target_type != "test":
                variants.append({
                    "id": host_target_ids[identity + "\x1f" + name],
                    "role": "tools",
                    "platform": "macos",
                    "minimum_os": package_host_minimum_os,
                    "sdk_variant": "simulator",
                    "target_ids": host_target_ids,
                    "product_ids": host_product_ids,
                })
            resource_paths, structured_resource_paths = _xcode_swift_package_resource_paths(package_path, target, allows_sibling_resources, files)
            for variant in variants:
                variant_id = variant["id"]
                variant_platform = variant["platform"]
                aliases = (host_module_aliases if variant["role"] == "tools" else module_aliases).get((identity.lower(), name)) or {}
                module_name = aliases.get(name) or name
                alias_flags = [flag for old, new in sorted(aliases.items()) for flag in ["-module-alias", old + "=" + new]]
                flags = _xcode_swift_package_target_flags(target, variant_platform, default_language_mode, package_traits, package_configuration, swift_source_count)
                clang_standards = {"c": [], "cxx": []}
                for language, key in [("c", "cLanguageStandard"), ("cxx", "cxxLanguageStandard")]:
                    standard = package["info"].get(key)
                    if standard:
                        clang_standards[language].append("-std=" + standard)
                build_tools = []
                if has_build_tools:
                    spec = _xcode_swift_package_build_tools_spec(ctx, package, package_infos, name, variant_id, package_traits, variant["role"], variant_platform, variant["minimum_os"], variant["sdk_variant"], configuration, clang_standards, _xcode_swift_package_plugin_plan(package, package_infos, target, target_ids, product_ids, variant_platform, resolved_traits, plugin_descriptions))
                    specs.append(spec)
                    build_tools = ["./" + spec["name"]]
                prebuild_actions = []
                core_data = _xcode_datamodel_sources(ctx, _xcode_swift_package_target_datamodels(package_path, target, files), module_name, "", variant_id, files, contents)
                prebuild_actions.extend(core_data["actions"])
                resource_bundle_name = _xcode_swift_package_resource_bundle_name(package, target) if resource_paths or build_tools else ""
                if resource_bundle_name and (any([source.endswith(".swift") for source in sources]) or (not sources and build_tools)):
                    prebuild_actions.append(_xcode_swift_package_resource_accessor(resource_bundle_name, variant_id, target_type in ["test", "executable"]))
                objc_sources = [source for source in sources if _filter_objc_sources([source])]
                objc_accessor_header = ""
                objc_accessor_source = ""
                if resource_bundle_name and objc_sources:
                    objc_accessor_actions, objc_accessor_header, objc_accessor_source = _xcode_swift_package_objc_resource_accessor(resource_bundle_name, variant_id)
                    prebuild_actions.extend(objc_accessor_actions)
                dependencies = _xcode_swift_package_dependencies(target, identity, variant["target_ids"], variant["product_ids"], variant_platform, package_traits, lazy_products, lazy_dependency, package_aliases) + build_tools
                attrs = {
                    "platform": variant_platform,
                    "minimum_os": variant["minimum_os"],
                    "sdk_variant": variant["sdk_variant"],
                    "defines": ["SWIFT_PACKAGE"] + debug_defines + package_traits,
                    "swift_flags": _xcode_swift_package_name_flags(package) + ["-swift-version", flags["language_mode"]] + flags["swift"] + alias_flags,
                    "clang_flags": flags["clang"],
                    "per_source_clang_flags": {source: _json_encode(clang_standards["cxx" if source.endswith(".mm") or source in _filter_cxx_sources([source]) else "c"] + (["-include", objc_accessor_header] if objc_accessor_header and source in objc_sources else [])) for source in sources if _filter_c_sources([source]) or _filter_cxx_sources([source]) or _filter_objc_sources([source])},
                    "linkopts": flags["link"],
                    "exported_header_dirs": _xcode_swift_package_include_dirs(package_path, target, files),
                    "private_header_dirs": _unique(_xcode_swift_package_target_header_dirs(package_path, target, files) + [_xcode_join(_xcode_join(package_path, _xcode_swift_package_target_path(target)), path) for path in flags["header_search_paths"]]),
                    "private_headers": _xcode_swift_package_target_private_headers(package_path, target, files),
                    "prebuild_actions": prebuild_actions,
                    "resources": resource_paths,
                    "structured_resources": structured_resource_paths,
                    "swift_testing": testing_imports["swift_testing"],
                }
                if objc_accessor_source:
                    attrs["per_source_clang_flags"][objc_accessor_source] = _json_encode(clang_standards["c"])
                if aliases:
                    attrs["module_name"] = module_name
                if _xcode_swift_package_requires_cxx_runtime(sources):
                    attrs["linkopts"] = _apple_unique_linkopts(attrs["linkopts"] + ["-lc++"])
                spec_kind = "apple_library"
                if target_type == "test":
                    spec_kind = "apple_test_bundle"
                    attrs["product_name"] = name
                elif target_type == "executable":
                    attrs.pop("swift_testing")
                    # Swift package `executableTarget` products are lowered as
                    # applications so their `resources`, `structured_resources`,
                    # `swift_testing`, and other library-shape attributes stay
                    # accepted, and so a package test target that depends on the
                    # executable still sees an `apple_application` provider.
                    # The synthesized bundle identifier is dropped once
                    # `apple_executable` accepts the same attribute surface and
                    # is compatible with `apple_test_bundle` deps.
                    spec_kind = "apple_application"
                    attrs["product_name"] = name
                    attrs["bundle_id"] = "dev.struo.swift-package." + identity.lower() + "." + name.lower()
                else:
                    attrs["module_name"] = module_name
                    attrs["exported_deps"] = dependencies
                    attrs["swift_flags"] = attrs["swift_flags"] + ["-enable-testing"]
                    # Swift Package Manager hands the linker every object file a
                    # target produced. Reaching the same result through an
                    # archive means force-loading it, otherwise a file whose only
                    # contribution is a protocol conformance is dropped and the
                    # conformance goes missing at runtime.
                    attrs["alwayslink"] = True
                    attrs["exported_headers"] = _unique(_xcode_swift_package_target_headers(package_path, target, files))
                    attrs["modulemap"] = _xcode_swift_package_target_modulemap(package_path, target, files)
                    attrs["enable_modules"] = True
                    attrs["xctest_support"] = testing_imports["xctest"]
                    attrs["resource_bundle_name"] = resource_bundle_name
                    attrs["resource_bundle_id"] = identity.lower() + "." + name + ".resources" if resource_bundle_name else ""
                specs.append({
                    "name": variant_id,
                    "kind": spec_kind,
                    "deps": dependencies,
                    "srcs": sources,
                    "attrs": attrs,
                })
                if use_declared_minimum_os and variant["role"] == "destination":
                    destination_specs["./" + variant_id] = specs[-1]
                    if not declared:
                        inherited_minima["./" + variant_id] = attrs
        # Native Package.resolved pins are not settled resolver selections.
        if "identity" in (package.get("pin") or {}) and "state" not in package["pin"]:
            inventory = _swiftpm_dependency_inventory(ctx, package["pin"])
            for spec in specs[inventory_start:]:
                if spec["kind"] in ["apple_library", "apple_application", "apple_test_bundle", "apple_system_module", "apple_xcframework_import", "apple_artifact_bundle_import", "swift_macro", "swift_package_plugin"]:
                    spec["attrs"]["_dependency_inventory"] = inventory
    # A consumer cannot import a dependency built for a newer OS. Only lower
    # project defaults, never a package's declared minimum or a host tool.
    pending = destination_specs.values()
    for _ in range(len(inherited_minima)):
        changed = {}
        for consumer in pending:
            version = consumer["attrs"]["minimum_os"]
            for dep in consumer["deps"]:
                if dep in inherited_minima and _xcode_version_key(version) < _xcode_version_key(inherited_minima[dep]["minimum_os"]):
                    inherited_minima[dep]["minimum_os"] = version
                    changed[dep] = destination_specs[dep]
        if not changed:
            break
        pending = changed.values()
    for spec in specs:
        spec["srcs"] = [_xcode_target_input_path(ctx, path) for path in spec["srcs"]]
        spec["attrs"] = _xcode_lowered_attrs(ctx, spec["attrs"], spec["kind"])
    return {"specs": specs, "products": product_ids, "modules": module_ids}

def _xcode_version_key(version):
    parts = (version or "0").split(".")
    major = _xcode_digits(parts[0]) if len(parts) > 0 else 0
    minor = _xcode_digits(parts[1]) if len(parts) > 1 else 0
    return major * 1000 + minor

def _xcode_digits(text):
    out = 0
    for ch in (text or "").elems():
        digit = "0123456789".find(ch)
        if digit < 0:
            return out
        out = out * 10 + digit
    return out

def _xcode_spm_min_os(ctx, objects, native_targets, platform, configuration, project_settings, path_maps):
    key = {
        "ios": "IPHONEOS_DEPLOYMENT_TARGET",
        "macos": "MACOSX_DEPLOYMENT_TARGET",
        "tvos": "TVOS_DEPLOYMENT_TARGET",
        "watchos": "WATCHOS_DEPLOYMENT_TARGET",
        "visionos": "XROS_DEPLOYMENT_TARGET",
    }.get(platform)
    if not key:
        return "11.0"
    # A source package can be consumed by targets with different deployment
    # targets. Compile its shared module for the lowest target, which keeps it
    # importable by every consumer. This mirrors the compatibility direction of
    # Apple framework imports: a higher-minimum app can use a lower-minimum
    # module, whereas an extension targeting an earlier OS cannot import a
    # module compiled only for a later one.
    best = _xcode_scalar(project_settings.get(key))
    for target in native_targets:
        config_list = objects.get(target.get("buildConfigurationList")) or {}
        layers = _xcode_config_setting_layers(ctx, objects, config_list, configuration, path_maps, lower = project_settings)
        xcconfig, inline = layers["settings"]
        settings = _xcode_merge_setting_layers(xcconfig, [inline])
        value = _xcode_scalar(settings.get(key))
        if value and (not best or _xcode_version_key(value) < _xcode_version_key(best)):
            best = value
    return best or "11.0"

# ---------------------------------------------------------------------------
# Target graph
# ---------------------------------------------------------------------------

def _xcode_target_dependencies(objects, target, platform = ""):
    # Resolve PBXTargetDependency -> target name for native target dependencies.
    names = []
    for dep_id in target.get("dependencies") or []:
        dep = objects.get(dep_id) or {}
        if not _xcode_build_file_matches_platform(dep, platform):
            continue
        proxy = objects.get(dep.get("targetProxy")) or {}
        remote = dep.get("target")
        if remote == None:
            remote = proxy.get("remoteGlobalIDString")
        remote_target = objects.get(remote) or {}
        if remote_target.get("isa") == "PBXNativeTarget":
            names.append(remote_target.get("name") or "")
        elif proxy.get("remoteInfo"):
            # The referenced target lives in another project of the workspace
            # (for example a CocoaPods library in `Pods.xcodeproj`). Its id is not
            # in this project's objects, but the proxy records its name, which
            # resolves against the workspace-wide name map.
            names.append(proxy.get("remoteInfo"))
    return [name for name in names if name]

def _xcode_product_dependency_key(name):
    value = name or ""
    for suffix in [".framework", ".a", ".dylib"]:
        if _ends_with(value, suffix):
            value = value[:len(value) - len(suffix)]
    return _xcode_sanitized_target_name(value).replace("_", "-").lower()

def _xcode_realpath(path):
    absolute = _xcode_abs(path)
    if not host_path_exists(absolute):
        return ""
    return host_path_canonicalize(absolute)

def _xcode_xcframework_name_map(specs):
    names = {}
    for spec in specs:
        bundle = spec["attrs"]["bundle"]
        name = spec["name"]
        names[bundle] = name
        resolved = _xcode_realpath(bundle)
        if resolved and resolved not in names:
            names[resolved] = name
    return names

def _xcode_framework_product_dependencies(objects, target, name_to_id, native_by_name, platform, phases = ["PBXFrameworksBuildPhase", "PBXCopyFilesBuildPhase"], link_archives = True):
    # Package and pod integration commonly link a target only through a
    # BUILT_PRODUCTS_DIR product reference in a link or copy phase. Recover the
    # target edge so compiler modules and archives flow to the native consumer.
    available = {}
    archives = {}
    archive_paths = {}
    for name in name_to_id.keys():
        available[_xcode_product_dependency_key(name)] = name
        producer = native_by_name.get(name)
        if producer and producer.get("productType") == "com.apple.product-type.library.static" and producer.get("productReference"):
            archives[producer["productReference"]] = name
            product = objects.get(producer["productReference"]) or {}
            path = _xcode_normalize_path(product.get("path"))
            if path and product.get("sourceTree") == "BUILT_PRODUCTS_DIR":
                archive_paths[path] = name if path not in archive_paths else None
    names = []
    for phase_id in target.get("buildPhases") or []:
        phase = objects.get(phase_id) or {}
        if phase.get("isa") not in phases:
            continue
        for build_file_id in phase.get("files") or []:
            build_file = objects.get(build_file_id) or {}
            if not _xcode_build_file_matches_platform(build_file, platform):
                continue
            ref = build_file.get("fileRef")
            file_ref = objects.get(ref) or {}
            if file_ref.get("sourceTree") != "BUILT_PRODUCTS_DIR":
                continue
            # Separate file references can name the same built archive.
            archive = archives.get(ref) or archive_paths.get(_xcode_normalize_path(file_ref.get("path")))
            if archive and (not link_archives or phase.get("isa") != "PBXFrameworksBuildPhase"):
                continue
            name = file_ref.get("name") or file_ref.get("path") or ""
            dependency = archive or available.get(_xcode_product_dependency_key(name)) or ""
            if dependency and dependency not in names:
                names.append(dependency)
    return names

def _xcode_framework_embed_header_exclusions(objects, target, platform, subs):
    if not _xcode_info_plist_bool(_xcode_resolve_vars(subs.get("REMOVE_HEADERS_FROM_EMBEDDED_BUNDLES", "YES"), subs)):
        return {}
    return _xcode_embedded_product_refs(
        objects, target, subs, platform,
        {"10": "", "16": subs["FRAMEWORKS_FOLDER_PATH"]},
        "RemoveHeadersOnCopy",
    )

def _xcode_framework_embed_exclusion_selectors(objects, refs, native_products, file_paths, xcframework_names):
    selectors = []
    imports = []
    for ref in refs:
        if ref in native_products:
            selectors.append("./" + native_products[ref])
            continue
        file_ref = objects.get(ref) or {}
        if file_ref.get("sourceTree") == "BUILT_PRODUCTS_DIR":
            product = _basename(_xcode_file_ref_path({}, file_ref))
            if _ends_with(product, ".framework"):
                selectors.append(product)
            continue
        bundle = file_paths.get(ref) or _xcode_file_ref_path({}, file_ref)
        if _ends_with(bundle, ".xcframework"):
            dependency = _xcode_xcframework_dependency(bundle, xcframework_names)
            if dependency:
                imports.append(dependency)
    return _unique(selectors), _unique(imports)

def _xcode_embedded_product_refs(objects, target, subs, platform, destinations, attribute = ""):
    product_refs = {}
    for phase_id in target.get("buildPhases") or []:
        phase = objects.get(phase_id) or {}
        destination = destinations.get(_xcode_scalar(phase.get("dstSubfolderSpec")))
        if phase.get("isa") != "PBXCopyFilesBuildPhase" or destination == None:
            continue
        if _xcode_info_plist_bool(_xcode_scalar(phase.get("runOnlyForDeploymentPostprocessing"))) and not _xcode_info_plist_bool(_xcode_resolve_vars(subs.get("DEPLOYMENT_POSTPROCESSING") or "", subs)):
            continue
        phase_destination = _xcode_normalize_path(_xcode_resolve_vars(phase.get("dstPath") or "", subs))
        if phase_destination != destination:
            continue
        for file_id in phase.get("files") or []:
            build_file = objects.get(file_id) or {}
            ref = build_file.get("fileRef") or build_file.get("productRef")
            if not ref or not _xcode_build_file_matches_platform(build_file, platform):
                continue
            if attribute and attribute not in _xcode_setting_to_list((build_file.get("settings") or {}).get("ATTRIBUTES")):
                continue
            product_refs[ref] = True
    return product_refs

def _xcode_test_framework_embed_deps(objects, refs, native_by_name, name_to_id, file_paths, xcframework_names):
    if not refs:
        return []
    native_products = {target.get("productReference"): name for name, target in native_by_name.items()}
    available = {_xcode_product_dependency_key(name): name for name in name_to_id}
    deps = []
    for ref_id in refs:
        ref = objects.get(ref_id) or {}
        if ref.get("isa") == "XCSwiftPackageProductDependency":
            return None
        path = file_paths.get(ref_id) or _xcode_file_ref_path({}, ref)
        if path.endswith(".xcframework"):
            dependency = _xcode_xcframework_dependency(path, xcframework_names)
            if not dependency:
                return None
            deps.append("./" + dependency)
        elif path.endswith(".framework"):
            name = native_products.get(ref_id)
            if not name and (ref.get("sourceTree") == "BUILT_PRODUCTS_DIR" or ref.get("isa") == "PBXReferenceProxy"):
                name = available.get(_xcode_product_dependency_key(_basename(path)))
            if not name:
                return None
            deps.append(_xcode_dep_ref(name_to_id, name))
    return _unique(deps)

def _xcode_watch_application_dependencies(ctx, objects, target, native_by_name, subs, project_settings, configuration, path_maps):
    product_refs = _xcode_embedded_product_refs(objects, target, subs, "ios", {"16": subs["CONTENTS_FOLDER_PATH"] + "/Watch"})
    if not product_refs:
        return []
    names = []
    for name, candidate in native_by_name.items():
        if candidate == target or candidate.get("productReference") not in product_refs or _xcode_product_kind(candidate.get("productType") or "") not in ["application", "watch_app"]:
            continue
        config_list = objects.get(candidate.get("buildConfigurationList")) or {}
        target_layers = _xcode_config_setting_layers(ctx, objects, config_list, configuration, path_maps, lower = project_settings)
        settings = _xcode_merge_setting_layers(project_settings, target_layers["settings"], ctx["attr"].get("build_settings") or {})
        if _xcode_effective_platform(settings, project_settings) == "watchos":
            names.append(name)
    return names

def _xcode_xcframework_dependency(bundle, xcframework_names):
    bundle = _xcode_workspace_relative(bundle)
    return xcframework_names.get(bundle) or xcframework_names.get(_xcode_realpath(bundle)) or ""

def _xcode_xcframework_dependencies(objects, target, file_paths, xcframework_names, platform, linked = None):
    # A prebuilt XCFramework has no PBXTargetDependency. Its ownership is
    # expressed by a build phase, including custom Copy Files phases used for
    # static XCFramework dependencies, so recover the graph edge from the
    # phase instead of guessing from the bundle path.
    dependencies = []
    for phase_id in target.get("buildPhases") or []:
        phase = objects.get(phase_id) or {}
        if phase.get("isa") not in ["PBXFrameworksBuildPhase", "PBXCopyFilesBuildPhase"]:
            continue
        for build_file_id in phase.get("files") or []:
            build_file = objects.get(build_file_id) or {}
            if not _xcode_build_file_matches_platform(build_file, platform):
                continue
            file_ref_id = build_file.get("fileRef")
            file_ref = objects.get(file_ref_id) or {}
            bundle = file_paths.get(file_ref_id) or _xcode_file_ref_path({}, file_ref)
            if not _ends_with(bundle, ".xcframework"):
                continue
            dependency = _xcode_xcframework_dependency(bundle, xcframework_names)
            if dependency and dependency not in dependencies:
                dependencies.append(dependency)
            if linked != None and dependency and phase["isa"] == "PBXFrameworksBuildPhase" and dependency not in linked:
                linked.append(dependency)
    return dependencies

def _xcode_xcframework_module_map(objects, file_paths, xcframework_names):
    modules = {}
    for file_ref_id, file_ref in objects.items():
        if file_ref.get("isa") != "PBXFileReference":
            continue
        bundle = file_paths.get(file_ref_id) or _xcode_file_ref_path({}, file_ref)
        bundle = _xcode_workspace_relative(bundle)
        if not _ends_with(bundle, ".xcframework"):
            continue
        dependency = xcframework_names.get(bundle) or xcframework_names.get(_xcode_realpath(bundle)) or ""
        if not dependency:
            continue
        name = file_ref.get("name") or _basename(bundle)
        if _ends_with(name, ".xcframework"):
            name = name[:len(name) - len(".xcframework")]
        key = _xcode_product_dependency_key(name)
        if key and key not in modules:
            modules[key] = dependency
    return modules

def _xcode_xcframework_dependency_ids(spec_name, module_symbols, module_targets):
    dependencies = []
    for symbol in module_symbols:
        dependency = module_targets.get(_xcode_product_dependency_key(symbol.strip())) or ""
        if dependency and dependency != spec_name and dependency not in dependencies:
            dependencies.append(dependency)
    return dependencies

def _xcode_xcframework_reaches_dependency(start, target, specs):
    pending = [start]
    seen = {}
    for index in range(len(specs)):
        if index >= len(pending):
            break
        current = pending[index]
        if current == target:
            return True
        if current in seen:
            continue
        seen[current] = True
        spec = specs.get(current) or {}
        for dependency in spec.get("deps") or []:
            dependency_name = dependency[2:] if dependency.startswith("./") else dependency
            if dependency_name not in seen and dependency_name not in pending:
                pending.append(dependency_name)
    return False

def _xcode_acyclic_xcframework_dependencies(spec_name, dependencies, specs):
    return [
        dependency
        for dependency in dependencies
        if not _xcode_xcframework_reaches_dependency(dependency, spec_name, specs)
    ]

def _xcode_xcframework_selected_library(spec):
    attrs = spec.get("attrs") or {}
    bundle = attrs.get("bundle") or ""
    if not bundle:
        return None
    absolute_info = _xcode_abs(bundle + "/Info.plist")
    if not host_file_exists(absolute_info):
        return None
    data = _apple_plist_file(absolute_info)
    platform = attrs.get("platform") or ""
    sdk_variant = attrs.get("sdk_variant") or "simulator"
    wanted_arch = attrs.get("arch") or _apple_default_arch(platform, sdk_variant)
    return _apple_xcframework_select_library(data, platform, sdk_variant, wanted_arch)

def _xcode_xcframework_selected_slice(spec):
    library = _xcode_xcframework_selected_library(spec)
    return _xcode_abs(spec["attrs"]["bundle"] + "/" + library["LibraryIdentifier"]) if library != None else ""

def _xcode_xcframework_selected_modules(spec):
    attrs = spec["attrs"]
    override = attrs.get("module_name")
    selected = _xcode_xcframework_selected_library(spec)
    if not selected:
        return [override] if override else []
    library = selected.get("LibraryPath") or selected.get("BinaryPath") or ""
    if library.endswith(".framework"):
        return [override or _basename(library)[:-len(".framework")]]
    if not library:
        return [override] if override else []
    slice_path = _xcode_abs(attrs["bundle"] + "/" + selected["LibraryIdentifier"])
    files = host_command([host_which("find"), "-L", slice_path, "-type", "f", "-name", "*.modulemap"]).split("\n")
    headers = selected.get("HeadersPath")
    modulemaps = _apple_xcframework_archive_modulemaps(files, slice_path + "/" + headers if headers else "")
    modules = [module for path in modulemaps for module in _xcode_modulemap_declared_modules(host_file_read(path))]
    if override:
        modules.append(override)
    return modules or [_apple_xcframework_static_library_name(library)]

def _xcode_modulemap_string(text):
    encoded = []
    skip = 0
    escapes = {"a": 7, "b": 8, "e": 27, "E": 27, "f": 12, "n": 10, "r": 13, "t": 9, "v": 11}
    digits = "0123456789abcdef"
    for index, char in enumerate(text.elems()):
        if index < skip:
            continue
        if char != "\\" or index + 1 == len(text):
            encoded.append(char.replace("%", "%25"))
            continue
        escaped = text[index + 1]
        skip = index + 2
        if escaped in "01234567x":
            start = index + 2 if escaped == "x" else index + 1
            end = start
            alphabet = digits if escaped == "x" else "01234567"
            limit = len(text) if escaped == "x" else min(len(text), start + 3)
            for position in range(start, limit):
                if text[position].lower() not in alphabet:
                    break
                end = position + 1
            if end == start:
                return None
            byte = int(text[start:end], 16 if escaped == "x" else 8) % 256
            encoded.append("%" + digits[byte // 16] + digits[byte % 16])
            skip = end
        elif escaped in escapes:
            byte = escapes[escaped]
            encoded.append("%" + digits[byte // 16] + digits[byte % 16])
        elif escaped in ["u", "U"]:
            end = index + 2 + (4 if escaped == "u" else 8)
            value = text[index + 2:end].lower()
            if len(value) != end - index - 2 or not all([digit in digits for digit in value.elems()]):
                return None
            encoded.append(chr(int(value, 16)).replace("%", "%25"))
            skip = end
        elif escaped == "\r":
            skip = index + 3 if text[index + 2:index + 3] == "\n" else index + 2
        elif escaped != "\n":
            encoded.append(escaped.replace("%", "%25"))
    return percent_decode("".join(encoded))

def _xcode_modulemap_top_level_names(text, externals = None):
    identifiers = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_0123456789"
    tokens = _xcode_modulemap_tokens(text, structural = True, raw_literals = True)
    depth = 0
    names = []
    for index, token in enumerate(tokens):
        if token == "{":
            depth += 1
        elif token == "}":
            depth -= 1
        elif not depth and token == "module" and index + 2 < len(tokens):
            name = tokens[index + 1]
            name = _xcode_modulemap_string(name[1:]) if name.startswith('"') else name
            following = tokens[index + 2]
            if index > 0 and tokens[index - 1] == "extern":
                if externals != None and following.startswith('"'):
                    reference = _xcode_modulemap_string(following[1:])
                    if name and reference:
                        externals.append((name, reference))
            elif following in ["{", "["] and name and all([ch in identifiers for ch in name.elems()]):
                names.append(name)
    return names if depth == 0 else []

def _xcode_modulemap_provided_names(modulemap):
    frontier = [(modulemap, None)]
    seen = {}
    names = []
    for _ in range(1024):
        if not frontier:
            return _unique(names)
        following = []
        for path, expected in frontier:
            key = (path, expected)
            if key in seen:
                continue
            seen[key] = True
            if not host_file_exists(path):
                continue
            externals = []
            declared = _xcode_modulemap_top_level_names(host_file_read(path), externals)
            names.extend([name for name in declared if expected == None or name == expected])
            for name, reference in externals:
                if expected == None or name == expected:
                    following.append((_xcode_join(_parent_dir(path), reference), name))
        frontier = following
    fail("external module-map references exceed 1024 levels: " + modulemap)

def _xcode_xcframework_provided_modules(spec, require_link_input = False):
    library = _xcode_xcframework_selected_library(spec)
    if library == None:
        return []
    identifier = library["LibraryIdentifier"]
    library_path = library.get("LibraryPath") or library.get("BinaryPath") or ""
    headers = library.get("HeadersPath") or ""
    if not library_path or any([path.startswith("/") or ".." in path.split("/") for path in [identifier, library_path, headers]]):
        return []
    slice_path = spec["attrs"]["bundle"] + "/" + identifier
    if require_link_input:
        # A standalone dynamic library can expose a module map without
        # contributing a link input in the Apple graph.
        is_framework = library_path.endswith(".framework")
        if not is_framework and not library_path.endswith(".a"):
            return []
        binary_path = library.get("BinaryPath") or (library_path + "/" + _basename(library_path)[:-len(".framework")] if is_framework else library_path)
        if binary_path.startswith("/") or ".." in binary_path.split("/") or not host_file_exists(_xcode_abs(slice_path + "/" + binary_path)):
            return []
        if not is_framework and binary_path != library_path and not host_file_exists(_xcode_abs(slice_path + "/" + library_path)):
            return []
    if library_path.endswith(".framework"):
        name = _basename(library_path)[:-len(".framework")]
        modules = slice_path + "/" + library_path + "/Modules"
        modulemap = modules + "/module.modulemap"
        if name in _xcode_modulemap_provided_names(_xcode_abs(modulemap)):
            return [name]
        swiftmodule = _xcode_abs(modules + "/" + name + ".swiftmodule")
        attrs = spec["attrs"]
        platform = attrs["platform"]
        variant = attrs.get("sdk_variant") or "simulator"
        arch = attrs.get("arch") or _apple_default_arch(platform, variant)
        triple = _apple_swiftmodule_triple(platform, variant, arch, False)
        if host_file_exists(swiftmodule) or any([host_file_exists(swiftmodule + "/" + stem + suffix) for stem in [triple, arch] for suffix in [".swiftmodule", ".swiftinterface"]]):
            return [name]
        return []
    absolute_slice = _xcode_abs(slice_path)
    if not host_path_exists(absolute_slice):
        return []
    headers_dir = absolute_slice + "/" + headers if headers else ""
    paths = host_command([host_which("find"), "-L", absolute_slice])
    files = []
    for path in paths.split("\n"):
        if not path:
            continue
        if host_file_exists(path):
            if path.endswith(".modulemap"):
                files.append(path)
        else:
            # Resolution reuse checks directory membership, not find's stdout.
            host_read_dir(path)
    maps = _apple_xcframework_archive_modulemaps(files, headers_dir)
    return _unique([name for modulemap in maps for name in _xcode_modulemap_provided_names(modulemap)])

def _xcode_xcframework_selected_swiftmodules(spec):
    absolute_slice = _xcode_xcframework_selected_slice(spec)
    if not absolute_slice:
        return []
    return [
        path
        for path in host_command([host_which("find"), "-L", absolute_slice, "-type", "f", "-name", "*.swiftmodule"]).split("\n")
        if path
    ]

def _xcode_xcframework_selected_swiftinterfaces(spec):
    absolute_slice = _xcode_xcframework_selected_slice(spec)
    if not absolute_slice:
        return []
    # A slice can carry an interface per architecture, and each one's imports
    # matter only to that architecture. The import builds the architecture its
    # attributes select, so only that interface describes its requirements.
    attrs = spec["attrs"]
    arch = attrs.get("arch") or _apple_default_arch(attrs["platform"], attrs.get("sdk_variant") or "simulator")
    interfaces = []
    for path in host_command([host_which("find"), "-L", absolute_slice, "-type", "f", "-name", "*.swiftinterface"]).split("\n"):
        parts = path.split("/")
        if not path:
            continue
        if len(parts) > 1 and parts[-2].endswith(".swiftmodule"):
            name = parts[-1]
            interface_arch = name.split("-apple-")[0] if "-apple-" in name else name.split(".")[0]
            if interface_arch != arch:
                continue
        interfaces.append(path)
    return interfaces

_XCODE_IMPORT_KIND_KEYWORDS = ["struct", "class", "enum", "protocol", "typealias", "func", "var", "let", "actor"]

def _xcode_swiftinterface_imports(text):
    # A textual interface lists the module's imports verbatim, optionally
    # prefixed by attributes (`@_exported`, `@preconcurrency`, ...) and
    # optionally scoped (`import struct Foo.Bar`).
    names = []
    for line in text.split("\n"):
        stripped = line.strip()
        for _ in range(4):
            if not stripped.startswith("@"):
                break
            space = stripped.find(" ")
            stripped = stripped[space + 1:].strip() if space >= 0 else ""
        if not stripped.startswith("import "):
            continue
        rest = stripped[len("import "):].strip()
        first = rest.split(" ")[0]
        if first in _XCODE_IMPORT_KIND_KEYWORDS:
            rest = rest[len(first):].strip()
        module = rest.split(" ")[0].split(".")[0].split(";")[0]
        if module and _xcode_probe_module_name(module) and module not in names:
            names.append(module)
    return names

_XCODE_PROBE_SDKS = {
    "ios": ("iphoneos", "iphonesimulator", "ios"),
    "macos": ("macosx", "macosx", "macos"),
    "tvos": ("appletvos", "appletvsimulator", "tvos"),
    "watchos": ("watchos", "watchsimulator", "watchos"),
    "visionos": ("xros", "xrsimulator", "xros"),
    "xros": ("xros", "xrsimulator", "xros"),
}

def _xcode_probe_module_name(name):
    for ch in name.elems():
        if not (ch.isalnum() or ch == "_"):
            return False
    return len(name) > 0

def _xcode_probe_missing_modules(output):
    names = []
    for line in output.split("\n"):
        index = line.find("missing required module")
        if index < 0:
            continue
        pieces = line[index:].split("'")
        for position in range(1, len(pieces), 2):
            name = pieces[position]
            if name and name not in names:
                names.append(name)
    return names

def _xcode_xcframework_serialized_imports(spec, module_files):
    # A prebuilt Swift module records its exact import list, and loading it
    # with the compiler reports every required module that the probe SDK and
    # search paths cannot resolve. Those unresolved names are precisely the
    # non-SDK requirement edges of this XCFramework, so no symbol scan is
    # involved and false candidates cannot appear.
    absolute_slice = _xcode_xcframework_selected_slice(spec)
    if not absolute_slice:
        return []
    interface_imports = []
    interface_files = _xcode_xcframework_selected_swiftinterfaces(spec)
    if interface_files:
        text = host_command(
            [host_which("sh"), "-c", "cat \"$@\" 2>/dev/null; exit 0", "swift-interface-read"] + interface_files,
        )
        interface_imports = _xcode_swiftinterface_imports(text)
    # The compiler probe needs an installed Xcode, so with committed facts the
    # textual interfaces are the only source and binary-only modules
    # contribute no edges.
    if not module_files or _apple_xcode_facts():
        return interface_imports
    attrs = spec.get("attrs") or {}
    sdk_names = _XCODE_PROBE_SDKS.get(attrs.get("platform") or "ios")
    if not sdk_names:
        return []
    device_sdk, simulator_sdk, triple_os = sdk_names
    sdk_variant = attrs.get("sdk_variant") or "simulator"
    simulator = sdk_variant == "simulator" and triple_os != "macos"
    sdk_name = simulator_sdk if simulator else device_sdk
    xcrun = host_which("xcrun")
    sdk_path = host_command([xcrun, "--sdk", sdk_name, "--show-sdk-path"]).strip()
    sdk_version = host_command([xcrun, "--sdk", sdk_name, "--show-sdk-version"]).strip()
    if not sdk_path or not sdk_version:
        return []
    arch = attrs.get("arch") or _apple_default_arch(attrs.get("platform") or "ios", sdk_variant)
    target = arch + "-apple-" + triple_os + sdk_version + ("-simulator" if simulator else "")
    include_dirs = []
    module_names = []
    for path in module_files:
        parts = path.split("/")
        if len(parts) < 2:
            continue
        parent = parts[-2]
        if _ends_with(parent, ".swiftmodule"):
            module_name = parent[:len(parent) - len(".swiftmodule")]
            include_dir = "/".join(parts[:-2])
        else:
            module_name = parts[-1][:len(parts[-1]) - len(".swiftmodule")]
            include_dir = "/".join(parts[:-1])
        if module_name and module_name not in module_names:
            module_names.append(module_name)
        if include_dir and include_dir not in include_dirs:
            include_dirs.append(include_dir)
    imports = list(interface_imports)
    for module_name in module_names:
        if not _xcode_probe_module_name(module_name):
            continue
        argv = [
            host_which("sh"),
            "-c",
            "module=\"$1\"; shift; printf 'import %s\\n' \"$module\" | \"$@\" 2>&1; exit 0",
            "swift-import-probe",
            module_name,
            host_which("swiftc"),
            "-typecheck",
            "-",
            "-sdk",
            sdk_path,
            "-target",
            target,
            "-F",
            absolute_slice,
        ]
        for include_dir in include_dirs:
            argv += ["-I", include_dir]
        for name in _xcode_probe_missing_modules(host_command(argv)):
            if name not in imports:
                imports.append(name)
    return imports

def _xcode_attach_xcframework_module_dependencies(specs, module_targets):
    xcframeworks = {
        spec["name"]: spec
        for spec in specs
        if spec.get("kind") == "apple_xcframework_import"
    }
    local_archives = {"./" + spec["name"]: True for spec in specs if spec.get("kind") == "archive_extract"}
    pending = []
    for spec in specs:
        if spec.get("kind") == "apple_xcframework_import":
            continue
        for dependency in spec.get("deps") or []:
            dependency_name = dependency[2:] if dependency.startswith("./") else dependency
            if dependency_name in xcframeworks and dependency_name not in pending:
                pending.append(dependency_name)
    seen = {}
    import_cache = {}
    for index in range(len(xcframeworks)):
        if index >= len(pending):
            break
        spec_name = pending[index]
        if spec_name in seen:
            continue
        seen[spec_name] = True
        spec = xcframeworks[spec_name]
        if any([dependency in local_archives for dependency in spec.get("deps") or []]):
            continue
        attrs = spec.get("attrs") or {}
        bundle = attrs.get("bundle") or ""
        cache_key = "\x00".join([_xcode_realpath(bundle) or bundle, attrs.get("platform") or "", attrs.get("sdk_variant") or "", attrs.get("arch") or ""])
        serialized_imports = import_cache.get(cache_key)
        if serialized_imports == None:
            module_files = _xcode_xcframework_selected_swiftmodules(spec)
            serialized_imports = _xcode_xcframework_serialized_imports(spec, module_files)
            import_cache[cache_key] = serialized_imports
        candidate_dependencies = _xcode_xcframework_dependency_ids(spec_name, serialized_imports, module_targets)
        dependencies = _xcode_acyclic_xcframework_dependencies(spec_name, candidate_dependencies, xcframeworks)
        spec["deps"] = _unique((spec.get("deps") or []) + ["./" + dependency for dependency in dependencies])
        for dependency in dependencies:
            if dependency in xcframeworks and dependency not in seen and dependency not in pending:
                pending.append(dependency)

def _xcode_sanitized_target_name(name):
    out = []
    for ch in name.elems():
        if ch == "/" or ch == "\\" or ch == ":":
            out.append("_")
        elif ch == " ":
            out.append("_")
        else:
            out.append(ch)
    return "".join(out)

def _xcode_product_kind(product_type):
    # Application variants: plain apps, iMessage apps, App Clips
    # (on-demand-install-capable), and the iOS container that ships a watch app.
    if product_type in [
        "com.apple.product-type.application",
        "com.apple.product-type.application.messages",
        "com.apple.product-type.application.on-demand-install-capable",
        "com.apple.product-type.application.watchapp2-container",
    ]:
        return "application"
    if product_type == "com.apple.product-type.framework" or product_type == "com.apple.product-type.framework.static":
        return "framework"
    if product_type in ["com.apple.product-type.library.static", "com.apple.product-type.library.dynamic"]:
        return "library"
    if product_type in ["com.apple.product-type.bundle.unit-test", "com.apple.product-type.bundle.ui-testing"]:
        return "test"
    if product_type == "com.apple.product-type.system-extension":
        return "system_extension"
    if _xcode_is_extension_product(product_type):
        return "extension"
    if product_type in ["com.apple.product-type.application.watchapp2", "com.apple.product-type.application.watchapp"]:
        return "watch_app"
    if product_type == "com.apple.product-type.bundle":
        return "bundle"
    if product_type in ["com.apple.product-type.tool", "com.apple.product-type.tool.host-build"]:
        return "tool"
    return ""

def _xcode_is_extension_product(product_type):
    if product_type in [
        "com.apple.product-type.app-extension",
        "com.apple.product-type.watchkit2-extension",
        "com.apple.product-type.watchkit-extension",
        "com.apple.product-type.extensionkit-extension",
        "com.apple.product-type.xpc-service",
        "com.apple.product-type.driver-extension",
        "com.apple.product-type.pluginkit-plugin",
        "com.apple.product-type.spotlight-importer",
        "com.apple.product-type.xcode-extension",
        "com.apple.product-type.tv-app-extension",
        "com.apple.product-type.tv-broadcast-extension",
    ]:
        return True
    # Specialized extensions carry a suffix, e.g.
    # `com.apple.product-type.app-extension.messages-sticker-pack` and
    # `com.apple.product-type.app-extension.intents-service`.
    return product_type.startswith("com.apple.product-type.app-extension.")

def _xcode_framework_is_static(settings, product_type):
    # Xcode models a static framework either through the dedicated product
    # type or through `MACH_O_TYPE = staticlib` on a regular framework target.
    # Both build an archive: nothing is linked at this node, so lower them
    # through the static library path.
    if product_type == "com.apple.product-type.framework.static":
        return True
    return _xcode_scalar(settings.get("MACH_O_TYPE")) == "staticlib"

def _xcode_supported_sdk_names(settings, substitutions):
    sdks = _xcode_setting_to_list(settings.get(_XCODE_SUPPORTED_PLATFORMS))
    if any(["$" in sdk for sdk in sdks]):
        subs = {key: " ".join(_xcode_setting_to_list(value)) for key, value in settings.items()}
        subs.update(substitutions)
        sdks = _xcode_setting_to_list(_xcode_resolve_vars(" ".join(sdks), subs))
    return [sdk.lower() for sdk in sdks]

def _xcode_effective_platform(settings, project_settings):
    # Prefer `SDKROOT`, then infer from whichever deployment-target setting or
    # `SUPPORTED_PLATFORMS` value is present, since projects that keep their
    # settings in `.xcconfig` files often leave `SDKROOT` unset in the project.
    sdkroot = _xcode_scalar(settings.get("SDKROOT")) or _xcode_scalar(project_settings.get("SDKROOT"))
    if sdkroot:
        return _xcode_platform(sdkroot)
    deployment_platforms = [
        ("MACOSX_DEPLOYMENT_TARGET", "macos"),
        ("TVOS_DEPLOYMENT_TARGET", "tvos"),
        ("WATCHOS_DEPLOYMENT_TARGET", "watchos"),
        ("XROS_DEPLOYMENT_TARGET", "visionos"),
        ("IPHONEOS_DEPLOYMENT_TARGET", "ios"),
    ]
    for key, name in deployment_platforms:
        if _xcode_scalar(settings.get(key)):
            return name
    supported = _xcode_scalar(settings.get("SUPPORTED_PLATFORMS")).lower()
    if "macosx" in supported:
        return "macos"
    if "appletv" in supported:
        return "tvos"
    if "watch" in supported:
        return "watchos"
    if "xr" in supported:
        return "visionos"
    if "iphone" in supported:
        return "ios"
    return "ios"

def _xcode_platform(sdkroot):
    sdk = (sdkroot or "").lower()
    if sdk in ["iphoneos", "iphonesimulator"]:
        return "ios"
    if sdk in ["macosx"]:
        return "macos"
    if sdk in ["appletvos", "appletvsimulator"]:
        return "tvos"
    if sdk in ["watchos", "watchsimulator"]:
        return "watchos"
    if sdk in ["xros", "xrsimulator"]:
        return "visionos"
    return "ios"

def _xcode_minimum_os(settings, platform):
    keys = {
        "ios": "IPHONEOS_DEPLOYMENT_TARGET",
        "macos": "MACOSX_DEPLOYMENT_TARGET",
        "tvos": "TVOS_DEPLOYMENT_TARGET",
        "watchos": "WATCHOS_DEPLOYMENT_TARGET",
        "visionos": "XROS_DEPLOYMENT_TARGET",
    }
    key = keys.get(platform)
    if not key:
        return ""
    return _xcode_scalar(settings.get(key))

def _xcode_scalar(value):
    value = _xcode_xcconfig_value(value)
    if value == None:
        return ""
    if type(value) == "dict" and "list_tokens" in value:
        value = value["list_tokens"]
    if type(value) in ["list", "tuple"]:
        return str(value[0]) if value else ""
    return str(value)

# ---------------------------------------------------------------------------
# Build settings -> Apple target attributes
# ---------------------------------------------------------------------------

def _xcode_clean_flags(flags):
    out = []
    for flag in flags:
        if flag == "$(inherited)" or flag.startswith("$("):
            continue
        if not flag:
            continue
        out.append(flag)
    return out

def _xcode_swift_defines(settings, subs = {}):
    out = []
    for condition in _xcode_setting_to_list(settings.get(_XCODE_SWIFT_CONDITIONS)):
        out.append(_xcode_resolve_vars(condition, subs))
    return _xcode_clean_flags(_unique(out))

def _xcode_clang_defines(settings, subs = {}):
    out = []
    for definition in _xcode_setting_to_list(settings.get(_XCODE_CLANG_DEFINITIONS)):
        out.append(_xcode_resolve_vars(definition, subs))
    return _xcode_clean_flags(_unique(out))

_XCODE_PRODUCTS_DIR_PROBE = "__STRUO_BUILT_PRODUCTS_DIR__"

def _xcode_products_framework_path(resolved, probe, subs):
    prefix = subs.get("BUILT_PRODUCTS_DIR", "") + "/"
    if not resolved.startswith(prefix):
        return ""
    relative = resolved[len(prefix):]
    if probe == _XCODE_PRODUCTS_DIR_PROBE + "/" + relative and relative.split("/", 1)[0].endswith(".framework") and ".." not in relative.split("/"):
        return relative
    return ""

def _xcode_products_modulemap(flag, probe, subs):
    option = "-fmodule-map-file="
    if not flag.startswith(option):
        return ""
    path = _xcode_products_framework_path(flag[len(option):], probe[len(option):], subs)
    return path if path.split("/")[1:] == ["Modules", "module.modulemap"] else ""

def _xcode_swift_flags(settings, subs, list_settings = {}, modulemaps = None):
    probe_subs = dict(subs, BUILT_PRODUCTS_DIR = _XCODE_PRODUCTS_DIR_PROBE) if modulemaps != None else None
    flags = []
    # Keep provenance attached to the argument as the real expansion splices
    # and filters it; the marker must never determine the shape of argv.
    for item in _xcode_swift_flag_items(settings.get("OTHER_SWIFT_FLAGS"), subs, list_settings, budget = [1024 * 1024], probe_subs = probe_subs, assignment = "OTHER_SWIFT_FLAGS"):
        flag = item[0] if type(item) == "tuple" else item
        if not _xcode_clean_flags([flag]):
            continue
        if type(item) == "tuple" and flags and flags[-1] == "-Xcc":
            path = _xcode_products_modulemap(flag, item[1], subs)
            if path:
                modulemaps[len(flags)] = path
        flags.append(flag)
    # `SWIFT_INCLUDE_PATHS` names directories searched for binary Swift
    # modules (for example prebuilt static-library XCFramework slices), which
    # Xcode forwards to the compiler as `-I`.
    for path in _xcode_setting_to_list(settings.get("SWIFT_INCLUDE_PATHS")):
        resolved = _xcode_resolve_vars(path, subs)
        if resolved and "$(" not in resolved:
            flags.extend(["-I", resolved])
    return flags

def _xcode_xcframework_products(imports):
    products = {}
    for name, spec in imports.items():
        selected = _xcode_xcframework_selected_library(spec) or {}
        identifier = selected.get("LibraryIdentifier") or ""
        library = selected.get("LibraryPath") or selected.get("BinaryPath") or ""
        if not identifier or not library.endswith(".framework") or any([path.startswith("/") or ".." in path.split("/") for path in [identifier, library]]):
            continue
        attrs = spec["attrs"]
        key = (attrs.get("platform", "macos"), _basename(library))
        if key not in products:
            products[key] = {}
        products[key][name] = attrs["bundle"] + "/" + identifier + "/" + library
    return products

def _xcode_native_framework_products(specs):
    products = {}
    for spec in specs:
        if spec and spec.get("_native_framework_product"):
            key = (spec["attrs"].get("platform", "macos"), spec["_native_framework_product"])
            products.setdefault(key, []).append(spec["name"])
    return products

def _xcode_reachable_specs(spec, specs_by_name, include_dependency_roles = False):
    seen = {spec["name"]: True}
    frontier = [spec]
    reachable = []
    for _ in range(len(specs_by_name)):
        if not frontier:
            break
        reachable.extend(frontier)
        following = []
        for current in frontier:
            refs = current["deps"]
            if include_dependency_roles and current.get("dependencies"):
                refs = refs + [ref for role_refs in current["dependencies"].values() for ref in role_refs]
            for ref in refs:
                name = ref[2:]
                if name in specs_by_name and name not in seen:
                    seen[name] = True
                    following.append(specs_by_name[name])
        frontier = following
    return reachable

def _xcode_resolve_xcframework_product(path, products, key, direct, inputs, directory = False):
    name = key[1]
    matches = products.get(key) or {}
    linked = {matches[dep]: True for dep in direct if dep in matches}
    choices = linked.keys() if linked else _unique(matches.values())
    if len(choices) != 1:
        return ""
    framework = choices[0]
    source = (framework + path[len(name):]).rstrip("/")
    absolute = _xcode_abs(source)
    if directory:
        exists = host_path_exists(absolute) and not host_file_exists(absolute)
    else:
        exists = host_file_exists(absolute) and not host_symlink_target(absolute)
    if not exists or (source != framework and not host_path_is_within(absolute, _xcode_abs(framework))):
        return ""
    inputs[source] = framework
    return source

def _xcode_unlinked_modulemap_products(spec, candidates, native_products, native_names, products, specs_by_name):
    # An authored map can name a framework staged by another target in the
    # Xcode build, even if the consumer doesn't link that framework.
    platform = spec["attrs"]["platform"]
    keys = {(platform, path.split("/", 1)[0]): True for attr in ["swift_flags", "clang_flags"] for path in candidates[attr].values()}
    unlinked = {}
    for key in keys:
        if key in native_products or key in products:
            continue
        names = native_names.get(key) or []
        if len(names) != 1:
            continue
        producer = specs_by_name[names[0]]
        if not any([reachable["name"] == spec["name"] for reachable in _xcode_reachable_specs(producer, specs_by_name, include_dependency_roles = True)]):
            unlinked[key] = names
    return unlinked

def _xcode_remap_products_paths(ctx, attrs, candidates, consumer, direct, products, native_products, unlinked_products = {}):
    platform = attrs.get("platform", "macos")
    inputs = {}
    native_maps = {}
    for attr in ["swift_flags", "clang_flags"]:
        paths = candidates[attr]
        if not paths:
            continue
        flags = list(attrs[attr])
        native_flags = {}
        for index, path in paths.items():
            key = (platform, path.split("/", 1)[0])
            targets = native_products.get(key) or unlinked_products.get(key)
            if targets:
                if len(targets) == 1 and targets[0] != consumer:
                    native_flags[str(index)] = "./" + targets[0]
            else:
                source = _xcode_resolve_xcframework_product(path, products, key, direct, inputs)
                if source:
                    flags[index] = "-fmodule-map-file=" + source
        attrs[attr] = flags
        if native_flags:
            native_maps[attr] = native_flags
    framework_flags = []
    header_dirs = {}
    for original, path in candidates["headers"].items():
        key = (platform, path.split("/", 1)[0])
        source = "" if key in native_products else _xcode_resolve_xcframework_product(path, products, key, direct, inputs, directory = True)
        if source:
            header_dirs[original] = source
    if header_dirs:
        target_dirs = {_xcode_target_input_path(ctx, path): _xcode_target_input_path(ctx, source) for path, source in header_dirs.items()}
        for attr in ["private_header_dirs", "exported_header_dirs"]:
            if attrs.get(attr):
                attrs[attr] = _unique([target_dirs.get(path, path) for path in attrs[attr]])
        clang_flags = attrs.get("clang_flags") or []
        attrs["clang_flags"] = [header_dirs.get(flag, flag) if i and clang_flags[i - 1] == "-I" else flag for i, flag in enumerate(clang_flags)]
    for path in candidates["frameworks"].values():
        key = (platform, path.split("/", 1)[0])
        source = "" if key in native_products else _xcode_resolve_xcframework_product(path, products, key, direct, inputs, directory = True)
        if source:
            framework_flags.extend(["-F", source])
    if framework_flags:
        for attr in ["swift_flags", "clang_flags"]:
            attrs[attr] = (attrs.get(attr) or []) + framework_flags
    if inputs:
        attrs["_xcode_xcframework_search_inputs"] = inputs
    if native_maps:
        attrs["_xcode_product_modulemaps"] = native_maps
    return attrs

def _xcode_unique_xcframework_imports(specs):
    seen = {}
    imports = {}
    for spec in specs:
        name = spec["name"]
        if name in seen:
            imports.pop(name, None)
        elif spec["kind"] == "apple_xcframework_import":
            imports[name] = spec
        seen[name] = True
    return imports

def _xcode_binary_swift_plugins(settings, subs):
    out = []
    for descriptor in _xcode_setting_to_list(settings.get("SWIFT_LOAD_BINARY_MACROS")):
        resolved = _xcode_resolve_vars(descriptor, subs).replace('"', "")
        if resolved and resolved != "$(inherited)" and not resolved.startswith("$("):
            out.append(resolved)
    return _unique(out)

def _xcode_disabled_autolink_modules(flags):
    modules = []
    for index in range(len(flags)):
        if flags[index] != "-Xfrontend" or index + 3 >= len(flags):
            continue
        option = flags[index + 1]
        if option not in ["-disable-autolink-framework", "-disable-autolink-library"] or flags[index + 2] != "-Xfrontend":
            continue
        module = flags[index + 3]
        if module and module not in modules:
            modules.append(module)
    return modules

def _xcode_swift_feature_name(setting_suffix):
    overrides = {
        "DISABLE_OUTWARD_ACTOR_ISOLATION": "DisableOutwardActorInference",
        "IMPORT_OBJC_FORWARD_DECLS": "ImportObjcForwardDeclarations",
    }
    overridden = overrides.get(setting_suffix)
    if overridden:
        return overridden
    out = ""
    capitalize = True
    for character in setting_suffix.elems():
        if character == "_":
            capitalize = True
        elif capitalize:
            out += character.upper()
            capitalize = False
        else:
            out += character.lower()
    return out

_XCODE_SWIFT_6_UPCOMING_FEATURES = [
    "CONCISE_MAGIC_FILE",
    "DEPRECATE_APPLICATION_MAIN",
    "DISABLE_OUTWARD_ACTOR_ISOLATION",
    "DYNAMIC_ACTOR_ISOLATION",
    "FORWARD_TRAILING_CLOSURES",
    "GLOBAL_ACTOR_ISOLATED_TYPES_USABILITY",
    "GLOBAL_CONCURRENCY",
    "IMPLICIT_OPEN_EXISTENTIALS",
    "IMPORT_OBJC_FORWARD_DECLS",
    "INFER_SENDABLE_FROM_CAPTURES",
    "ISOLATED_DEFAULT_VALUES",
    "NONFROZEN_ENUM_EXHAUSTIVITY",
    "REGION_BASED_ISOLATION",
]

def _xcode_swift_feature_flags(settings):
    settings = dict(settings)
    swift_major = (_xcode_scalar(settings.get("SWIFT_VERSION")) or "5").split(".")[0]
    if "SWIFT_EXPERIMENTAL_FEATURE_DEBUG_DESCRIPTION_MACRO" not in settings:
        settings["SWIFT_EXPERIMENTAL_FEATURE_DEBUG_DESCRIPTION_MACRO"] = "YES"
    if _xcode_scalar(settings.get("SWIFT_APPROACHABLE_CONCURRENCY")).upper() == "YES":
        defaults = ["INFER_ISOLATED_CONFORMANCES", "NONISOLATED_NONSENDING_BY_DEFAULT"]
        if swift_major in ["4", "5"]:
            defaults.extend(["DISABLE_OUTWARD_ACTOR_ISOLATION", "GLOBAL_ACTOR_ISOLATED_TYPES_USABILITY", "INFER_SENDABLE_FROM_CAPTURES"])
        for suffix in defaults:
            key = "SWIFT_UPCOMING_FEATURE_" + suffix
            if key not in settings:
                settings[key] = "YES"
    flags = []
    families = [
        ("SWIFT_UPCOMING_FEATURE_", "-enable-upcoming-feature"),
        ("SWIFT_EXPERIMENTAL_FEATURE_", "-enable-experimental-feature"),
    ]
    for key in sorted(settings.keys()):
        for prefix, compiler_flag in families:
            if not key.startswith(prefix):
                continue
            suffix = key[len(prefix):]
            if swift_major == "6" and prefix == "SWIFT_UPCOMING_FEATURE_" and suffix in _XCODE_SWIFT_6_UPCOMING_FEATURES:
                continue
            mode = _xcode_scalar(settings.get(key)).upper()
            if mode not in ["YES", "MIGRATE"]:
                continue
            feature = _xcode_swift_feature_name(suffix)
            if mode == "MIGRATE":
                feature += ":migrate"
            flags.extend([compiler_flag, feature])
    return flags

def _xcode_swift_language_flags(settings):
    # Translate the Swift language-mode and concurrency build settings into
    # compiler flags. Without these, code written for a specific Swift language
    # version or for main-actor-by-default isolation does not type-check.
    flags = []
    version = _xcode_scalar(settings.get("SWIFT_VERSION"))
    if version:
        major = version.split(".")[0]
        if version == "4.2":
            flags.extend(["-swift-version", "4.2"])
        elif major in ["4", "5", "6"]:
            flags.extend(["-swift-version", major])
    package_name = _xcode_scalar(settings.get("SWIFT_PACKAGE_NAME"))
    if package_name:
        flags.extend(["-package-name", package_name])
    if _xcode_scalar(settings.get("SWIFT_DEFAULT_ACTOR_ISOLATION")) == "MainActor":
        flags.extend(["-default-isolation", "MainActor"])
    if (version or "5").split(".")[0] in ["4", "5"]:
        if _xcode_scalar(settings.get("SWIFT_ENABLE_BARE_SLASH_REGEX", "YES")).upper() == "YES":
            flags.append("-enable-bare-slash-regex")
        concurrency = _xcode_scalar(settings.get("SWIFT_STRICT_CONCURRENCY")).lower()
        if concurrency == "complete":
            flags.extend(["-enable-upcoming-feature", "StrictConcurrency"])
        elif concurrency == "targeted":
            flags.append("-strict-concurrency=targeted")
    if _xcode_scalar(settings.get("APPLICATION_EXTENSION_API_ONLY")).upper() == "YES":
        flags.append("-application-extension")
    flags.extend(_xcode_swift_feature_flags(settings))
    return flags

def _xcode_swift_debug_symbols(settings, subs):
    generate = _xcode_resolve_vars(_xcode_scalar(settings.get("GCC_GENERATE_DEBUGGING_SYMBOLS")), subs).upper()
    if generate in ["NO", "FALSE", "0"]:
        return False
    format = settings.get("SWIFT_DEBUG_INFORMATION_FORMAT", settings.get("DEBUG_INFORMATION_FORMAT", "dwarf"))
    return _xcode_resolve_vars(_xcode_scalar(format), subs) in ["dwarf", "dwarf-with-dsym"]

def _xcode_swift_compilation_flags(settings, swift_source_count = None, swift_flags = []):
    flags = []
    optimization = _xcode_scalar(settings.get("SWIFT_OPTIMIZATION_LEVEL", "-O"))
    if optimization == "-Owholemodule":
        flags.append("-O")
    elif optimization in ["-Onone", "-O", "-Osize", "-Ounchecked"]:
        flags.append(optimization)
    whole_module = (
        optimization == "-Owholemodule" or
        _xcode_scalar(settings.get("SWIFT_COMPILATION_MODE")) == "wholemodule" or
        _xcode_scalar(settings.get("SWIFT_WHOLE_MODULE_OPTIMIZATION")).upper() == "YES"
    )
    if whole_module:
        flags.append("-whole-module-optimization")
    else:
        batch = _xcode_scalar(settings.get("SWIFT_ENABLE_BATCH_MODE")).upper() != "NO"
        if not batch or swift_source_count == None or not _apple_swift_needs_batch_map(swift_flags + ["-enable-batch-mode"]):
            flags.append("-j1")
        elif _apple_swift_driver_job_value(swift_flags, start = 0) == None:
            # Match the driver's default batch size without putting the host's
            # CPU count in the command line (and therefore the shared cache key).
            files_per_batch = 25
            jobs = max(1, min(8, (swift_source_count + files_per_batch - 1) // files_per_batch))
            flags.append("-j" + str(jobs))
        flags.append("-enable-batch-mode" if batch else "-disable-batch-mode")
    return flags

def _xcode_warning_value(settings, subs, name, default = "NO"):
    return _xcode_resolve_vars(_xcode_scalar(settings.get(name, default)), subs).upper()

# Clang.xcspec options in command-line order. Blank dialects apply to every
# C-family compile; aliases name a previously resolved build-setting default.
_XCODE_CLANG_WARNING_OPTIONS = [
    ("CLANG_MODULES_DISABLE_PRIVATE_WARNING", "NO", "modules", {"YES": ["-Wno-private-module"]}),
    ("CLANG_ALLOW_NON_MODULAR_INCLUDES_IN_FRAMEWORK_MODULES", "NO", "modules", {"NO": ["-Wnon-modular-include-in-framework-module", "-Werror=non-modular-include-in-framework-module"]}),
    ("GCC_ENABLE_TRIGRAPHS", "NO", "", {"YES": ["-trigraphs"], "NO": ["-Wno-trigraphs"]}),
    ("CLANG_WARN_UNSAFE_BUFFER_USAGE", "$_UNSAFE_BUFFER_USAGE_DEFAULT", "cxx", {"NO": ["-Wno-unsafe-buffer-usage"], "YES": ["-Wunsafe-buffer-usage"], "YES_ERROR": ["-Werror=unsafe-buffer-usage"]}),
    ("GCC_TREAT_WARNINGS_AS_ERRORS", "NO", "", {"YES": ["-Werror"]}),
    ("CLANG_ENABLE_SECURITY_COMPILER_WARNINGS", "$ENABLE_SECURITY_COMPILER_WARNINGS", "", {"YES": ["-Wbuiltin-memcpy-chk-size", "-Wformat-nonliteral", "-Warray-bounds", "-Warray-bounds-pointer-arithmetic", "-Wsuspicious-memaccess", "-Wsizeof-array-div", "-Wsizeof-pointer-div", "-Wreturn-stack-address"]}),
    ("GCC_TREAT_IMPLICIT_FUNCTION_DECLARATIONS_AS_ERRORS", "NO", "c", {"YES": ["-Werror=implicit-function-declaration"]}),
    ("GCC_TREAT_INCOMPATIBLE_POINTER_TYPE_WARNINGS_AS_ERRORS", "NO", "", {"YES": ["-Werror=incompatible-pointer-types"]}),
    ("GCC_WARN_ABOUT_MISSING_FIELD_INITIALIZERS", "NO", "", {"YES": ["-Wmissing-field-initializers"], "NO": ["-Wno-missing-field-initializers"]}),
    ("GCC_WARN_ABOUT_MISSING_PROTOTYPES", "NO", "", {"YES": ["-Wmissing-prototypes"], "NO": ["-Wno-missing-prototypes"]}),
    ("GCC_WARN_ABOUT_RETURN_TYPE", "NO", "", {"NO": ["-Wno-return-type"], "YES_ERROR": ["-Werror=return-type"]}),
    ("CLANG_WARN_DOCUMENTATION_COMMENTS", "NO", "", {"YES": ["-Wdocumentation"]}),
    ("CLANG_WARN_UNREACHABLE_CODE", "NO", "", {"YES": ["-Wunreachable-code"], "YES_AGGRESSIVE": ["-Wunreachable-code-aggressive"]}),
    ("CLANG_WARN_QUOTED_INCLUDE_IN_FRAMEWORK_HEADER", "NO", "", {"YES": ["-Wquoted-include-in-framework-header"], "YES_ERROR": ["-Wquoted-include-in-framework-header", "-Werror=quoted-include-in-framework-header"]}),
    ("CLANG_WARN_FRAMEWORK_INCLUDE_PRIVATE_FROM_PUBLIC", "NO", "", {"YES": ["-Wframework-include-private-from-public"]}),
    ("CLANG_WARN_NULLABLE_TO_NONNULL_CONVERSION", "NO", "", {"YES": ["-Wnullable-to-nonnull-conversion"]}),
    ("CLANG_WARN_OBJC_IMPLICIT_ATOMIC_PROPERTIES", "NO", "objc", {"YES": ["-Wimplicit-atomic-properties"], "NO": ["-Wno-implicit-atomic-properties"]}),
    ("CLANG_WARN_DIRECT_OBJC_ISA_USAGE", "YES", "", {"NO": ["-Wno-deprecated-objc-isa-usage"], "YES_ERROR": ["-Werror=deprecated-objc-isa-usage"]}),
    ("CLANG_WARN_OBJC_INTERFACE_IVARS", "NO", "objc", {"YES": ["-Wobjc-interface-ivars"], "NO": ["-Wno-objc-interface-ivars"], "YES_ERROR": ["-Werror=objc-interface-ivars"]}),
    ("CLANG_WARN_OBJC_MISSING_PROPERTY_SYNTHESIS", "NO", "objc", {"YES": ["-Wobjc-missing-property-synthesis"]}),
    ("CLANG_WARN_OBJC_ROOT_CLASS", "YES", "", {"NO": ["-Wno-objc-root-class"], "YES_ERROR": ["-Werror=objc-root-class"]}),
    ("CLANG_WARN_OBJC_REPEATED_USE_OF_WEAK", "NO", "objc", {"NO": ["-Wno-arc-repeated-use-of-weak"], "YES": ["-Warc-repeated-use-of-weak", "-Wno-arc-maybe-repeated-use-of-weak"], "YES_AGGRESSIVE": ["-Warc-repeated-use-of-weak", "-Warc-maybe-repeated-use-of-weak"]}),
    ("CLANG_WARN_OBJC_EXPLICIT_OWNERSHIP_TYPE", "NO", "objc", {"YES": ["-Wexplicit-ownership-type"]}),
    ("CLANG_WARN_OBJC_IMPLICIT_RETAIN_SELF", "NO", "objc", {"YES": ["-Wimplicit-retain-self"]}),
    ("GCC_WARN_NON_VIRTUAL_DESTRUCTOR", "NO", "cxx", {"YES": ["-Wnon-virtual-dtor"], "NO": ["-Wno-non-virtual-dtor"]}),
    ("GCC_WARN_HIDDEN_VIRTUAL_FUNCTIONS", "NO", "cxx", {"YES": ["-Woverloaded-virtual"], "NO": ["-Wno-overloaded-virtual"]}),
    ("CLANG_WARN__EXIT_TIME_DESTRUCTORS", "NO", "cxx", {"YES": ["-Wexit-time-destructors"], "NO": ["-Wno-exit-time-destructors"]}),
    ("CLANG_WARN__ARC_BRIDGE_CAST_NONARC", "YES", "objc", {"NO": ["-Wno-arc-bridge-casts-disallowed-in-nonarc"]}),
    ("CLANG_WARN__DUPLICATE_METHOD_MATCH", "NO", "objc", {"YES": ["-Wduplicate-method-match"]}),
    ("GCC_WARN_TYPECHECK_CALLS_TO_PRINTF", "YES", "", {"NO": ["-Wno-format"]}),
    ("GCC_WARN_INITIALIZER_NOT_FULLY_BRACKETED", "NO", "", {"YES": ["-Wmissing-braces"], "NO": ["-Wno-missing-braces"]}),
    ("GCC_WARN_MISSING_PARENTHESES", "YES", "", {"YES": ["-Wparentheses"], "NO": ["-Wno-parentheses"]}),
    ("GCC_WARN_CHECK_SWITCH_STATEMENTS", "YES", "", {"YES": ["-Wswitch"], "NO": ["-Wno-switch"]}),
    ("CLANG_WARN_COMPLETION_HANDLER_MISUSE", "NO", "", {"YES": ["-Wcompletion-handler"]}),
    ("GCC_WARN_UNUSED_FUNCTION", "NO", "", {"YES": ["-Wunused-function"], "NO": ["-Wno-unused-function"]}),
    ("GCC_WARN_UNUSED_LABEL", "NO", "", {"YES": ["-Wunused-label"], "NO": ["-Wno-unused-label"]}),
    ("CLANG_WARN_EMPTY_BODY", "$CLANG_ENABLE_SECURITY_COMPILER_WARNINGS", "", {"YES": ["-Wempty-body"], "NO": ["-Wno-empty-body"]}),
    ("GCC_WARN_UNINITIALIZED_AUTOS", "NO", "", {"YES": ["-Wuninitialized"], "NO": ["-Wno-uninitialized"], "YES_AGGRESSIVE": ["-Wuninitialized", "-Wconditional-uninitialized"]}),
    ("GCC_WARN_UNKNOWN_PRAGMAS", "NO", "", {"YES": ["-Wunknown-pragmas"], "NO": ["-Wno-unknown-pragmas"]}),
    ("GCC_WARN_INHIBIT_ALL_WARNINGS", "$SUPPRESS_WARNINGS", "", {"YES": ["-w"]}),
    ("GCC_WARN_PEDANTIC", "NO", "", {"YES": ["-pedantic"]}),
    ("GCC_WARN_SHADOW", "$CLANG_ENABLE_SECURITY_COMPILER_WARNINGS", "", {"YES": ["-Wshadow"], "NO": ["-Wno-shadow"]}),
    ("GCC_WARN_FOUR_CHARACTER_CONSTANTS", "NO", "", {"YES": ["-Wfour-char-constants"], "NO": ["-Wno-four-char-constants"]}),
    ("CLANG_WARN_SUSPICIOUS_IMPLICIT_CONVERSION", "NO", "", {"YES": ["-Wconversion"], "NO": ["-Wno-conversion"], "YES_ERROR": ["-Werror=conversion"]}),
    ("CLANG_WARN_CONSTANT_CONVERSION", "$CLANG_WARN_SUSPICIOUS_IMPLICIT_CONVERSION", "", {"YES": ["-Wconstant-conversion"], "NO": ["-Wno-constant-conversion"], "YES_ERROR": ["-Werror=constant-conversion"]}),
    ("CLANG_WARN_INT_CONVERSION", "$CLANG_WARN_SUSPICIOUS_IMPLICIT_CONVERSION", "", {"YES": ["-Wint-conversion"], "NO": ["-Wno-int-conversion"], "YES_ERROR": ["-Werror=int-conversion"]}),
    ("CLANG_WARN_BOOL_CONVERSION", "$CLANG_WARN_SUSPICIOUS_IMPLICIT_CONVERSION", "", {"YES": ["-Wbool-conversion"], "NO": ["-Wno-bool-conversion"], "YES_ERROR": ["-Werror=bool-conversion"]}),
    ("CLANG_WARN_ENUM_CONVERSION", "$CLANG_WARN_SUSPICIOUS_IMPLICIT_CONVERSION", "", {"YES": ["-Wenum-conversion"], "NO": ["-Wno-enum-conversion"], "YES_ERROR": ["-Werror=enum-conversion"]}),
    ("CLANG_WARN_FLOAT_CONVERSION", "$CLANG_WARN_SUSPICIOUS_IMPLICIT_CONVERSION", "", {"YES": ["-Wfloat-conversion"], "NO": ["-Wno-float-conversion"], "YES_ERROR": ["-Werror=float-conversion"]}),
    ("CLANG_WARN_NON_LITERAL_NULL_CONVERSION", "$CLANG_WARN_SUSPICIOUS_IMPLICIT_CONVERSION", "", {"YES": ["-Wnon-literal-null-conversion"], "NO": ["-Wno-non-literal-null-conversion"], "YES_ERROR": ["-Werror=non-literal-null-conversion"]}),
    ("CLANG_WARN_OBJC_LITERAL_CONVERSION", "$CLANG_WARN_SUSPICIOUS_IMPLICIT_CONVERSION", "", {"YES": ["-Wobjc-literal-conversion"], "NO": ["-Wno-objc-literal-conversion"], "YES_ERROR": ["-Werror=objc-literal-conversion"]}),
    ("CLANG_WARN_MISSING_NOESCAPE", "YES", "", {"NO": ["-Wno-missing-noescape"], "YES_ERROR": ["-Werror=missing-noescape"]}),
    ("CLANG_WARN_PRAGMA_PACK", "YES", "", {"NO": ["-Wno-pragma-pack"], "YES_ERROR": ["-Werror=pragma-pack"]}),
    ("CLANG_WARN_PRIVATE_MODULE", "YES", "", {"NO": ["-Wno-private-module"]}),
    ("CLANG_WARN_VEXING_PARSE", "YES", "", {"NO": ["-Wno-vexing-parse"], "YES_ERROR": ["-Werror=vexing-parse"]}),
    ("CLANG_WARN_DELETE_NON_VIRTUAL_DTOR", "YES", "", {"NO": ["-Wno-delete-non-virtual-dtor"], "YES_ERROR": ["-Werror=delete-non-virtual-dtor"]}),
    ("CLANG_WARN_ASSIGN_ENUM", "NO", "", {"YES": ["-Wassign-enum"]}),
    ("GCC_WARN_SIGN_COMPARE", "NO", "", {"YES": ["-Wsign-compare"]}),
    ("GCC_WARN_MULTIPLE_DEFINITION_TYPES_FOR_SELECTOR", "NO", "objc", {"YES": ["-Wselector"], "NO": ["-Wno-selector"]}),
    ("GCC_WARN_STRICT_SELECTOR_MATCH", "NO", "objc", {"YES": ["-Wstrict-selector-match"], "NO": ["-Wno-strict-selector-match"]}),
    ("GCC_WARN_UNDECLARED_SELECTOR", "NO", "objc", {"YES": ["-Wundeclared-selector"], "NO": ["-Wno-undeclared-selector"]}),
    ("CLANG_WARN_DEPRECATED_OBJC_IMPLEMENTATIONS", "NO", "objc", {"YES": ["-Wdeprecated-implementations"], "NO": ["-Wno-deprecated-implementations"]}),
    ("CLANG_WARN_CXX0X_EXTENSIONS", "NO", "cxx", {"YES": ["-Wc++11-extensions"], "NO": ["-Wno-c++11-extensions"]}),
    ("CLANG_WARN_ATOMIC_IMPLICIT_SEQ_CST", "NO", "", {"YES": ["-Watomic-implicit-seq-cst"]}),
    ("CLANG_WARN_IMPLICIT_FALLTHROUGH", "NO", "", {"YES": ["-Wimplicit-fallthrough"], "NO": ["-Wno-implicit-fallthrough"], "YES_ERROR": ["-Werror=implicit-fallthrough"]}),
    ("GCC_WARN_UNUSED_PARAMETER", "NO", "", {"YES": ["-Wunused-parameter"], "NO": ["-Wno-unused-parameter"]}),
    ("GCC_WARN_UNUSED_VARIABLE", "NO", "", {"YES": ["-Wunused-variable"], "NO": ["-Wno-unused-variable"]}),
    ("GCC_WARN_UNUSED_VALUE", "YES", "", {"YES": ["-Wunused-value"], "NO": ["-Wno-unused-value"]}),
    ("CLANG_WARN_XNU_TYPED_ALLOCATORS", "DEFAULT", "", {"NO": ["-Wno-xnu-typed-allocators"], "YES": ["-Wxnu-typed-allocators"], "YES_ERROR": ["-Werror=xnu-typed-allocators"]}),
    ("GCC_WARN_ALLOW_INCOMPLETE_PROTOCOL", "YES", "objc", {"YES": ["-Wprotocol"], "NO": ["-Wno-protocol"]}),
    ("GCC_WARN_ABOUT_DEPRECATED_FUNCTIONS", "YES", "", {"YES": ["-Wdeprecated-declarations"], "NO": ["-Wno-deprecated-declarations"]}),
    ("GCC_WARN_ABOUT_INVALID_OFFSETOF_MACRO", "YES", "cxx", {"YES": ["-Winvalid-offsetof"], "NO": ["-Wno-invalid-offsetof"]}),
    ("GCC_WARN_ABOUT_POINTER_SIGNEDNESS", "YES", "c", {"YES": ["-Wpointer-sign"], "NO": ["-Wno-pointer-sign"]}),
    ("GCC_WARN_ABOUT_MISSING_NEWLINE", "NO", "", {"YES": ["-Wnewline-eof"], "NO": ["-Wno-newline-eof"]}),
    ("CLANG_WARN_IMPLICIT_SIGN_CONVERSION", "NO", "", {"YES": ["-Wsign-conversion"], "NO": ["-Wno-sign-conversion"], "YES_ERROR": ["-Werror=sign-conversion"]}),
    ("GCC_WARN_64_TO_32_BIT_CONVERSION", "NO", "", {"YES": ["-Wshorten-64-to-32"], "NO": ["-Wno-shorten-64-to-32"], "YES_ERROR": ["-Werror=shorten-64-to-32"]}),
    ("CLANG_WARN_INFINITE_RECURSION", "NO", "", {"YES": ["-Winfinite-recursion"], "NO": ["-Wno-infinite-recursion"]}),
    ("CLANG_WARN_SUSPICIOUS_MOVE", "NO", "cxx", {"YES": ["-Wmove"], "NO": ["-Wno-move"]}),
    ("CLANG_WARN_COMMA", "NO", "", {"YES": ["-Wcomma"], "NO": ["-Wno-comma"], "YES_ERROR": ["-Werror=comma"]}),
    ("CLANG_WARN_BLOCK_CAPTURE_AUTORELEASING", "NO", "", {"YES": ["-Wblock-capture-autoreleasing"], "NO": ["-Wno-block-capture-autoreleasing"], "YES_ERROR": ["-Werror=block-capture-autoreleasing"]}),
    ("CLANG_WARN_STRICT_PROTOTYPES", "NO", "", {"YES": ["-Wstrict-prototypes"], "NO": ["-Wno-strict-prototypes"], "YES_ERROR": ["-Werror=strict-prototypes"]}),
    ("CLANG_WARN_RANGE_LOOP_ANALYSIS", "NO", "cxx", {"YES": ["-Wrange-loop-analysis"], "NO": ["-Wno-range-loop-analysis"]}),
    ("CLANG_WARN_SEMICOLON_BEFORE_METHOD_BODY", "NO", "", {"YES": ["-Wsemicolon-before-method-body"], "NO": ["-Wno-semicolon-before-method-body"]}),
    ("CLANG_WARN_UNGUARDED_AVAILABILITY", "YES", "", {"NO": ["-Wno-unguarded-availability"], "YES_AGGRESSIVE": ["-Wunguarded-availability"]}),
]

def _xcode_clang_warning_flags(settings, subs, list_settings = {}):
    authored = _xcode_clean_flags(_xcode_swift_flag_items(
        settings.get("WARNING_CFLAGS"),
        subs,
        list_settings,
        budget = [1024 * 1024],
        assignment = "WARNING_CFLAGS",
    ))
    dialects = {
        "c": ["c"],
        "objective-c": ["c", "objc"],
        "c++": ["cxx"],
        "objective-c++": ["cxx", "objc"],
    }
    if _xcode_warning_value(settings, subs, "CLANG_ENABLE_MODULES") == "YES":
        dialects = {language: features + ["modules"] for language, features in dialects.items()}
    flags = {language: [] for language in dialects}
    defaults = {
        "ENABLE_SECURITY_COMPILER_WARNINGS": _xcode_warning_value(settings, subs, "ENABLE_SECURITY_COMPILER_WARNINGS", _xcode_warning_value(settings, subs, "ENABLE_ENHANCED_SECURITY")),
        "SUPPRESS_WARNINGS": _xcode_warning_value(settings, subs, "SUPPRESS_WARNINGS"),
        "_UNSAFE_BUFFER_USAGE_DEFAULT": "YES_ERROR" if _xcode_warning_value(settings, subs, "ENABLE_CPLUSPLUS_BOUNDS_SAFE_BUFFERS") == "YES" else "DEFAULT",
    }
    for name, default, feature, choices in _XCODE_CLANG_WARNING_OPTIONS:
        value = _xcode_warning_value(settings, subs, name, defaults[default[1:]] if default.startswith("$") else default)
        defaults[name] = value
        args = choices.get(value)
        if args:
            for language, features in dialects.items():
                if not feature or feature in features:
                    flags[language].extend(args)
    if authored:
        flags["assembler-with-cpp"] = []
    return {language: _json_encode(args + authored) for language, args in flags.items()}

def _xcode_swift_warning_flags(settings, subs):
    flags = []
    if _xcode_warning_value(settings, subs, "SWIFT_SUPPRESS_WARNINGS", _xcode_warning_value(settings, subs, "SUPPRESS_WARNINGS")) == "YES":
        flags.append("-suppress-warnings")
    if _xcode_warning_value(settings, subs, "SWIFT_TREAT_WARNINGS_AS_ERRORS") == "YES":
        flags.append("-warnings-as-errors")
    return flags

def _xcode_clang_optimization_flag(settings, subs):
    return "-O" + _xcode_resolve_vars(_xcode_scalar(settings.get("GCC_OPTIMIZATION_LEVEL", "s")), subs)

def _xcode_clang_flags(settings, subs, include_cxx = True, modulemaps = None):
    probe_subs = dict(subs, BUILT_PRODUCTS_DIR = _XCODE_PRODUCTS_DIR_PROBE) if modulemaps != None else None
    flags = [_xcode_clang_optimization_flag(settings, subs)]
    generate = _xcode_resolve_vars(_xcode_scalar(settings.get("GCC_GENERATE_DEBUGGING_SYMBOLS", "YES")), subs).upper()
    format = _xcode_resolve_vars(_xcode_scalar(settings.get("DEBUG_INFORMATION_FORMAT", "dwarf")), subs)
    flags.append("-g" if generate not in ["NO", "FALSE", "0"] and format in ["dwarf", "dwarf-with-dsym"] else "-g0")
    for key in ["OTHER_CFLAGS"] + (["OTHER_CPLUSPLUSFLAGS"] if include_cxx else []):
        for flag in _xcode_setting_to_list(settings.get(key)):
            resolved = _xcode_resolve_vars(flag, subs)
            if resolved and resolved != "$(inherited)" and not resolved.startswith("$("):
                if probe_subs != None and resolved.startswith("-fmodule-map-file=") and "$" in flag:
                    path = _xcode_products_modulemap(resolved, _xcode_resolve_vars(flag, probe_subs), subs)
                    if path:
                        modulemaps[len(flags)] = path
                flags.append(resolved)
    for path in _xcode_header_search_dirs(settings, subs):
        flags.extend(["-I", path])
    if _xcode_scalar(settings.get("APPLICATION_EXTENSION_API_ONLY")).upper() == "YES":
        flags.append("-fapplication-extension")
    return flags

def _xcode_metal_flags(settings, subs):
    # The flags Xcode's Metal compiler phase derives from the MTL_ settings,
    # in its order.
    flags = []
    debug_info = _xcode_scalar(settings.get("MTL_ENABLE_DEBUG_INFO")).upper()
    if debug_info in ["YES", "INCLUDE_SOURCE"]:
        flags.append("-gline-tables-only")
    if debug_info == "INCLUDE_SOURCE":
        flags.append("-frecord-sources")
    flags.extend(["-I" + path for path in _xcode_search_dirs(settings, subs, ["MTL_HEADER_SEARCH_PATHS"])])
    flags.extend(["-D" + _xcode_resolve_vars(value, subs) for value in _xcode_setting_to_list(settings.get("MTL_PREPROCESSOR_DEFINITIONS"))])
    if _xcode_scalar(settings.get("MTL_FAST_MATH")).upper() == "NO":
        flags.extend(["-fmetal-math-mode=safe", "-fmetal-math-fp32-functions=precise"])
    else:
        flags.extend(["-fmetal-math-mode=fast", "-fmetal-math-fp32-functions=fast"])
    revision = _xcode_scalar(settings.get("MTL_LANGUAGE_REVISION"))
    if revision.startswith("Metal") and len(revision) == 7 and revision[5:].isdigit():
        flags.append("-std=metal" + revision[5] + "." + revision[6])
    flags.extend([_xcode_resolve_vars(value, subs) for value in _xcode_setting_to_list(settings.get("MTL_COMPILER_FLAGS"))])
    return flags

def _xcode_header_search_dirs(settings, subs):
    # A configured workspace root normalizes to the empty path.
    return [path or "." for path in _xcode_search_dirs(settings, subs, ["HEADER_SEARCH_PATHS", "USER_HEADER_SEARCH_PATHS"])]

def _xcode_search_dirs(settings, subs, keys, candidates = None):
    paths = []
    project_dir = subs.get("PROJECT_DIR") or ""
    srcroot = subs.get("SRCROOT") or ""
    overridden_root = srcroot and srcroot != project_dir
    # Keep expanded checkout paths distinct from paths relative to the project.
    if overridden_root:
        subs = dict(subs, SRCROOT = _xcode_abs(srcroot))
    probe_subs = dict(subs, BUILT_PRODUCTS_DIR = _XCODE_PRODUCTS_DIR_PROBE) if candidates != None else None
    for key in keys:
        for path in _xcode_setting_to_list(settings.get(key)):
            resolved = _xcode_resolve_vars(path, subs).replace('"', "")
            if resolved and "$(" not in resolved and "${" not in resolved:
                staged = ""
                if probe_subs != None and "$" in path:
                    probe = _xcode_resolve_vars(path, probe_subs).replace('"', "")
                    staged = _xcode_products_framework_path(resolved, probe, subs)
                if not resolved.startswith("/") and project_dir and resolved != project_dir and not resolved.startswith(project_dir + "/"):
                    resolved = _xcode_join(project_dir, resolved)
                resolved = _xcode_normalize_path(resolved)
                resolved = _xcode_workspace_relative(resolved) if overridden_root else resolved
                paths.append(resolved)
                if staged and "*" not in resolved:
                    candidates[resolved] = staged
    return _unique(paths)

def _xcode_auxiliary_modulemaps(settings, subs, primary_modulemap):
    modulemaps = []
    primary_modulemap = _xcode_workspace_input_path(primary_modulemap)
    for header_dir in _xcode_header_search_dirs(settings, subs):
        header_dir = _xcode_workspace_input_path(header_dir)
        if not header_dir or "*" in header_dir:
            continue
        candidate = _xcode_join(header_dir, "module.modulemap")
        if candidate != primary_modulemap and host_file_exists(_xcode_abs(candidate)):
            modulemaps.append(candidate)
    return _unique(modulemaps)

def _xcode_modulemap_headers(modulemap, headers):
    if not modulemap or not host_file_exists(_xcode_abs(modulemap)):
        return []
    names = []
    for raw_line in host_file_read(_xcode_abs(modulemap)).split("\n"):
        line = raw_line.strip()
        for marker in ["umbrella header", "private textual header", "textual header", "header"]:
            if not line.startswith(marker + " "):
                continue
            opening = line.find('"')
            closing = line.find('"', opening + 1) if opening >= 0 else -1
            if closing > opening:
                names.append(line[opening + 1:closing])
            break
    resolved = []
    for name in names:
        relative_matches = [header for header in headers if header == name or header.endswith("/" + name)]
        matches = relative_matches
        if not matches:
            basename_matches = [header for header in headers if _basename(header) == _basename(name)]
            if len(basename_matches) == 1:
                matches = basename_matches
        for header in matches:
            if header not in resolved:
                resolved.append(header)
    return resolved

def _xcode_modulemap_tokens(contents, structural = False, raw_literals = False):
    cleaned = []
    comment = ""
    quoted = False
    escaped = False
    skip = -1
    for index in range(len(contents)):
        if index == skip:
            continue
        ch = contents[index]
        pair = contents[index:index + 2]
        if comment == "line":
            if ch == "\n":
                comment = ""
        elif comment == "block":
            if pair == "*/":
                comment = ""
                skip = index + 1
        elif quoted:
            if raw_literals and (ch == "\\" or (ch == '"' and escaped)):
                cleaned.append("\\")
            cleaned.append(ch)
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == '"':
                quoted = False
        elif pair in ["//", "/*"]:
            cleaned.append(" ")
            comment = "line" if pair == "//" else "block"
            skip = index + 1
        elif structural and ch in ["{", "}", "[", "."]:
            cleaned.append(" " + ch + " ")
        else:
            # Preserve a leading quote on literals so their contents cannot be structural tokens.
            if structural and ch == '"':
                cleaned.append('\\"')
            cleaned.append(" " if ch in ["\n", "\r"] else ch)
            quoted = ch == '"'
    return _xcode_split_setting("".join(cleaned))

def _xcode_modulemap_declared_modules(contents):
    tokens = _xcode_modulemap_tokens(contents, structural = True)
    modules = []
    depth = 0
    for index, token in enumerate(tokens):
        if token == "{":
            depth += 1
        elif token == "}":
            depth -= 1
        elif depth == 0 and token == "module" and index + 2 < len(tokens):
            name = tokens[index + 1]
            following = tokens[index + 2]
            if following in ["{", "["] or (index > 0 and tokens[index - 1] == "extern" and following.startswith('"')):
                modules.append(name[1:] if name.startswith('"') else name)
    return modules

def _xcode_flag_extern_modulemaps(attrs):
    modules = {}
    for flag in (attrs.get("clang_flags") or []) + (attrs.get("swift_flags") or []):
        if not flag.startswith("-fmodule-map-file="):
            continue
        modulemap = _xcode_workspace_input_path(_xcode_normalize_path(flag[len("-fmodule-map-file="):]))
        if not modulemap or not host_file_exists(_xcode_abs(modulemap)):
            continue
        tokens = _xcode_modulemap_tokens(host_file_read(_xcode_abs(modulemap)))
        for index in range(len(tokens) - 3):
            parts = tokens[index:index + 4]
            if parts[:2] != ["extern", "module"]:
                continue
            path = parts[3]
            if not path.startswith("/"):
                path = _xcode_join(_parent_dir(modulemap), path)
            path = _xcode_workspace_input_path(_xcode_normalize_path(path))
            if host_file_exists(_xcode_abs(path)):
                modules[parts[2]] = path
    return modules

def _xcode_reuse_dependency_modulemaps(ctx, specs):
    by_name = {spec["name"]: spec for spec in specs}
    for consumer in specs:
        modules = _xcode_flag_extern_modulemaps(consumer.get("attrs") or {})
        if not modules:
            continue
        seen = {}
        frontier = consumer.get("deps") or []
        for _ in range(len(specs)):
            next_frontier = []
            for label in frontier:
                name = label[2:] if label.startswith("./") else label
                if name in seen or name not in by_name:
                    continue
                seen[name] = True
                dependency = by_name[name]
                next_frontier.extend(dependency.get("deps") or [])
                attrs = dependency.get("attrs") or {}
                module_name = _apple_swift_module_name(attrs.get("module_name") or name)
                modulemap = modules.get(module_name)
                if dependency["kind"] not in ["apple_library", "apple_framework"] or attrs.get("modulemap") or not modulemap:
                    continue
                attrs["modulemap"] = modulemap
                headers = _xcode_modulemap_headers(modulemap, attrs.get("private_headers") or [])
                if headers:
                    attrs["modulemap_headers"] = [_xcode_target_input_path(ctx, header) for header in headers]
            frontier = next_frontier
            if not frontier:
                break

def _xcode_library_search_flags(settings, subs):
    project_dir = _xcode_abs(subs.get("PROJECT_DIR") or ".")
    path_subs = {key: _xcode_abs(value) if key != None and (key in ["PROJECT_DIR", "SRCROOT"] or value.startswith(".struo/out/")) else value for key, value in subs.items()}
    flags = []
    for path in _xcode_setting_to_list(settings.get(_XCODE_LIBRARY_SEARCH_PATHS)):
        resolved = _xcode_resolve_vars(path, path_subs)
        if resolved and "$(" not in resolved and "${" not in resolved:
            if resolved.endswith("/**"):
                analysis_warning("Recursive LIBRARY_SEARCH_PATHS entry `" + path + "` is not supported; list its library directories explicitly")
                continue
            directory = _xcode_workspace_relative(_xcode_join(project_dir, resolved))
            flags.append("-L" + (directory or "."))
    return flags

def _xcode_runpath_flags(settings, subs, list_settings):
    setting = "LD_RUNPATH_SEARCH_PATHS"
    flags = []
    for path in _xcode_swift_flag_items(settings.get(setting), subs, list_settings, budget = [1024 * 1024], assignment = setting):
        if path and "$(" not in path and "${" not in path:
            flags.extend(["-Xlinker", "-rpath", "-Xlinker", path])
    return flags

def _xcode_resolved_linkopts(settings, subs, resolve_response_paths = False):
    resolved_flags = []
    for flag in _xcode_setting_to_list(settings.get("OTHER_LDFLAGS")):
        resolved = _xcode_resolve_vars(flag, subs)
        if resolve_response_paths and _apple_linker_response_arg(resolved):
            if "$(" in flag or "${" in flag:
                path_subs = {key: _xcode_abs(value) if key in ["PROJECT_DIR", "SRCROOT"] else value for key, value in subs.items()}
                resolved = _xcode_resolve_vars(flag, path_subs)
            path = resolved[1:]
            if not path.startswith("/"):
                path = _xcode_abs(subs.get("PROJECT_DIR") or ".").rstrip("/") + "/" + path
            resolved = "@" + _xcode_workspace_relative(path)
        if resolved and resolved != "$(inherited)" and not resolved.startswith("$("):
            resolved_flags.append(resolved)
        else:
            # Keep one placeholder per source token so an unresolved argument
            # cannot be removed from the middle of an arity-bearing linker
            # option and make that option consume the next unrelated flag.
            resolved_flags.append("")
    return resolved_flags

def _xcode_linkopts(settings, subs, resolved_flags = None):
    if resolved_flags == None:
        resolved_flags = _xcode_resolved_linkopts(settings, subs)
    flags = _apple_xcode_normalize_linkopts(resolved_flags)
    # Dead-code stripping is part of the link contract, not an optimization
    # detail: with it the linker demotes duplicate definitions among lazily
    # loaded archive members to warnings and strips the redundant copy, which
    # multi-copy vendor payloads rely on to link at all.
    if _xcode_scalar(settings.get("DEAD_CODE_STRIPPING")).upper() == "YES":
        flags.extend(["-Xlinker", "-dead_strip"])
    return flags

def _xcode_sdk_frameworks(settings, file_frameworks):
    frameworks = list(file_frameworks)
    return _unique([fw for fw in frameworks if fw])

def _xcode_families(settings):
    raw = _xcode_scalar(settings.get("TARGETED_DEVICE_FAMILY"))
    if not raw:
        return []
    families = []
    for code in raw.split(","):
        code = code.strip()
        family = {"1": "iphone", "2": "ipad", "3": "tv", "4": "watch", "6": "mac", "7": "vision"}.get(code)
        if family:
            families.append(family)
    return families

# ---------------------------------------------------------------------------
# Target kind lowering
# ---------------------------------------------------------------------------

def _xcode_common_attrs(ctx, target, settings, subs, platform, files, include_cxx = True):
    attrs = {"platform": platform}
    if ctx["attr"].get("explicit_modules") or _xcode_scalar(settings.get("SWIFT_ENABLE_EXPLICIT_MODULES")).upper() == "YES":
        attrs["explicit_modules"] = True
    if ctx["attr"].get("dependency_check"):
        attrs["dependency_check"] = ctx["attr"]["dependency_check"]
    minimum_os = _xcode_minimum_os(settings, platform)
    if minimum_os:
        attrs["minimum_os"] = _xcode_resolve_vars(minimum_os, subs)
    sdk_variant = ctx["attr"].get("sdk_variant") or "simulator"
    if platform != "macos":
        attrs["sdk_variant"] = sdk_variant
    swift_defines = _xcode_swift_defines(settings, subs)
    if swift_defines:
        attrs["swift_defines"] = swift_defines
    clang_defines = _xcode_clang_defines(settings, subs)
    if clang_defines:
        attrs["clang_defines"] = clang_defines
    binary_swift_plugins = _xcode_binary_swift_plugins(settings, subs)
    if binary_swift_plugins:
        attrs["binary_swift_plugins"] = binary_swift_plugins
    clang_modulemaps = {}
    clang_flags = _xcode_clang_flags(settings, subs, include_cxx = include_cxx, modulemaps = clang_modulemaps)
    if clang_flags:
        attrs["clang_flags"] = clang_flags
    if clang_modulemaps:
        attrs["_xcode_clang_modulemaps"] = clang_modulemaps
    if files["source_flags"]:
        attrs["per_source_clang_flags"] = {path: _json_encode(flags) for path, flags in files["source_flags"].items()}
    source_languages = files.get("source_languages") or {}
    if source_languages:
        attrs["per_source_language"] = source_languages
    product_type = target.get("productType") or ""
    kind = _xcode_product_kind(product_type)
    if kind in ["tool", "application", "extension", "watch_app", "system_extension"]:
        optimization = _xcode_clang_optimization_flag(settings, subs)
        if optimization != "-O":
            attrs["_xcode_clang_link_flags"] = [optimization]
    dynamic_framework = kind == "framework" and not _xcode_framework_is_static(settings, product_type)
    resolved_linkopts = _xcode_resolved_linkopts(settings, subs)
    search_flags = _xcode_library_search_flags(settings, subs) if dynamic_framework or kind not in ["framework", "library"] else []
    trailing_flags = ["-lc++"] if any([language.endswith("++") for language in source_languages.values()]) else []
    trailing_flags.extend([_xcode_workspace_input_path(path) for path in files.get("vendored_archives") or []])
    linkopts = _apple_unique_linkopts(search_flags + _xcode_linkopts(settings, subs, resolved_linkopts) + trailing_flags)
    if linkopts:
        attrs["_local_linkopts" if dynamic_framework else "linkopts"] = linkopts
    project_dir = subs.get("PROJECT_DIR") or "."
    if dynamic_framework and any([_apple_linker_response_arg(flag) for flag in resolved_linkopts]):
        # Preserve argv order and operand boundaries until the selected framework is analysed.
        attrs["_xcode_linker_response"] = {
            "flags": _xcode_resolved_linkopts(settings, subs, resolve_response_paths = True),
            "working_directory": [_xcode_workspace_relative(_xcode_abs(project_dir))],
            "prefix": search_flags,
            "suffix": (["-Xlinker", "-dead_strip"] if _xcode_scalar(settings.get("DEAD_CODE_STRIPPING")).upper() == "YES" else []) + trailing_flags,
        }
    header_subs = {name: _xcode_abs(value) if name != None and (name in ["PROJECT_DIR", "SRCROOT"] or value.startswith(".struo/out/")) else value for name, value in subs.items()}
    bridging_header = _xcode_resolve_vars(_xcode_scalar(settings.get("SWIFT_OBJC_BRIDGING_HEADER")), header_subs).replace('"', "")
    if bridging_header and "$(" not in bridging_header and "${" not in bridging_header:
        bridging_header = _xcode_workspace_input_path(_xcode_join(project_dir, bridging_header))
    else:
        bridging_header = ""
    if bridging_header:
        attrs["bridging_header"] = bridging_header
    prefix_header = _xcode_workspace_input_path(_xcode_resolve_vars(_xcode_scalar(settings.get("GCC_PREFIX_HEADER")), subs))
    if prefix_header and not prefix_header.startswith("$("):
        project_dir = subs.get("PROJECT_DIR") or ""
        if not prefix_header.startswith("/") and project_dir:
            candidate = _xcode_join(project_dir, prefix_header)
            if host_file_exists(_xcode_abs(candidate)):
                prefix_header = candidate
        attrs["prefix_header"] = prefix_header
    if files["headers"]:
        attrs["private_headers"] = files["headers"]
    if files.get("project_quote_headers"):
        attrs["project_quote_headers"] = files["project_quote_headers"]
        if _xcode_resolve_vars(_xcode_scalar(settings.get("SWIFT_DISABLE_HEADERMAPS")), subs).upper() in ["YES", "1", "TRUE"]:
            attrs["project_quote_headers_clang_only"] = True
    private_header_dirs = []
    # Swift source membership does not make its parent a Clang header search
    # path. Actual header directories and authored search paths still apply.
    clang_sources = [path for path in files["sources"] if not path.endswith(".swift")]
    inferred = [_parent_dir(path) for path in clang_sources + files["headers"] if _parent_dir(path)]
    configured = files["project_header_dirs"] + _xcode_header_search_dirs(settings, subs)
    for header_dir in (configured + inferred if bridging_header else inferred + configured):
        header_dir = _xcode_workspace_input_path(header_dir)
        if header_dir and "*" not in header_dir and header_dir not in private_header_dirs:
            private_header_dirs.append(header_dir)
    if private_header_dirs:
        attrs["private_header_dirs"] = private_header_dirs
    # Removing a search directory must not remove inputs reached through
    # relative includes, such as a bridging header's unlisted siblings.
    search_dirs = {path: True for path in private_header_dirs}
    header_input_dirs = []
    for source_dir in _unique([_parent_dir(path) or "." for path in files["sources"] + files["headers"]]):
        header_dir = _xcode_workspace_input_path(source_dir)
        if header_dir and "*" not in header_dir and header_dir not in search_dirs:
            header_input_dirs.append(header_dir)
    if header_input_dirs:
        attrs["_xcode_header_input_dirs"] = header_input_dirs
    sdk_frameworks = _xcode_sdk_frameworks(settings, files["frameworks"])
    if sdk_frameworks:
        attrs["sdk_frameworks"] = sdk_frameworks
    sdk_dylibs = files.get("sdk_dylibs") or []
    if sdk_dylibs:
        attrs["sdk_dylibs"] = sdk_dylibs
    developer_dir = ctx["attr"].get("xcode_developer_dir")
    if developer_dir:
        attrs["xcode_developer_dir"] = developer_dir
    return attrs

def _xcode_library_attrs(ctx, target, settings, subs, platform, files):
    attrs = _xcode_common_attrs(ctx, target, settings, subs, platform, files)
    if files.get("exported_headers"):
        attrs["exported_headers"] = files["exported_headers"]
    # Xcode frameworks expose their public headers as Clang modules. This also
    # permits qualified imports such as `Framework.Header` from Swift and
    # Objective-C sources without requiring project-specific source rewrites.
    if files["headers"] or _xcode_scalar(settings.get("CLANG_ENABLE_MODULES")).upper() == "YES":
        attrs["enable_modules"] = True
    modulemap = _xcode_workspace_input_path(_xcode_resolve_vars(_xcode_scalar(settings.get("MODULEMAP_FILE")), subs))
    if modulemap and not modulemap.startswith("$("):
        attrs["modulemap"] = modulemap
        modulemap_headers = _xcode_modulemap_headers(modulemap, files["headers"])
        if modulemap_headers:
            attrs["modulemap_headers"] = modulemap_headers
    auxiliary_modulemaps = _xcode_auxiliary_modulemaps(settings, subs, modulemap)
    if auxiliary_modulemaps:
        attrs["auxiliary_modulemaps"] = auxiliary_modulemaps
    product_name = _xcode_product_name(settings, target, subs)
    if product_name and product_name != _xcode_sanitized_target_name(target["name"]):
        attrs["module_name"] = product_name
    # Xcode generates a framework module map from the header named after the
    # module, and when no public header has that name it uses a private one.
    module_name = attrs.get("module_name") or _xcode_sanitized_target_name(target["name"])
    umbrella = module_name + ".h"
    if not modulemap and _xcode_scalar(settings.get("DEFINES_MODULE")).upper() == "YES" and not [header for header in files.get("exported_headers") or [] if _basename(header) == umbrella]:
        private_umbrella = [header for header in files.get("private_visibility_headers") or [] if _basename(header) == umbrella]
        if private_umbrella:
            attrs["exported_headers"] = _unique((files.get("exported_headers") or []) + private_umbrella[:1])
            attrs["enable_modules"] = True
    attrs["emit_dsym"] = _xcode_swift_debug_symbols(settings, subs)
    if _xcode_scalar(settings.get("ENABLE_TESTABILITY")).upper() == "YES" or _xcode_scalar(settings.get("SWIFT_ENABLE_TESTABILITY")).upper() == "YES":
        attrs["enable_testing"] = True
    xctest_flavor = _xcode_detect_xctest_usage([src for src in files["sources"] if src not in files["generated"] or host_file_exists(_xcode_abs(src))])
    if xctest_flavor.get("xctest"):
        attrs["xctest_support"] = True
    if xctest_flavor.get("swift_testing"):
        attrs["swift_testing"] = True
    return attrs, product_name

def _xcode_detect_xctest_usage(sources, contents = None):
    # Match the imported module, not a prefix such as XCTestDynamicOverlay.
    # These flags allow Apple rules to find the test frameworks outside the SDK.
    modules = []
    for src in sources:
        if not src.endswith(".swift"):
            continue
        text = contents[src] if contents != None else host_file_read(_xcode_abs(src))
        if not text or "import" not in text or ("XCTest" not in text and "Testing" not in text):
            continue
        _xcode_collect_swift_source_imports(_xcode_swift_import_source(text, strip_inline_strings = True).replace(";", "\n"), modules)
        if "XCTest" in modules and "Testing" in modules:
            break
    return {"xctest": "XCTest" in modules, "swift_testing": "Testing" in modules}

def _xcode_app_icon_exists(catalogs, name):
    # An app icon set lives in an asset catalog as `<name>.appiconset` (or a
    # sticker/icon-stack variant) containing a `Contents.json`. Catalog paths
    # are workspace-relative, so walk them from the workspace root rather than
    # globbing from the project's package.
    for catalog in catalogs:
        if _basename(catalog) == name + ".icon":
            return True
    return _xcode_asset_set_exists(catalogs, name, [".appiconset", ".stickersiconset", ".icon", ".solidimagestacklayer"])

def _xcode_asset_set_exists(catalogs, name, suffixes):
    markers = ["/" + name + suffix + "/Contents.json" for suffix in suffixes]
    for catalog in catalogs:
        for path in _xcode_package_files(catalog):
            for marker in markers:
                if path.endswith(marker):
                    return True
    return False

def _xcode_bundle_id(settings, subs, product_name):
    # The bundle identifier is frequently set through an `.xcconfig` or a
    # variable that does not resolve here. Fall back to a stable synthesized
    # identifier so bundle creation still succeeds.
    bundle_id = _xcode_resolve_vars(_xcode_scalar(settings.get("PRODUCT_BUNDLE_IDENTIFIER")), subs)
    if bundle_id and not bundle_id.startswith("$("):
        return bundle_id
    return "dev.struo." + _xcode_bundle_id_component(product_name or "app")

def _xcode_bundle_id_component(name):
    out = []
    for ch in name.elems():
        allowed = (ch >= "a" and ch <= "z") or (ch >= "A" and ch <= "Z") or (ch >= "0" and ch <= "9") or ch == "-" or ch == "."
        out.append(ch if allowed else "-")
    return "".join(out) or "app"

def _xcode_add_info_plist_attrs(attrs, settings, subs, product_name, bundle_id):
    info_plist = _xcode_info_plist_file(settings, subs)
    project_dir = subs.get("PROJECT_DIR") or ""
    if info_plist and not info_plist.startswith("/") and project_dir:
        candidate = _xcode_join(project_dir, info_plist)
        if host_file_exists(_xcode_abs(candidate)):
            info_plist = candidate
    if not info_plist:
        return
    attrs["info_plist"] = info_plist
    contents = host_file_read(_xcode_abs(info_plist))
    plist_subs = dict(subs)
    project_root = workspace_root()
    if project_dir:
        project_root = project_root + "/" + project_dir
    plist_subs["SRCROOT"] = project_root
    plist_subs["PROJECT_DIR"] = project_root
    plist_subs["EXECUTABLE_NAME"] = product_name
    plist_subs["PRODUCT_NAME"] = product_name
    plist_subs["PRODUCT_BUNDLE_IDENTIFIER"] = bundle_id
    plist_subs[None] = subs.get(None, []) + ["PROJECT_DIR", "SRCROOT", "EXECUTABLE_NAME", "PRODUCT_NAME", "PRODUCT_BUNDLE_IDENTIFIER"]
    substitutions = {}
    for name in _xcode_variable_names(contents):
        value = _xcode_expand_setting(name, plist_subs) if name in plist_subs else ""
        if value and "$(" not in value and "${" not in value:
            substitutions[name] = value
    if substitutions:
        attrs["info_plist_substitutions"] = substitutions

def _xcode_application_attrs(ctx, target, settings, subs, platform, files):
    attrs = _xcode_common_attrs(ctx, target, settings, subs, platform, files)
    product_name = _xcode_product_name(settings, target, subs)
    if product_name:
        attrs["product_name"] = product_name
    module_name = _xcode_resolve_vars(_xcode_scalar(settings.get("PRODUCT_MODULE_NAME")), subs)
    if module_name and not module_name.startswith("$(") and not module_name.startswith("${"):
        attrs["module_name"] = module_name
    bundle_id = _xcode_bundle_id(settings, subs, product_name)
    attrs["bundle_id"] = bundle_id
    _xcode_add_info_plist_attrs(attrs, settings, subs, product_name, bundle_id)
    development_team = _xcode_resolve_vars(_xcode_scalar(settings.get("DEVELOPMENT_TEAM")), subs)
    if development_team and not development_team.startswith("$("):
        attrs["development_team"] = development_team
    families = _xcode_families(settings)
    if families:
        attrs["families"] = families
    if _xcode_scalar(settings.get("ENABLE_TESTABILITY")).upper() == "YES" or _xcode_scalar(settings.get("SWIFT_ENABLE_TESTABILITY")).upper() == "YES":
        attrs["enable_testing"] = True
    entitlements = _xcode_resolve_vars(_xcode_scalar(settings.get("CODE_SIGN_ENTITLEMENTS")), subs)
    signing_disabled = platform in ["macos", "macosx"] and _xcode_scalar(settings.get("CODE_SIGNING_ALLOWED")).upper() == "NO"
    if entitlements and not entitlements.startswith("$(") and not signing_disabled:
        if not entitlements.startswith("/") and (subs.get("PROJECT_DIR") or ""):
            entitlements = _xcode_join(subs["PROJECT_DIR"], entitlements)
        attrs["entitlements"] = entitlements
        contents = host_file_read(_xcode_abs(entitlements))
        # The Apple rule derives the signing prefixes of simulator builds.
        derived = ["AppIdentifierPrefix", "TeamIdentifierPrefix"] if attrs.get("sdk_variant") == "simulator" else []
        substitutions = {}
        for name in _xcode_variable_names(contents):
            if name in subs:
                substitutions[name] = _xcode_expand_setting(name, subs)
            elif name not in derived:
                substitutions[name] = ""
        if substitutions:
            attrs["entitlements_substitutions"] = substitutions
    if files["asset_catalogs"]:
        attrs["asset_catalogs"] = files["asset_catalogs"]
        app_icon = _xcode_scalar(settings.get("ASSETCATALOG_COMPILER_APPICON_NAME"))
        # Only ask `actool` to compile the app icon when a matching icon set is
        # actually present; otherwise `actool` treats the missing icon as a hard
        # error and fails the build.
        if app_icon and _xcode_app_icon_exists(files["asset_catalogs"], app_icon):
            attrs["app_icon"] = app_icon
        alternate_icons = [name for value in _xcode_setting_to_list(settings.get("ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES")) for name in _xcode_resolve_vars(value, subs).split(" ")]
        alternate_icons = [name for name in alternate_icons if name and _xcode_app_icon_exists(files["asset_catalogs"], name)]
        if alternate_icons:
            attrs["alternate_app_icons"] = alternate_icons
        if _xcode_resolve_vars(_xcode_scalar(settings.get("ASSETCATALOG_COMPILER_INCLUDE_ALL_APPICON_ASSETS")), subs).upper() in ["YES", "1", "TRUE"]:
            attrs["include_all_app_icons"] = True
        accent_color = _xcode_scalar(settings.get("ASSETCATALOG_COMPILER_GLOBAL_ACCENT_COLOR_NAME"))
        if accent_color and _xcode_asset_set_exists(files["asset_catalogs"], accent_color, [".colorset"]):
            attrs["accent_color"] = accent_color
        if _xcode_scalar(settings.get("ASSETCATALOG_COMPILER_GENERATE_ASSET_SYMBOLS")) == "NO":
            attrs["asset_symbols"] = False
        attrs["asset_symbol_extensions"] = _xcode_scalar(settings.get("ASSETCATALOG_COMPILER_GENERATE_SWIFT_ASSET_SYMBOL_EXTENSIONS")).upper() in ["YES", "1", "TRUE"]
    if files["resources"]:
        attrs["resources"] = files["resources"]
    if files["structured_resources"]:
        attrs["structured_resources"] = files["structured_resources"]
    return attrs, product_name

def _xcode_executable_attrs(ctx, target, settings, subs, platform, files):
    # Command-line tool targets (`com.apple.product-type.tool`) produce a bare
    # Mach-O rather than an `.app` bundle. They share every compile-side setting
    # with an application (Swift/Clang flags, header search paths, SDK
    # frameworks, linkopts) but never carry Info.plist, entitlements, asset
    # catalogs, resources, or bundle identifier fields — the bare binary has no
    # bundle around it. Extension flags and app-icon selection are also
    # meaningless for a tool.
    attrs = _xcode_common_attrs(ctx, target, settings, subs, platform, files, include_cxx = False)
    product_name = _xcode_product_name(settings, target, subs)
    if product_name:
        attrs["product_name"] = product_name
    module_name = _xcode_resolve_vars(_xcode_scalar(settings.get("PRODUCT_MODULE_NAME")), subs)
    if module_name and not module_name.startswith("$(") and not module_name.startswith("${"):
        attrs["module_name"] = module_name
    if _xcode_scalar(settings.get("ENABLE_TESTABILITY")).upper() == "YES" or _xcode_scalar(settings.get("SWIFT_ENABLE_TESTABILITY")).upper() == "YES":
        attrs["enable_testing"] = True
    return attrs, product_name

def _xcode_test_attrs(ctx, target, settings, subs, platform, files):
    attrs = _xcode_common_attrs(ctx, target, settings, subs, platform, files)
    product_name = _xcode_product_name(settings, target, subs)
    if product_name:
        attrs["product_name"] = product_name
    bundle_id = _xcode_bundle_id(settings, subs, product_name)
    attrs["bundle_id"] = bundle_id
    test_style = _xcode_test_style(ctx, files["sources"])
    if test_style == "swift_testing":
        attrs["swift_testing"] = True
    if files["resources"]:
        attrs["resources"] = files["resources"]
    if files["structured_resources"]:
        attrs["structured_resources"] = files["structured_resources"]
    if files["asset_catalogs"]:
        attrs["asset_catalogs"] = files["asset_catalogs"]
    _xcode_add_info_plist_attrs(attrs, settings, subs, product_name, bundle_id)
    return attrs, product_name

def _xcode_product_name(settings, target, subs):
    if "PRODUCT_NAME" in subs.get(None, []):
        return subs["PRODUCT_NAME"]
    raw = _xcode_scalar(settings.get("PRODUCT_NAME"))
    if not raw:
        raw = "$(TARGET_NAME)"
    resolved = _xcode_resolve_vars(raw, subs)
    if not resolved or resolved.startswith("$("):
        return _xcode_sanitized_target_name(target["name"])
    return resolved

def _xcode_test_style(ctx, source_paths):
    for path in source_paths:
        if not host_file_exists(_xcode_abs(path)):
            continue
        if "import Testing" in host_file_read(_xcode_abs(path)):
            return "swift_testing"
    return "xctest"

# Typed `INFOPLIST_KEY_*` settings that Xcode copies into a generated
# Info.plist. Other string keys are the listed names plus every
# `*UsageDescription`.
_XCODE_INFOPLIST_BOOL_KEYS = [
    "GCSupportsControllerUserInteraction", "GCSupportsGameMode", "ITSAppUsesNonExemptEncryption",
    "LSBackgroundOnly", "LSSupportsOpeningDocumentsInPlace", "LSUIElement", "MetalCaptureEnabled",
    "NSAppDataAccessNotify", "NSSupportsLiveActivities", "NSSupportsLiveActivitiesFrequentUpdates",
    "NSViewGestureRecognizerIsExclusive", "UIApplicationSupportsIndirectInputEvents", "UIRequiresFullScreen",
    "UIStatusBarHidden", "UISupportsDocumentBrowser", "WKApplication", "WKRunsIndependentlyOfCompanionApp", "WKWatchOnly",
]
_XCODE_INFOPLIST_LIST_KEYS = [
    "UIRequiredDeviceCapabilities", "UISupportedInterfaceOrientations", "UISupportedInterfaceOrientations~ipad",
    "UISupportedInterfaceOrientations~iphone", "WKSupportsLiveActivityLaunchAttributeTypes",
]
_XCODE_INFOPLIST_STRING_KEYS = [
    "CFBundleDisplayName", "CLKComplicationPrincipalClass", "ITSEncryptionExportComplianceCode",
    "LSApplicationCategoryType", "NSHumanReadableCopyright", "NSMainNibFile", "NSMainStoryboardFile",
    "NSPrincipalClass", "NSSensorKitPrivacyPolicyURL", "NSStickerSharingLevel", "UILaunchStoryboardName",
    "UIMainStoryboardFile", "UIStatusBarStyle", "UIUserInterfaceStyle", "WKCompanionAppBundleIdentifier",
    "WKExtensionDelegateClassName",
]
_XCODE_INFOPLIST_GENERATED_DICTS = {
    # Xcode writes the launch screen dictionary nested under its own key.
    "UILaunchScreen_Generation": ("UILaunchScreen", {"UILaunchScreen": {}}),
    "UIApplicationSceneManifest_Generation": ("UIApplicationSceneManifest", {"UIApplicationSupportsMultipleScenes": True, "UISceneConfigurations": {}}),
}

def _xcode_info_plist_bool(value):
    return value.strip().upper() in ["YES", "TRUE", "1"]

def _xcode_generated_info_plist_attrs(settings, subs, platform, kind):
    # Mirrors swift-build's generated Info.plist content: each assigned
    # `INFOPLIST_KEY_<Key>` becomes `<Key>`, typed like its build setting and
    # encoded as JSON, plus the keys it adds by platform and product type.
    # Version keys come only from the build settings that set them.
    if _xcode_scalar(settings.get("GENERATE_INFOPLIST_FILE")).upper() != "YES":
        return {}
    attrs = {}
    for attr_name, setting in [("build_version", "CURRENT_PROJECT_VERSION"), ("short_version_string", "MARKETING_VERSION")]:
        value = _xcode_resolve_vars(_xcode_scalar(settings.get(setting)), subs)
        attrs[attr_name] = "" if "$(" in value or "${" in value else value
    region = _xcode_resolve_vars(_xcode_scalar(settings.get("DEVELOPMENT_LANGUAGE")), subs)
    entries = {"CFBundleDevelopmentRegion": _json_encode("en" if not region or "$(" in region else region)}
    if kind == "application" and platform in ["ios", "tvos"]:
        entries["LSRequiresIPhoneOS"] = "true"
    if kind == "application" and platform == "watchos":
        entries["MinimumOSVersion~ipad"] = _json_encode("9.0")
    if kind == "watch_app":
        entries["WKWatchKitApp"] = "true"
    prefix = "INFOPLIST_KEY_"
    for name in sorted(settings.keys()):
        if not name.startswith(prefix):
            continue
        setting = name[len(prefix):]
        key = setting.replace("_iPad", "~ipad").replace("_iPhone", "~iphone")
        raw = settings[name]
        if setting in _XCODE_INFOPLIST_GENERATED_DICTS:
            if _xcode_info_plist_bool(_xcode_resolve_vars(_xcode_scalar(raw), subs)):
                generated_key, value = _XCODE_INFOPLIST_GENERATED_DICTS[setting]
                entries[generated_key] = _json_encode(value)
        elif key in _XCODE_INFOPLIST_LIST_KEYS:
            entries[key] = _json_encode([_xcode_resolve_vars(item, subs) for item in _xcode_setting_to_list(raw)])
        elif key in _XCODE_INFOPLIST_BOOL_KEYS:
            entries[key] = _json_encode(_xcode_info_plist_bool(_xcode_resolve_vars(_xcode_scalar(raw), subs)))
        elif key in _XCODE_INFOPLIST_STRING_KEYS or key.endswith("UsageDescription"):
            entries[key] = _json_encode(_xcode_resolve_vars(_xcode_scalar(raw), subs))
    attrs["info_plist_entries"] = entries
    return attrs

def _xcode_info_plist_file(settings, subs):
    raw = _xcode_scalar(settings.get("INFOPLIST_FILE"))
    if not raw:
        return ""
    resolved = _xcode_resolve_vars(raw, subs)
    if resolved.startswith("$("):
        return ""
    return resolved

def _xcode_scheme_paths(ctx):
    paths = []
    entry_path = _xcode_project_path(ctx)
    scheme_roots = [entry_path + "/xcshareddata/xcschemes"]
    if _xcode_is_workspace(entry_path):
        for project_path in _xcode_workspace_projects(ctx, entry_path):
            scheme_roots.append(project_path + "/xcshareddata/xcschemes")
    find = host_which("find")
    for root in scheme_roots:
        absolute_root = _xcode_abs(root)
        if not host_path_exists(absolute_root):
            continue
        schemes = host_command([find, "-L", absolute_root, "-type", "f", "-name", "*.xcscheme"]).split("\n")
        for absolute_scheme in schemes:
            if absolute_scheme and absolute_scheme not in paths:
                paths.append(absolute_scheme)
    return sorted(paths)

def _xcode_referenced_test_plan_paths(ctx):
    paths = []
    for path in _xcode_scheme_paths(ctx):
        contents = host_file_read(path)
        selected = ""
        for block in contents.split("<TestPlanReference")[1:]:
            attributes = block.split(">", 1)[0].replace(" = ", "=")
            reference = _xcode_xml_attribute(attributes, "reference")
            if reference.startswith("container:"):
                reference = reference[len("container:"):]
            if not reference or not host_file_exists(_xcode_abs(reference)):
                continue
            if not selected:
                selected = reference
            if _xcode_xml_attribute(attributes, "default") == "YES":
                selected = reference
                break
        if selected and selected not in paths:
            paths.append(selected)
    return paths

def _xcode_scheme_test_configurations(ctx):
    # `xcodebuild test` builds a scheme's test bundles and everything they
    # depend on with the TestAction's configuration. A test target keeps that
    # configuration only when every scheme that tests it agrees on one.
    choices = {}
    for path in _xcode_scheme_paths(ctx):
        contents = host_file_read(path)
        if "<TestAction" not in contents:
            continue
        block = contents.split("<TestAction", 1)[1].split("</TestAction>", 1)[0]
        configuration = _xcode_xml_attribute(block.split(">", 1)[0].replace(" = ", "="), "buildConfiguration")
        if not configuration:
            continue
        names = []
        for testable in block.split("<TestableReference")[1:]:
            reference = testable.split("</TestableReference>", 1)[0].split("<BuildableReference", 1)
            if len(reference) == 2:
                names.append(_xcode_xml_attribute(reference[1].split(">", 1)[0].replace(" = ", "="), "BlueprintName"))
        for plan_block in block.split("<TestPlanReference")[1:]:
            reference = _xcode_xml_attribute(plan_block.split(">", 1)[0].replace(" = ", "="), "reference")
            if reference.startswith("container:"):
                reference = reference[len("container:"):]
            if reference and host_file_exists(_xcode_abs(reference)):
                for test_target in json_decode(host_file_read(_xcode_abs(reference))).get("testTargets") or []:
                    names.append((test_target.get("target") or {}).get("name") or "")
        for name in names:
            if name:
                choices[name] = _unique((choices.get(name) or []) + [configuration])
    return {name: configurations[0] for name, configurations in choices.items() if len(configurations) == 1}

def _xcode_test_plan_settings(ctx):
    settings = {}
    for path in _xcode_scheme_paths(ctx):
        for block in host_file_read(path).split("<TestableReference")[1:]:
            block = block.split("</TestableReference>", 1)[0]
            reference = block.split("<BuildableReference", 1)
            if len(reference) < 2:
                continue
            name = _xcode_xml_attribute(reference[1].split(">", 1)[0].replace(" = ", "="), "BlueprintName")
            if not name:
                continue
            skipped = block.split("<SkippedTests>", 1)[1].split("</SkippedTests>", 1)[0] if "<SkippedTests>" in block else ""
            identifiers = []
            for entry in skipped.split("<Test")[1:]:
                identifier = _xcode_xml_attribute(entry.split(">", 1)[0].replace(" = ", "="), "Identifier")
                if identifier and identifier not in identifiers:
                    identifiers.append(identifier)
            current = settings.get(name)
            if current:
                current["skipped_tests"] = [identifier for identifier in current["skipped_tests"] if identifier in identifiers]
            else:
                current = {"test_env": {}, "test_arguments": [], "skipped_tests": identifiers}
            settings[name] = current
    for path in _xcode_referenced_test_plan_paths(ctx):
        plan = json_decode(host_file_read(_xcode_abs(path)))
        default_options = plan.get("defaultOptions") or {}
        options = dict(default_options)
        configured_options = {}
        configurations = plan.get("configurations") or []
        if configurations:
            configured_options = configurations[0].get("options") or {}
            options.update(configured_options)
        environment = {}
        environment_entries = (default_options.get("environmentVariableEntries") or []) + (configured_options.get("environmentVariableEntries") or [])
        for entry in environment_entries:
            if entry.get("enabled") == False:
                continue
            key = entry.get("key") or ""
            if key:
                environment[key] = str(entry.get("value") or "")
        language = options.get("language") or ""
        region = options.get("region") or ""
        if language:
            environment["AppleLanguages"] = "(" + language + ")"
        if language and region:
            environment["AppleLocale"] = language + "_" + region
        arguments = []
        argument_entries = (default_options.get("commandLineArgumentEntries") or []) + (configured_options.get("commandLineArgumentEntries") or [])
        for entry in argument_entries:
            if entry.get("enabled") == False:
                continue
            argument = entry.get("argument") or ""
            if argument:
                arguments.append(argument)
        for test_target in plan.get("testTargets") or []:
            name = ((test_target.get("target") or {}).get("name") or "")
            if not name:
                continue
            current = settings.get(name) or {"test_env": {}, "test_arguments": [], "skipped_tests": []}
            current["test_env"].update(environment)
            current["test_arguments"] = _unique(current["test_arguments"] + arguments)
            current["skipped_tests"] = _unique(current["skipped_tests"] + (test_target.get("skippedTests") or []))
            settings[name] = current
    return settings

def _xcode_test_host_ref(objects, target, settings, name_map, subs):
    if target.get("productType") == "com.apple.product-type.bundle.ui-testing":
        name = _xcode_resolve_vars(_xcode_scalar(settings.get("TEST_TARGET_NAME")), subs)
        return name if name in name_map else ""
    host = _xcode_resolve_vars(_xcode_scalar(settings.get("TEST_HOST")), subs)
    if not host:
        return ""
    components = host.split("/")[:-1]
    matches = []
    for app in objects.values():
        if app.get("isa") != "PBXNativeTarget" or _xcode_product_kind(app.get("productType") or "") not in ["application", "watch_app"]:
            continue
        name = app.get("name") or ""
        product = (objects.get(app.get("productReference")) or {}).get("path") or ((app.get("productName") or name) + ".app")
        # A configuration can rename the bundle away from the target name.
        declared = [
            _xcode_scalar((objects.get(configuration) or {}).get("buildSettings", {}).get("PRODUCT_NAME")) + ".app"
            for configuration in (objects.get(app.get("buildConfigurationList")) or {}).get("buildConfigurations") or []
        ]
        if name and any([bundle.endswith(".app") and _basename(bundle) in components for bundle in [product] + declared]):
            matches.append(name)
    if len(matches) == 1:
        return matches[0]
    # macOS and iOS targets can produce identically named bundles.
    direct_matches = [name for name in _xcode_target_dependencies(objects, target) if name in matches]
    if len(direct_matches) == 1:
        return direct_matches[0]
    return ""

# ---------------------------------------------------------------------------
# Resolver
# ---------------------------------------------------------------------------

def _xcode_pod_inventory(ctx, project_dir, name):
    record = _dependency_inventory_record(ctx, "cocoapods.v1", complete = False)
    if not name or "/" in name or "\\" in name or name in [".", ".."]:
        return record
    manifest = _xcode_abs(project_dir + "/Local Podspecs/" + name + ".podspec.json")
    text = host_file_read(manifest, capture_errors = True, optional = True, max_bytes = 1024 * 1024)["value"]
    if text == None:
        return record
    package = json_decode(text, capture_errors = True).get("value")
    if type(package) != "dict" or package.get("name") != name or type(package.get("version")) != "string":
        return record
    source = package.get("source") or {}
    if type(source) != "dict":
        return record
    source = {key: _dependency_inventory_url(value) for key, value in source.items() if type(value) == "string"}
    record = _dependency_inventory_record(ctx, "cocoapods.v1", "cocoapods", name, package["version"], source = _json_encode([project_dir, source]), complete = False)
    license = package.get("license")
    declaration = license.get("type") if type(license) == "dict" else license
    return _dependency_inventory_license(record, declaration, "installed-podspec.json#license")

def _xcode_workspace_resolver(ctx):
    ctx = dict(ctx)
    ctx["_xcconfig_cache"] = {}
    ctx["_xcode_facts"] = _apple_xcode_facts()
    # Without committed facts, only Xcode's `xcrun` supplies the SDK and
    # compiler information this resolver needs. Probe it first so the generic
    # resolver machinery can surface a structured unavailable-tool diagnostic.
    if ctx["_xcode_facts"] == None:
        host_which("xcrun")
    entry_path = _xcode_project_path(ctx)
    explicit_configuration = ctx["attr"].get("configuration") or ""
    configuration = explicit_configuration or "Debug"

    # A `.xcworkspace` groups several `.xcodeproj` files: an application project
    # plus, for example, the `Pods.xcodeproj` CocoaPods generates. Resolve every
    # referenced project and merge their native targets into one graph so a
    # dependency that crosses project boundaries (an app target that links a pod
    # library) is wired. A bare `.xcodeproj` resolves as a single-project
    # workspace.
    # A workspace can reference a project that is not materialized on disk (one a
    # generator produces, or a `Pods.xcodeproj` before `pod install`). Skip those
    # rather than failing the whole workspace, since the projects Struo can read
    # still resolve. A directly configured single project is always attempted so
    # a genuine typo surfaces a clear error instead of an empty graph.
    if _xcode_is_workspace(entry_path):
        project_paths = _xcode_workspace_projects(ctx, entry_path)
        skip_missing = True
    else:
        project_paths = [entry_path]
        skip_missing = False

    # Pass one: read every project and build a workspace-wide target name map so
    # a dependency that crosses a project boundary resolves to the emitted id.
    projects = []
    name_to_id = {}
    for project_path in project_paths:
        if skip_missing and not host_file_exists(_xcode_abs(_xcode_pbxproj_path(project_path))):
            continue
        project = _xcode_read_pbxproj(ctx, project_path)
        objects = project["objects"]
        root_project = objects[project["rootObject"]] or {}
        project_dir = _xcode_project_dir(project_path)
        # File references store paths relative to their enclosing group, so
        # resolve the full package-relative path of every file and group once by
        # walking the group tree rooted at the project directory.
        path_maps = _xcode_group_file_paths(objects, root_project, project_dir)
        project_settings = _xcode_project_settings(ctx, objects, project["rootObject"], configuration, path_maps)
        native_targets = [
            objects[target_id]
            for target_id in (root_project.get("targets") or [])
            if (objects.get(target_id) or {}).get("isa") == "PBXNativeTarget"
        ]
        native_by_name = {}
        for target in native_targets:
            native_by_name[target.get("name") or ""] = target
            name = _xcode_sanitized_target_name(target.get("name") or "")
            if name:
                name_to_id[target.get("name") or ""] = name
        projects.append({
            "objects": objects,
            "root_project": root_project,
            "path_maps": path_maps,
            "file_paths": path_maps["files"],
            "project_settings": project_settings,
            "project_dir": project_dir,
            "project_path": project_path,
            "native_targets": native_targets,
            "native_by_name": native_by_name,
            "root": project["rootObject"],
            "configurations": [
                (objects.get(config_id) or {}).get("name") or ""
                for config_id in (objects.get(root_project.get("buildConfigurationList")) or {}).get("buildConfigurations") or []
            ],
        })

    def shell_phases(objects, target):
        phases = [objects.get(id) or {} for id in target.get("buildPhases") or []]
        return [phase.get("name") or "Run Script" for phase in phases if phase.get("isa") == "PBXShellScriptBuildPhase" and phase.get("shellScript") and phase.get("runOnlyForDeploymentPostprocessing") != "1"]

    all_targets = [(project["objects"], target) for project in projects for target in project["native_targets"]]
    for name, bindings in (ctx["attr"].get("bind") or {}).items():
        if name == "*":
            available = _unique([phase for objects, target in all_targets for phase in shell_phases(objects, target)])
            for phase in bindings:
                if phase not in available:
                    _diagnostic_fail("xcode.bind", "bind", "No target has a runnable shell phase named `" + phase + "`.", "Bind a shell phase from this project, such as: " + ", ".join(_nearest_names(phase, available)))
            continue
        matches = [(objects, target) for objects, target in all_targets if target.get("name") == name]
        if len(matches) != 1:
            _diagnostic_fail("xcode.bind", "bind", ("Expected a unique Xcode target named `" + name + "`." if matches else "No Xcode target is named `" + name + "`."), "Use a native target name from this project or workspace, such as: " + ", ".join(_nearest_names(name, [target.get("name") or "" for _, target in all_targets])))
        objects, target = matches[0]
        names = shell_phases(objects, target)
        for phase in bindings:
            if len([candidate for candidate in names if candidate == phase]) != 1:
                _diagnostic_fail("xcode.bind", "bind", "Expected a unique runnable shell phase named `" + phase + "` in target `" + name + "`.", "Use a shell phase in the target: " + ", ".join(names))
    native = _xcode_workspace_native_specs(ctx, projects, name_to_id, configuration)
    return _xcode_package_workspace_seed(ctx, entry_path, projects, native)

def _xcode_workspace_native_specs(ctx, projects, name_to_id, configuration):
    # Pass two: lower every project's native targets, resolving dependencies and
    # test hosts against the workspace-wide name map.
    explicit_configuration = ctx["attr"].get("configuration") or ""
    all_specs = []
    import_deps = {}
    package_edges = []
    package_scopes = {}
    native_spec_names = {}
    test_plan_settings = _xcode_test_plan_settings(ctx)
    native_records = {}
    native_instances = {}
    scheme_test_configurations = _xcode_scheme_test_configurations(ctx)
    workspace_platforms = []
    for project in projects:
        project["platforms"] = _xcode_package_platforms(ctx, project, configuration)
        workspace_platforms = _unique(workspace_platforms + project["platforms"])
    collect_variants = len(workspace_platforms) > 1 or (not explicit_configuration and any([value != configuration for value in scheme_test_configurations.values()]))
    framework_graphs = _xcode_workspace_framework_graphs(ctx, projects, workspace_platforms)
    framework_specs_by_name = {spec["name"]: spec for graph in framework_graphs.values() for spec in graph["specs"]}
    framework_modules_by_name = {}
    comparison_imports = _xcode_unique_xcframework_imports([spec for graph in framework_graphs.values() for spec in graph["specs"]])
    # Scheme comparison happens before graph assembly. A native target only
    # shadows an import if it actually lowers to a spec.
    for project in projects:
        project_path = project["project_path"]
        bundle = _parent_dir(project_path) if _ends_with(project_path, "/project.pbxproj") or _ends_with(project_path, "/project.xcproj") else project_path
        project_name = _basename(bundle)[:-len(".xcodeproj")]
        for target in project["native_targets"]:
            name = name_to_id.get(target.get("name") or "")
            if name in comparison_imports and _xcode_lower_target(ctx, project["objects"], target, project["project_settings"], name_to_id, project["native_by_name"], configuration, project["file_paths"], project["project_dir"], project["path_maps"], test_plan_settings, project_name = project_name) != None:
                comparison_imports.pop(name)
    comparison_products = []
    def emit_project(project):
        objects = project["objects"]
        native_targets = project["native_targets"]
        native_by_name = project["native_by_name"]
        path_maps = project["path_maps"]
        file_paths = project["file_paths"]
        project_settings = project["project_settings"]
        project_dir = project["project_dir"]
        project_path = project["project_path"]
        native_products = {target["productReference"]: name_to_id[target["name"]] for target in native_targets if target.get("productReference") and target.get("name") in name_to_id}

        # Reconcile local Swift package products into Struo Apple libraries. The
        # package manifest supplies graph metadata only; Struo compiles every
        # source target directly rather than delegating package builds.
        package_refs = _xcode_spm_package_refs(objects)
        per_target_products = {}
        for target in native_targets:
            products = _xcode_target_spm_products(objects, target, package_refs)
            per_target_products[target.get("name") or ""] = products
        package_graphs = {}
        def package_graph_for(package_platform):
            if package_platform in package_graphs:
                return package_graphs[package_platform]
            package_minimum_os = _xcode_spm_min_os(ctx, objects, native_targets, package_platform, configuration, project_settings["merged"], path_maps)
            scope = content_sha256(_json_encode([project_path, package_platform]))[:16]
            package_scopes[scope] = {"platform": package_platform, "minimum_os": package_minimum_os, "local_paths": sorted({_xcode_normalize_path(_xcode_abs(_xcode_join(project_dir, package_refs[reference]["path"]))): True for reference in project["root_project"].get("packageReferences") or [] if package_refs[reference]["kind"] == "local"})}
            package_graphs[package_platform] = {"products": {}, "modules": {}, "specs": [], "scope": scope}
            return package_graphs[package_platform]

        for package_platform in project["platforms"]:
            package_graph_for(package_platform)

        # Shared enumeration cache for Xcode 16+ file-system synchronized
        # groups: `glob([base + "/**"])` per group is the hot path in a large
        # project (Tuist ships ~127 synced groups), and the same group root
        # appears across every target that shares the source directory or
        # picks up files from an additive membership set. Keeping the raw
        # walk result per base collapses N walks per group down to one.
        group_walk_cache = {}
        path_maps["synced_project_headers"] = _xcode_synced_project_headers(objects, path_maps, group_walk_cache)
        project_bundle = _parent_dir(project_path) if _ends_with(project_path, "/project.pbxproj") or _ends_with(project_path, "/project.xcproj") else project_path
        project_name = _basename(project_bundle)[:-len(".xcodeproj")]
        def explicit_frameworks(target, spec, linked = None):
            platform = spec["attrs"].get("platform") or project["platforms"][0]
            graph = framework_graphs[platform]
            return _xcode_xcframework_dependencies(objects, target, file_paths, graph["names"], platform, linked = linked)

        def inferred_modules(platform, frameworks, imports, source_specs):
            if not frameworks or not any([module in name_to_id for module in imports]):
                return _unique(imports)
            graph = framework_graphs[platform]
            provided = {}
            for dependency in frameworks:
                if dependency not in graph["provided_modules"]:
                    graph["provided_modules"][dependency] = _xcode_xcframework_provided_modules(graph["by_name"][dependency])
                for module in graph["provided_modules"][dependency]:
                    provided[module] = True
            inferred = []
            for module in _unique(imports):
                if module in provided and module in name_to_id:
                    candidate = source_specs[module] if module in source_specs else base_specs.get(module)
                    attrs = (candidate or {}).get("attrs") or {}
                    name = attrs.get("module_name") or attrs.get("product_name") or name_to_id[module]
                    if candidate == None or _apple_swift_module_name(name) == module:
                        continue
                inferred.append(module)
            return inferred

        project_records = {}

        def add_spec(target, spec, rename = {}, source_specs = {}, target_configuration = configuration, destination_copy = False):
            package_platform = spec["attrs"].get("platform") or project["platforms"][0]
            package_graph = package_graph_for(package_platform)
            xcframework_modules = framework_graphs[package_platform]["modules"]
            linked = []
            direct_imports = explicit_frameworks(target, spec, linked = linked)
            if spec.get("_build_products_framework_paths"):
                spec["_direct_xcframework_imports"] = direct_imports
            for dependency in direct_imports:
                spec["deps"] = _unique(spec["deps"] + ["./" + dependency])
            embed_refs = spec.pop("_test_framework_embed_refs", None)
            if embed_refs != None:
                embeds = _xcode_test_framework_embed_deps(objects, embed_refs, native_by_name, name_to_id, file_paths, framework_graphs[package_platform]["names"])
                if embeds != None:
                    spec["attrs"]["_xcode_test_framework_embeds"] = embeds
                    spec["deps"] = _unique(spec["deps"] + embeds)
            excluded_framework_refs = spec.pop("_framework_embed_header_exclusions", [])
            if excluded_framework_refs:
                selectors, imports = _xcode_framework_embed_exclusion_selectors(objects, excluded_framework_refs, native_products, file_paths, framework_graphs[package_platform]["names"])
                if selectors:
                    spec["attrs"]["_frameworks_without_embedded_headers"] = selectors
                if imports:
                    spec["_framework_embed_import_exclusions"] = imports
            target_products = per_target_products[target.get("name") or ""]
            if spec["attrs"].get("_xcode_package_wrapper"):
                target_products = _xcode_target_spm_products(objects, target, package_refs, package_platform)
            for product in target_products:
                identity = product.get("package_identity") or ""
                dep_ids = package_graph["products"].get(identity + "\x1f" + product["name"]) or package_graph["products"].get(product["name"]) or package_graph["modules"].get(product["name"])
                if dep_ids and type(dep_ids) != "list":
                    dep_ids = [dep_ids]
                for dep_id in dep_ids or []:
                    spec["deps"] = _unique(spec["deps"] + ["./" + dep_id])
            if ctx["attr"].get("dependency_check") == "error":
                spec["attrs"]["_declared_deps"] = list(spec["deps"])
            source_imports = _xcode_swift_imports(spec["srcs"])
            autolink_modules = _xcode_disabled_autolink_modules(spec["attrs"].get("swift_flags") or [])
            dependency_modules = inferred_modules(package_platform, direct_imports, source_imports + autolink_modules, source_specs)
            public_modules = _xcode_swift_imports(spec["srcs"], public_only = True) if spec["kind"] == "apple_framework" else []
            public_name_fallbacks = {}
            package_imports = [module for module in dependency_modules if module not in name_to_id]
            package_edge = {"name": spec["name"], "scope": package_graph["scope"], "products": target_products, "imports": package_imports, "public_imports": public_modules, "public_name_fallbacks": public_name_fallbacks}
            if linked and package_imports:
                package_edge["linked_xcframeworks"] = linked
                package_edge["source_imports"] = [module for module in package_imports if module in source_imports and module not in autolink_modules]
            package_edges.append(package_edge)
            public_linked_imports = []
            if public_modules:
                for dependency in direct_imports:
                    if dependency not in framework_modules_by_name:
                        framework_modules_by_name[dependency] = _xcode_xcframework_selected_modules(framework_specs_by_name[dependency])
                    selected_modules = framework_modules_by_name[dependency]
                    if any([module in public_modules for module in selected_modules]) or (not selected_modules and any([xcframework_modules.get(_xcode_product_dependency_key(module)) == dependency for module in public_modules])):
                        public_linked_imports.append("./" + dependency)
            if public_linked_imports:
                spec["attrs"]["exported_deps"] = _unique((spec["attrs"].get("exported_deps") or []) + public_linked_imports)
            inferred_xcframeworks = []
            for module in dependency_modules:
                xcframework_dep = xcframework_modules.get(_xcode_product_dependency_key(module))
                dep_ids = name_to_id.get(module) or package_graph["modules"].get(module) or package_graph["products"].get(module) or xcframework_dep
                if dep_ids and type(dep_ids) != "list":
                    dep_ids = [dep_ids]
                for dep_id in dep_ids or []:
                    if dep_id != spec["name"] and module in public_modules and module not in name_to_id:
                        spec["attrs"]["exported_deps"] = _unique((spec["attrs"].get("exported_deps") or []) + ["./" + dep_id])
                    if dep_id != spec["name"] and "./" + dep_id not in spec["deps"]:
                        spec["deps"] = spec["deps"] + ["./" + dep_id]
                        import_deps[spec["name"]] = (import_deps.get(spec["name"]) or []) + ["./" + dep_id]
                        if dep_id == xcframework_dep:
                            inferred_xcframeworks.append("./" + dep_id)
                        if module in public_modules and module in name_to_id:
                            public_name_fallbacks[module] = _xcode_renamed_deps(["./" + dep_id], rename)[0]
            if inferred_xcframeworks and spec["kind"] in ["apple_library", "apple_framework", "apple_application", "apple_executable", "apple_test_bundle"]:
                spec["attrs"]["_xcode_inferred_xcframeworks"] = inferred_xcframeworks
            if spec["kind"] == "apple_library":
                spec["attrs"]["exported_deps"] = list(spec["deps"])
            for field in ["exported_deps", "_declared_deps", "_xcode_inferred_xcframeworks", "_xcode_test_framework_embeds", "_xcode_unlinked_frameworks", "watch_applications", "system_extensions", "_frameworks_without_embedded_headers"]:
                if field in spec["attrs"]:
                    spec["attrs"][field] = [dep for dep in _xcode_renamed_deps(spec["attrs"][field], rename) if dep != "./" + spec["name"]]
            if spec["attrs"].get("_xcode_test_host"):
                spec["attrs"]["_xcode_test_host"] = _xcode_renamed_deps([spec["attrs"]["_xcode_test_host"]], rename)[0]
            spec["deps"] = [dep for dep in _xcode_renamed_deps(spec["deps"], rename) if dep != "./" + spec["name"]]
            if spec["name"] in import_deps:
                import_deps[spec["name"]] = _xcode_renamed_deps(import_deps[spec["name"]], rename)
            if _basename(project_bundle) == "Pods.xcodeproj" and spec["kind"] in ["apple_library", "apple_framework", "apple_resource_bundle"]:
                spec["attrs"]["_dependency_inventory"] = _xcode_pod_inventory(ctx, project_dir, target.get("name") or "")
            all_specs.append(spec)
            if collect_variants:
                logical_name = name_to_id.get(target.get("name") or "")
                if logical_name in project_records:
                    native_instances.setdefault(spec["name"], {
                        "spec": spec,
                        "record": project_records[logical_name],
                        "configuration": target_configuration,
                        "rename": rename,
                        "source_specs": source_specs,
                        "destination_copy": destination_copy,
                    })

        settings_by_configuration = {configuration: project_settings}

        def project_configuration(target_configuration):
            if target_configuration not in settings_by_configuration:
                settings_by_configuration[target_configuration] = _xcode_project_settings(ctx, objects, project["root"], target_configuration, path_maps)
            return settings_by_configuration[target_configuration]

        def lower(target, target_configuration, output_name = "", platform = ""):
            return _xcode_lower_target(ctx, objects, target, project_configuration(target_configuration), name_to_id, native_by_name, target_configuration, file_paths, project_dir, path_maps, test_plan_settings, group_walk_cache = group_walk_cache, project_name = project_name, output_name = output_name, destination = platform)

        def supports_destination(target, target_configuration, platform):
            if _xcode_product_kind(target.get("productType") or "") not in ["framework", "library", "bundle"]:
                return False
            project_configuration_settings = project_configuration(target_configuration)
            project_settings = project_configuration_settings["merged"]
            layers = _xcode_config_setting_layers(ctx, objects, objects.get(target.get("buildConfigurationList")) or {}, target_configuration, path_maps, lower = project_settings)
            overrides = ctx["attr"].get("build_settings") or {}
            settings = _xcode_merge_setting_layers(project_settings, layers["settings"], overrides)
            target_name = target.get("name") or ""
            parameters = _xcode_target_parameters(ctx, platform, layers["configuration"], target_name)
            settings = _xcode_select_conditional_settings(settings, parameters)
            settings.pop(_XCODE_SUPPORTED_PLATFORMS, None)
            _xcode_resolve_ordered_settings(settings, project_configuration_settings["ordered"] + layers["ordered"], parameters, [parameters["sdk"]], overrides, [_XCODE_SUPPORTED_PLATFORMS])
            if _XCODE_SUPPORTED_PLATFORMS not in settings:
                # Xcode lets an automatic SDK follow the imposed destination
                # when the target does not declare supported platforms.
                if _xcode_scalar(settings.get("SDKROOT")).lower() == "auto":
                    return True
                return platform == _xcode_effective_platform(settings, project_settings)
            sdk = parameters["sdk"]
            return sdk in _xcode_supported_sdk_names(settings, {
                "CONFIGURATION": parameters["config"],
                "CURRENT_ARCH": parameters["arch"],
                "PLATFORM_NAME": sdk,
                "TARGET_NAME": target_name,
            })

        base_specs = {}
        for target in native_targets:
            name = name_to_id.get(target.get("name") or "")
            if collect_variants and name:
                record = {"name": name, "target": target, "project": project_path, "lower": lower, "add": add_spec, "supports": supports_destination}
                project_records[name] = record
                native_records.setdefault(name, record)
            base_specs[target.get("name") or ""] = lower(target, configuration)

        # `xcodebuild test -scheme` builds a test bundle and everything it
        # reaches with the scheme's TestAction configuration. When that differs
        # from the project configuration, the test is lowered with it, along
        # with each target it reaches whose settings differ or that reaches one
        # that does. Those copies get a configuration suffix, so build roots
        # keep the project configuration. An explicit `configuration` applies
        # to tests too, as `-configuration` does for `xcodebuild`.
        names_by_id = {(name_to_id.get(name) or ""): name for name in native_by_name.keys()}
        workspace_ids = {value: True for value in name_to_id.values()}
        package_ids = {spec["name"]: True for graph in package_graphs.values() + framework_graphs.values() for spec in graph["specs"]}
        test_configurations = {}
        if not explicit_configuration:
            for name, spec in base_specs.items():
                test_configuration = scheme_test_configurations.get(name) or ""
                if spec != None and spec["kind"] == "apple_test_bundle" and test_configuration and test_configuration != configuration and test_configuration in project["configurations"]:
                    test_configurations[name] = test_configuration
        variant_tests = {}
        for test_configuration in sorted(_unique(test_configurations.values())):
            tests = sorted([name for name, value in test_configurations.items() if value == test_configuration])
            lowered = {}
            edge_cache = {}
            reach_cache = {}

            def edges(name):
                # Declared dependencies, the test host, and imports of project
                # targets, which become dependency edges below.
                if name in edge_cache:
                    return edge_cache[name]
                if name not in lowered:
                    lowered[name] = lower(native_by_name[name], test_configuration)
                spec = lowered[name]
                copies = [spec] if spec != None else []
                for platform in workspace_platforms:
                    if spec != None and platform != spec["attrs"].get("platform", "macos") and supports_destination(native_by_name[name], test_configuration, platform):
                        variant = lower(native_by_name[name], test_configuration, platform = platform)
                        if variant != None:
                            copies.append(variant)
                ids = []
                for copy in copies:
                    ids += [dep[2:] for dep in copy["deps"] if dep.startswith("./")]
                    platform = copy["attrs"].get("platform") or project["platforms"][0]
                    frameworks = explicit_frameworks(native_by_name[name], copy)
                    imports = _xcode_swift_imports(copy["srcs"])
                    if frameworks:
                        for module in imports:
                            if module in native_by_name and module not in lowered:
                                lowered[module] = lower(native_by_name[module], test_configuration)
                    imports = inferred_modules(platform, frameworks, imports, lowered)
                    ids = ids + [name_to_id.get(module) or "" for module in imports]
                ids = _unique([dep_id for dep_id in ids if dep_id in workspace_ids and dep_id != (spec or {}).get("name")])
                edge_cache[name] = ids
                return ids

            def reach(name):
                if name in reach_cache:
                    return reach_cache[name]
                seen = {}
                frontier = [name]
                for _ in range(len(workspace_ids) + 1):
                    next_frontier = []
                    for current in frontier:
                        for dep_id in edges(current):
                            if dep_id not in seen:
                                seen[dep_id] = True
                                if dep_id in names_by_id:
                                    next_frontier.append(names_by_id[dep_id])
                    frontier = next_frontier
                reach_cache[name] = list(seen.keys())
                return reach_cache[name]

            # A test with no sources in this configuration, or that reaches a
            # target in another project or one with no sources in this
            # configuration, keeps the project configuration, since those
            # targets cannot be swapped for copies.
            for name in tests:
                edges(name)
            tests = [
                name
                for name in tests
                if lowered[name] != None and not [
                    dep_id
                    for dep_id in reach(name)
                    if dep_id not in names_by_id or (base_specs[names_by_id[dep_id]] != None and lowered[names_by_id[dep_id]] == None)
                ]
            ]
            members = _unique([dep_id for name in tests for dep_id in reach(name)])
            suffix = "_" + _xcode_sanitized_target_name(test_configuration)
            def normalized_spec(name, spec, specs_by_name, target_configuration):
                if not spec:
                    return spec
                comparable_spec = dict(spec)
                candidates = comparable_spec.pop("_build_products_framework_paths", {})
                if not candidates:
                    return comparable_spec
                attrs = dict(spec["attrs"])
                platform = attrs.get("platform") or project["platforms"][0]
                if not comparison_products:
                    comparison_products.append(_xcode_xcframework_products(comparison_imports))
                direct_imports = _xcode_xcframework_dependencies(objects, native_by_name[name], file_paths, framework_graphs[platform]["names"], platform)
                dependencies = [spec]
                for dep in reach(name):
                    if dep not in names_by_id:
                        continue
                    dep_name = names_by_id[dep]
                    dep_spec = specs_by_name.get(dep_name)
                    if dep_spec != None and platform != dep_spec["attrs"].get("platform", "macos") and supports_destination(native_by_name[dep_name], target_configuration, platform):
                        dep_spec = lower(native_by_name[dep_name], target_configuration, platform = platform)
                    dependencies.append(dep_spec)
                native_products = _xcode_native_framework_products(dependencies)
                comparable_spec["attrs"] = _xcode_remap_products_paths(ctx, attrs, candidates, spec["name"], direct_imports, comparison_products[0], native_products)
                return comparable_spec

            def comparable(name, specs_by_name, target_configuration):
                spec = specs_by_name[name]
                copies = [normalized_spec(name, spec, specs_by_name, target_configuration)]
                for platform in workspace_platforms:
                    if spec != None and platform != spec["attrs"].get("platform", "macos") and supports_destination(native_by_name[name], target_configuration, platform):
                        variant = lower(native_by_name[name], target_configuration, platform = platform)
                        copies.append(normalized_spec(name, variant, specs_by_name, target_configuration))
                return copies

            changed = {dep_id: True for dep_id in members if comparable(names_by_id[dep_id], lowered, test_configuration) != comparable(names_by_id[dep_id], base_specs, configuration)}
            rename = {}
            for dep_id in members:
                if lowered[names_by_id[dep_id]] != None and [changed_id for changed_id in [dep_id] + reach(names_by_id[dep_id]) if changed.get(changed_id)]:
                    rename[dep_id] = dep_id + suffix
            if [variant for variant in rename.values() if variant in workspace_ids or variant in package_ids]:
                continue
            source_specs = dict(lowered)
            for name in tests:
                variant_tests[name] = (lowered[name], rename, source_specs, test_configuration)
            for dep_id in members:
                if dep_id not in rename:
                    continue
                name = names_by_id[dep_id]
                spec = lower(native_by_name[name], test_configuration, output_name = rename[dep_id])
                if spec["kind"] in ["apple_library", "apple_framework"] and not spec["attrs"].get("module_name"):
                    spec["attrs"]["module_name"] = spec["name"]
                spec["name"] = rename[dep_id]
                add_spec(native_by_name[name], spec, rename, source_specs, test_configuration)

        for target in native_targets:
            name = target.get("name") or ""
            if name in variant_tests:
                spec, rename, source_specs, test_configuration = variant_tests[name]
                add_spec(target, spec, rename, source_specs, test_configuration)
            elif base_specs[name] != None:
                add_spec(target, base_specs[name])
            else:
                continue
            native_spec_names[name_to_id.get(name) or _xcode_sanitized_target_name(name)] = True
        for package_graph in package_graphs.values():
            for spec in package_graph["specs"]:
                if spec["kind"] in ["apple_library", "apple_framework", "apple_application", "apple_executable", "apple_test_bundle", "swift_macro"]:
                    if ctx["attr"].get("explicit_modules"):
                        spec["attrs"]["explicit_modules"] = True
                    if ctx["attr"].get("dependency_check"):
                        spec["attrs"]["dependency_check"] = ctx["attr"]["dependency_check"]
            all_specs.extend(package_graph["specs"])

    for project in projects:
        emit_project(project)
    if collect_variants:
        _xcode_workspace_platform_variants(native_records, native_instances, framework_specs_by_name, len(workspace_platforms), configuration, import_deps, package_edges)
    for framework_graph in framework_graphs.values():
        all_specs.extend(framework_graph["specs"])

    # A target id can appear in more than one project (rare); keep the first.
    specs = []
    seen_ids = {}
    unique_imports = _xcode_unique_xcframework_imports(all_specs)
    for spec in all_specs:
        if spec["name"] in seen_ids:
            continue
        seen_ids[spec["name"]] = True
        excluded_imports = ["./" + name for name in spec.pop("_framework_embed_import_exclusions", []) if name in unique_imports]
        if excluded_imports:
            attrs = spec["attrs"]
            attrs["_frameworks_without_embedded_headers"] = _unique((attrs.get("_frameworks_without_embedded_headers") or []) + excluded_imports)
        specs.append(spec)

    for platform, framework_graph in framework_graphs.items():
        _xcode_attach_xcframework_module_dependencies([spec for spec in specs if (spec.get("attrs") or {}).get("platform", "macos") == platform], framework_graph["modules"])

    # Drop dependency edges to targets that were not emitted (for example a
    # resource-only extension, or a pod linked only through an xcconfig), so no
    # consumer references a target that is not in the graph.
    emitted = {spec["name"]: spec["kind"] for spec in specs}
    # An import names a module, and targets of different platforms can produce
    # the same module, as a macOS and an iOS app both named `App` do. Xcode
    # only links a target of the importer's own platform, so an edge inferred
    # from an import to another platform's target is dropped.
    spec_platforms = {spec["name"]: (spec.get("attrs") or {}).get("platform", "macos") for spec in specs}
    host_tools = {spec["name"]: True for spec in specs if (spec.get("attrs") or {}).get("_xcode_host_build")}
    package_edges_by_name = {edge["name"]: edge for edge in package_edges}
    modules_by_id = {spec["name"]: _apple_swift_module_name(spec["attrs"].get("module_name") or spec["attrs"].get("product_name") or spec["name"]) for spec in specs if spec["kind"] in ["apple_library", "apple_framework"]}
    pending_path_remaps = []
    for spec in specs:
        platform = spec_platforms[spec["name"]]
        inferred_deps = import_deps.get(spec["name"]) or []
        foreign = [dep for dep in inferred_deps if spec_platforms.get(dep[2:], platform) != platform]
        spec["deps"] = [dep for dep in spec["deps"] if dep[2:] in emitted and dep not in foreign]
        if spec["kind"] in ["apple_library", "apple_framework", "apple_application", "apple_executable", "apple_test_bundle"]:
            tools = [dep for dep in spec["deps"] if dep[2:] in host_tools]
            if tools:
                spec["dependencies"] = dict(spec.get("dependencies") or {}, build_tools = tools)
            prerequisites = []
            if spec["kind"] == "apple_test_bundle":
                prerequisites = [dep for dep in spec["deps"] if emitted[dep[2:]] == "apple_test_bundle" and dep not in inferred_deps]
                if prerequisites:
                    spec["dependencies"] = dict(spec.get("dependencies") or {}, build_order = prerequisites)
            unlinked = tools + prerequisites
            if unlinked:
                spec["deps"] = [dep for dep in spec["deps"] if dep not in unlinked]
                for field in ["exported_deps", "_declared_deps"]:
                    if field in spec["attrs"]:
                        spec["attrs"][field] = [dep for dep in spec["attrs"][field] if dep not in unlinked]
        if spec["name"] in host_tools:
            incompatible = [dep for dep in spec["deps"] if spec_platforms[dep[2:]] != "macos"]
            if incompatible:
                spec["attrs"]["_xcode_incompatible_host_deps"] = incompatible
        if foreign and "exported_deps" in (spec.get("attrs") or {}):
            spec["attrs"]["exported_deps"] = [dep for dep in spec["attrs"]["exported_deps"] if dep not in foreign]
        for field in ["watch_applications", "system_extensions"]:
            if spec["attrs"].get(field):
                spec["attrs"][field] = [dep for dep in spec["attrs"][field] if dep[2:] in emitted]
        package_edge = package_edges_by_name.get(spec["name"])
        if package_edge and package_edge["public_imports"]:
            declared_modules = {modules_by_id[dep[2:]]: True for dep in spec["deps"] if dep not in inferred_deps and dep[2:] in modules_by_id}
            shadowed = [dep for module, dep in package_edge["public_name_fallbacks"].items() if module in declared_modules and modules_by_id.get(dep[2:]) != module]
            spec["deps"] = [dep for dep in spec["deps"] if dep not in shadowed]
            matching_deps = [dep for dep in spec["deps"] if modules_by_id.get(dep[2:]) in package_edge["public_imports"]]
            spec["attrs"]["exported_deps"] = _unique((spec["attrs"].get("exported_deps") or []) + matching_deps)
            package_edge["imports"] = [module for module in package_edge["imports"] if module not in declared_modules]
            package_edge["public_name_fallbacks"] = {module: dep for module, dep in package_edge["public_name_fallbacks"].items() if dep in spec["deps"] and modules_by_id.get(dep[2:]) != module}
        candidates = spec.pop("_build_products_framework_paths", {})
        direct_imports = spec.pop("_direct_xcframework_imports", [])
        if candidates:
            pending_path_remaps.append((spec, candidates, direct_imports))

    if pending_path_remaps:
        products = _xcode_xcframework_products(unique_imports)
        native_names = _xcode_native_framework_products(specs)
        specs_by_name = {spec["name"]: spec for spec in specs} if native_names else {}
        for spec, candidates, direct_imports in pending_path_remaps:
            if any([name not in unique_imports or "./" + name not in spec["deps"] for name in direct_imports]):
                continue
            attrs = spec["attrs"]
            platform = spec_platforms[spec["name"]]
            may_have_native_product = any([(platform, path.split("/", 1)[0]) in native_names for paths in candidates.values() for path in paths.values()])
            native_products = _xcode_native_framework_products(_xcode_reachable_specs(spec, specs_by_name)) if may_have_native_product else {}
            unlinked_products = _xcode_unlinked_modulemap_products(spec, candidates, native_products, native_names, products, specs_by_name) if may_have_native_product else {}
            _xcode_remap_products_paths(ctx, attrs, candidates, spec["name"], direct_imports, products, native_products, unlinked_products)
            if attrs.get("_xcode_product_modulemaps"):
                modulemap_products = _unique([ref for flags in attrs["_xcode_product_modulemaps"].values() for ref in flags.values()])
                spec["dependencies"] = dict(spec.get("dependencies") or {}, modulemap_products = modulemap_products)
                for ref in modulemap_products:
                    specs_by_name[ref[2:]]["attrs"]["_xcode_provides_product_modulemap"] = True
    for spec in specs:
        spec.pop("_native_framework_product", None)

    _xcode_reuse_dependency_modulemaps(ctx, specs)

    if ctx["attr"].get("coverage_per_test"):
        _apple_coverage_native_specs(specs)

    # Native applications are the natural build roots. Library-only projects
    # build their non-test products, while resolver metadata selects native test
    # bundles. Package targets remain reachable only through native dependencies.
    native_specs = [spec for spec in specs if spec["name"] in native_spec_names]
    return {"targets": specs, "roots": _xcode_roots(native_specs), "attrs": {"_default_test_roots": [spec["name"] for spec in native_specs if spec["kind"] == "apple_test_bundle"]}, "package_edges": package_edges, "package_scopes": package_scopes}

def _xcode_workspace_platform_variants(records, instances, framework_specs, platform_count, configuration, import_deps, package_edges):
    names = {name: True for name in records.keys() + instances.keys() + framework_specs.keys()}
    contexts = {}
    for instance in instances.values():
        spec = instance["spec"]
        contexts[(instance["record"]["name"], instance["configuration"], spec["attrs"]["platform"])] = spec["name"]

    # Discover alternate destinations through lowered dependency edges so the
    # same rules govern declared dependencies, linked products and Swift imports.
    # The original label stays selectable at its ordinary destination.
    frontier = list(instances.keys())
    configurations = _unique([instance["configuration"] for instance in instances.values()] + [configuration])
    package_edges_by_name = {edge["name"]: edge for edge in package_edges}
    for _ in range(len(records) * len(configurations) * platform_count + 1):
        if not frontier:
            break
        next_frontier = []
        for name in frontier:
            instance = instances[name]
            spec = instance["spec"]
            platform = spec["attrs"]["platform"]
            rename = {}
            for dep in spec["deps"]:
                dep_name = dep[2:]
                dependency = instances.get(dep_name)
                record = dependency["record"] if dependency else records.get(dep_name)
                if not record:
                    continue
                same_project = record["project"] == instance["record"]["project"]
                target_configuration = dependency["configuration"] if dependency else configuration
                prerequisite = False
                if dependency and dependency["spec"]["attrs"]["platform"] == platform:
                    # A prerequisite builds in the caller's configuration even
                    # when its own scheme selects a different TestAction.
                    prerequisite = spec["kind"] == "apple_test_bundle" and dependency["spec"]["kind"] == "apple_test_bundle" and dep not in import_deps.get(name, [])
                    if not same_project or target_configuration == instance["configuration"] or (not prerequisite and not instance["destination_copy"]):
                        continue
                if same_project:
                    target_configuration = instance["configuration"]
                key = (record["name"], target_configuration, platform)
                if key not in contexts:
                    contexts[key] = ""
                    target = record["target"]
                    if not prerequisite and not record["supports"](target, target_configuration, platform):
                        continue
                    suffix = ("_" + _xcode_sanitized_target_name(target_configuration)) if target_configuration != configuration else ""
                    variant_name = _xcode_available_variant_name(record["name"] + "_" + platform + suffix, names)
                    variant = record["lower"](target, target_configuration, variant_name, platform)
                    if variant == None:
                        continue
                    if variant["kind"] in ["apple_library", "apple_framework"] and not variant["attrs"].get("module_name"):
                        variant["attrs"]["module_name"] = record["name"]
                    variant["name"] = variant_name
                    names[variant_name] = True
                    contexts[key] = variant_name
                    scheme_rename = instance["rename"] if same_project else {}
                    source_specs = instance["source_specs"] if same_project else {}
                    record["add"](target, variant, scheme_rename, source_specs, target_configuration, destination_copy = True)
                    package_edges_by_name[variant_name] = package_edges[-1]
                    next_frontier.append(variant_name)
                if contexts[key]:
                    rename[dep_name] = contexts[key]
            if not rename:
                continue
            spec["deps"] = _unique(_xcode_renamed_deps(spec["deps"], rename))
            for field in ["exported_deps", "_declared_deps", "_xcode_test_framework_embeds", "_xcode_unlinked_frameworks", "watch_applications", "_frameworks_without_embedded_headers"]:
                if field in spec["attrs"]:
                    spec["attrs"][field] = _unique(_xcode_renamed_deps(spec["attrs"][field], rename))
            if name in import_deps:
                import_deps[name] = _xcode_renamed_deps(import_deps[name], rename)
            edge = package_edges_by_name[name]
            edge["public_name_fallbacks"] = {module: _xcode_renamed_deps([dep], rename)[0] for module, dep in edge["public_name_fallbacks"].items()}
        frontier = next_frontier

def _xcode_available_variant_name(preferred, names):
    if preferred not in names:
        return preferred
    for index in range(2, len(names) + 3):
        candidate = preferred + "_" + str(index)
        if candidate not in names:
            return candidate

def _xcode_package_platforms(ctx, project, configuration):
    platforms = []
    project_settings = project["project_settings"]["merged"]
    overrides = ctx["attr"].get("build_settings") or {}
    wanted = ctx["attr"].get("configuration") or "Debug"
    for target in project["native_targets"]:
        if not _xcode_product_kind(target.get("productType") or ""):
            continue
        config_list = project["objects"].get(target.get("buildConfigurationList")) or {}
        layers = _xcode_config_setting_layers(ctx, project["objects"], config_list, wanted, project["path_maps"], lower = project_settings)
        settings = _xcode_merge_setting_layers(project_settings, layers["settings"], overrides)
        platform = "macos" if target.get("productType") == "com.apple.product-type.tool.host-build" else _xcode_effective_platform(settings, project_settings)
        if platform not in platforms:
            platforms.append(platform)
    return platforms or ["macos"]

def _xcode_workspace_framework_graphs(ctx, projects, platforms):
    graphs = {}
    sdk_variant = ctx["attr"].get("sdk_variant") or "simulator"
    for platform in platforms:
        specs = _xcode_workspace_xcframework_specs(projects, platform, sdk_variant)
        names = _xcode_xcframework_name_map(specs)
        for project in projects:
            _xcode_register_absolute_xcframework_refs(project["objects"], specs, names, platform, sdk_variant)
        suffix = "_" + platform if len(platforms) > 1 else ""
        if suffix:
            for spec in specs:
                spec["name"] += suffix
            names = {name: target + suffix for name, target in names.items()}
        modules = {}
        for project in projects:
            modules.update(_xcode_xcframework_module_map(project["objects"], project["file_paths"], names))
        graphs[platform] = {"specs": specs, "names": names, "modules": modules, "by_name": {spec["name"]: spec for spec in specs}, "provided_modules": {}}
    return graphs

def _xcode_workspace_xcframework_specs(projects, platform, sdk_variant):
    # CocoaPods and similar project generators may leave a prebuilt framework
    # next to a native target instead of expressing it as a package dependency.
    # Treat each bundle a project file reference points at as a typed import so
    # its selected slice participates in compilation and linking. Copies the
    # projects do not reference, such as package build artifacts or Struo's own
    # state, stay out of the graph.
    bundles = {}
    for project in projects:
        file_paths = project["file_paths"]
        for file_ref_id, file_ref in project["objects"].items():
            if type(file_ref) != "dict" or file_ref.get("isa") != "PBXFileReference":
                continue
            bundle = _xcode_workspace_input_path(file_paths.get(file_ref_id) or _xcode_file_ref_path({}, file_ref))
            if _ends_with(bundle, ".xcframework") and not bundle.startswith("../") and host_file_exists(_xcode_abs(bundle + "/Info.plist")):
                bundles[bundle] = True
    specs = []
    for bundle in sorted(bundles.keys()):
        name = "XCFramework_" + _xcode_sanitized_target_name(bundle)
        specs.append({
            "name": name,
            "kind": "apple_xcframework_import",
            "deps": [],
            "srcs": [],
            "attrs": {
                "bundle": bundle,
                "platform": platform,
                "sdk_variant": sdk_variant,
                "_dependency_inventory": _apple_prebuilt_inventory({"label": {"id": name}}, bundle),
            },
        })
    return specs

def _xcode_absolute_xcframework_refs(objects):
    refs = []
    root = _xcode_workspace_root()
    for obj in objects.values():
        if type(obj) != "dict" or obj.get("isa") != "PBXFileReference":
            continue
        path = obj.get("path") or ""
        if not path.startswith("/") or not _ends_with(path, ".xcframework"):
            continue
        if root and path.startswith(root):
            continue
        if path not in refs:
            refs.append(path)
    return refs

def _xcode_register_absolute_xcframework_refs(objects, xcframework_specs, xcframework_names, platform, sdk_variant):
    # A generated project may reference a prebuilt XCFramework by an absolute
    # path outside the workspace (for example a per-target artifact cache
    # entry that has no workspace symlink). The workspace scan cannot discover
    # those bundles, and action inputs must stay workspace-relative, so bridge
    # each referenced bundle through a workspace alias symlink — the same
    # shape as the generator's own derived search-path symlinks — and
    # register the alias as an import spec.
    for source in _xcode_absolute_xcframework_refs(objects):
        if source in xcframework_names:
            continue
        if not host_file_exists(source + "/Info.plist"):
            continue
        resolved = _xcode_realpath(source) or source
        existing = xcframework_names.get(resolved) or ""
        if existing:
            xcframework_names[source] = existing
            continue
        alias_dir = ".struo/xcframework-refs/" + _xcode_sanitized_target_name(_parent_dir(source))
        alias = alias_dir + "/" + _basename(source)
        absolute_alias = _xcode_abs(alias)
        if not host_path_exists(absolute_alias):
            host_command([
                host_which("sh"),
                "-c",
                "mkdir -p \"$1\" && ln -sfn \"$2\" \"$3\"",
                "xcframework-alias",
                _xcode_abs(alias_dir),
                source,
                absolute_alias,
            ])
            if not host_path_exists(absolute_alias):
                continue
        name = "XCFramework_" + _xcode_sanitized_target_name(alias)
        xcframework_specs.append({
            "name": name,
            "kind": "apple_xcframework_import",
            "deps": [],
            "srcs": [],
            "attrs": {
                "bundle": alias,
                "platform": platform,
                "sdk_variant": sdk_variant,
                "_dependency_inventory": _apple_prebuilt_inventory({"label": {"id": name}}, alias),
            },
        })
        xcframework_names[source] = name
        xcframework_names[alias] = name
        if resolved not in xcframework_names:
            xcframework_names[resolved] = name

def _xcode_transitive_deps(objects, direct_deps, name_to_id, native_by_name, platform, seen = None, behind_framework = False):
    seen = seen or {}
    out = []
    for name in direct_deps:
        dep_id = name_to_id.get(name) or _xcode_sanitized_target_name(name)
        if not dep_id or (dep_id, behind_framework) in seen:
            continue
        seen[(dep_id, behind_framework)] = True
        dep_target = native_by_name.get(name) or {}
        product = dep_target.get("productType") or ""
        # A framework owns its static wrappers. Keep walking for visible frameworks,
        # and allow an independent test link to the same archive in either order.
        if dep_id not in out and (not behind_framework or product != "com.apple.product-type.library.static"):
            out.append(dep_id)
        # A prerequisite test bundle owns its own host and link closure.
        kind = _xcode_product_kind(product)
        if not dep_target or product == "com.apple.product-type.tool.host-build" or kind == "test":
            continue
        # Let each producer propagate its own archives up to the dynamic link boundary.
        children = _xcode_target_dependencies(objects, dep_target, platform) + _xcode_framework_product_dependencies(objects, dep_target, name_to_id, native_by_name, platform, link_archives = False)
        for transitive in _xcode_transitive_deps(objects, children, name_to_id, native_by_name, platform, seen, behind_framework or kind == "framework"):
            if transitive not in out:
                out.append(transitive)
    return out

def _xcode_roots(specs):
    # Applications are the natural root for an Xcode project. When there is no
    # application (a tool-only project such as a Swift Package Manager CLI, or
    # the generated Tuist project whose `tuist` target is a command-line tool),
    # any executable is the next best root: a build request without an explicit
    # target still resolves to something a user would run, rather than an
    # arbitrary framework product.
    applications = [spec["name"] for spec in specs if spec["kind"] == "apple_application"]
    if applications:
        return applications
    executables = [spec["name"] for spec in specs if spec["kind"] == "apple_executable"]
    if executables:
        return executables
    products = [spec["name"] for spec in specs if spec["kind"] != "apple_test_bundle"]
    if products:
        return products
    return [spec["name"] for spec in specs]

def _xcode_sdk_name(platform, sdk_variant):
    return {
        "ios": "iphonesimulator" if sdk_variant == "simulator" else "iphoneos",
        "tvos": "appletvsimulator" if sdk_variant == "simulator" else "appletvos",
        "watchos": "watchsimulator" if sdk_variant == "simulator" else "watchos",
        "visionos": "xrsimulator" if sdk_variant == "simulator" else "xros",
        "macos": "macosx",
    }.get(platform) or ""

def _xcode_target_parameters(ctx, platform, configuration, target_name, sdkroot = ""):
    sdk_variant = ctx["attr"].get("sdk_variant") or "simulator"
    return {
        "arch": _apple_default_arch(platform, sdk_variant),
        "config": configuration,
        "sdk": _xcode_sdk_name(platform, sdk_variant) or sdkroot,
        "target": target_name,
    }

def _xcode_lower_target(ctx, objects, target, project_settings, name_to_id, native_by_name, configuration, file_paths, project_dir, path_maps, test_plan_settings = {}, group_walk_cache = None, project_name = "", output_name = "", destination = ""):
    product_type = target.get("productType") or ""
    kind = _xcode_product_kind(product_type)
    if not kind:
        _diagnostic_fail(
            "xcode_product_type_unsupported",
            "project",
            "Xcode target `" + (target.get("name") or "") + "` has unsupported product type `" + product_type + "`; its graph cannot be loaded completely",
            "Use an explicitly declared target kind for this product or add support for its Xcode product type",
        )

    config_list = objects.get(target.get("buildConfigurationList")) or {}
    target_layers = _xcode_config_setting_layers(ctx, objects, config_list, configuration, path_maps, lower = project_settings["merged"])
    selected_configuration = target_layers["configuration"]
    overrides = ctx["attr"].get("build_settings") or {}
    settings = _xcode_merge_setting_layers(project_settings["merged"], target_layers["settings"], overrides)

    target_name = target.get("name") or ""
    sanitized = _xcode_sanitized_target_name(target_name)
    sdkroot = _xcode_scalar(settings.get("SDKROOT")) or _xcode_scalar(project_settings["merged"].get("SDKROOT"))
    host_build = product_type == "com.apple.product-type.tool.host-build"
    platform = "macos" if host_build else destination or _xcode_effective_platform(settings, project_settings["merged"])
    parameters = _xcode_target_parameters(ctx, platform, selected_configuration, target_name, sdkroot)
    sdk_name = parameters["sdk"]
    build_arch = parameters["arch"]
    settings = _xcode_select_conditional_settings(settings, parameters)
    facts = ctx.get("_xcode_facts")
    if facts != None and sdk_name:
        component, sdk = _apple_facts_sdk(facts, sdk_name)
        resolved_sdkroot = _apple_facts_text(facts, component, sdk["sdk"])
        sdk_settings = sdk["settings"]
    else:
        resolved_sdkroot = host_command([host_which("xcrun"), "--sdk", sdk_name, "--show-sdk-path"], env = _developer_env(ctx["attr"].get("xcode_developer_dir") or "")).strip() if sdk_name else sdkroot
        sdk_settings = _xcode_sdk_settings(resolved_sdkroot)
    canonical_sdk = sdk_settings.get("CanonicalName") or sdk_name
    sdk_names = [canonical_sdk] if canonical_sdk else []
    if str(sdk_settings.get("IsBaseSDK", sdk_settings.get("isBaseSDK"))).lower() in ["true", "yes", "1"]:
        sdk_names += sdk_settings.get("PropertyConditionFallbackNames") or []
    _xcode_resolve_ordered_settings(settings, project_settings["ordered"] + target_layers["ordered"], parameters, sdk_names, overrides)
    # Generated files land in the directory of the emitted target, which is
    # a configuration copy's own name.
    output_name = output_name or target_name
    swift_list_settings = {}
    subs = _xcode_setting_subs(ctx, target_name, target_name, resolved_sdkroot, settings, project_dir, selected_configuration, project_name, sdk_name, output_name = output_name, sdk_settings = sdk_settings, swift_list_settings = swift_list_settings, resolve_srcroot = False)
    subs["PLATFORM_NAME"] = sdk_name
    subs["ARCHS"] = build_arch
    subs["CURRENT_ARCH"] = build_arch
    subs["NATIVE_ARCH_ACTUAL"] = host_arch()
    static_library = kind == "library" or (kind == "framework" and _xcode_framework_is_static(settings, product_type))
    product_name = _xcode_resolve_product_and_root(settings, target, subs, kind, platform, static_library)
    if kind in ["test", "application", "extension", "system_extension", "watch_app", "framework", "bundle"] and not static_library and not subs.get("PRODUCT_BUNDLE_PACKAGE_TYPE"):
        subs["PRODUCT_BUNDLE_PACKAGE_TYPE"] = {
            "com.apple.product-type.system-extension": "SYSX",
            "com.apple.product-type.driver-extension": "DEXT",
            "com.apple.product-type.spotlight-importer": "BNDL",
        }.get(product_type) or {"application": "APPL", "watch_app": "APPL", "extension": "XPC!", "framework": "FMWK"}.get(kind) or "BNDL"
    signing_identity = "" if platform in ["macos", "macosx"] and _xcode_scalar(settings.get("CODE_SIGNING_ALLOWED")).upper() == "NO" else "-"
    subs["CODE_SIGN_IDENTITY"] = signing_identity
    subs["EXPANDED_CODE_SIGN_IDENTITY"] = signing_identity

    absolute_root_subs = dict(subs, PROJECT_DIR = _xcode_normalize_path(_xcode_abs(subs["PROJECT_DIR"])), SRCROOT = _xcode_normalize_path(_xcode_abs(subs["SRCROOT"])))
    excluded = _xcode_setting_to_list(settings.get("EXCLUDED_SOURCE_FILE_NAMES"))
    phase_filter = {"subs": subs, "excluded": excluded, "included": _xcode_setting_to_list(settings.get("INCLUDED_SOURCE_FILE_NAMES"))} if excluded else None
    files = _xcode_target_files(ctx, objects, target, file_paths, project_dir, path_maps, absolute_root_subs, platform, group_walk_cache = group_walk_cache, phase_filter = phase_filter)
    use_headermap = _xcode_resolve_vars(_xcode_scalar(settings.get("USE_HEADERMAP")), subs).upper()
    files["project_quote_headers"] = (path_maps.get("synced_project_headers") or []) if use_headermap not in ["NO", "0", "FALSE"] else []
    shell_scripts = _xcode_shell_script_phases(ctx, objects, target, subs, project_dir, target_name, output_name)
    files["resources"] = _unique(files["resources"] + [path for path in shell_scripts["resource_inputs"] if _xcode_phase_path_included(path, phase_filter)])
    files["structured_resources"] = _unique(files["structured_resources"] + [path for path in shell_scripts["structured_resource_inputs"] if _xcode_phase_path_included(path, phase_filter)])
    phase_resources = files.get("phase_resources") or {}
    absolute_resource_bundles = {}
    for file_kind in ["sources", "headers", "exported_headers", "private_visibility_headers", "resources", "structured_resources", "asset_catalogs", "intent_definitions"]:
        paths = files[file_kind]
        expanded = [_xcode_script_path(path, subs) if "$(" in path or "${" in path else path for path in paths]
        if file_kind not in ["resources", "structured_resources"] or not phase_resources:
            files[file_kind] = expanded
            continue
        resolved = []
        for path, expanded_path in zip(paths, expanded):
            if path in phase_resources:
                bundle = (_xcode_resolve_vars(path, absolute_root_subs) if "$(" in path or "${" in path else path).rstrip("/")
                if bundle.startswith("/") and bundle.endswith(".bundle") and "$(" not in bundle and "${" not in bundle:
                    if bundle not in absolute_resource_bundles:
                        source = host_path_canonicalize(bundle) if host_path_exists(bundle) else _xcode_normalize_path(bundle)
                        relative = _xcode_workspace_relative(source)
                        absolute_resource_bundles[bundle] = bundle if relative.startswith("/") or _basename(source) != _basename(bundle) else relative
                    resolved.append(absolute_resource_bundles[bundle])
                    continue
            resolved.append(expanded_path)
        files[file_kind] = resolved
    swift_version = _xcode_scalar(settings.get("SWIFT_VERSION"))
    data_models = _xcode_datamodel_sources(ctx, files["resources"], product_name, swift_version, output_name)
    intents = _xcode_intent_sources(ctx, files["intent_definitions"], output_name)
    string_symbols = _xcode_string_catalog_sources(ctx, files["resources"], files["sources"] if kind != "bundle" else [], settings, output_name)
    files["sources"] = _unique(files["sources"] + data_models["sources"] + intents["sources"] + string_symbols["sources"])
    files["generated"] = {path: True for path in shell_scripts["sources"] + data_models["sources"] + intents["sources"] + string_symbols["sources"]}
    direct_deps = _unique(_xcode_target_dependencies(objects, target, platform) + _xcode_framework_product_dependencies(objects, target, name_to_id, native_by_name, platform))
    is_test = kind == "test"
    dep_names = _xcode_transitive_deps(objects, direct_deps, name_to_id, native_by_name, platform) if is_test else direct_deps
    deps = [_xcode_dep_ref(name_to_id, name) for name in dep_names]
    deps = [dep for dep in deps if dep]

    if kind in ["application", "extension", "system_extension", "watch_app"]:
        attrs, product_name = _xcode_application_attrs(ctx, target, settings, subs, platform, files)
        spec_kind = "apple_application"
        if kind == "extension":
            attrs["application_extension"] = True
        if kind == "system_extension":
            attrs["system_extension"] = True
        # Xcode links only the Link Binary With Libraries phase. A framework
        # that the application merely copies stays a runtime dependency.
        linked_products = _xcode_framework_product_dependencies(objects, target, name_to_id, native_by_name, platform, ["PBXFrameworksBuildPhase"])
        unlinked_frameworks = [
            _xcode_dep_ref(name_to_id, name)
            for name in _xcode_framework_product_dependencies(objects, target, name_to_id, native_by_name, platform, ["PBXCopyFilesBuildPhase"])
            if name not in linked_products and _xcode_dep_ref(name_to_id, name)
        ]
        if unlinked_frameworks:
            attrs["_xcode_unlinked_frameworks"] = unlinked_frameworks
        if kind == "application" and platform == "macos":
            product_refs = _xcode_embedded_product_refs(objects, target, subs, platform, {"16": subs["SYSTEM_EXTENSIONS_FOLDER_PATH"]})
            system_extensions = [_xcode_dep_ref(name_to_id, name) for name, candidate in native_by_name.items() if candidate.get("productReference") in product_refs and candidate.get("productType") == "com.apple.product-type.system-extension"]
            if system_extensions:
                deps.extend(system_extensions)
                attrs["system_extensions"] = system_extensions
        if kind == "application" and platform == "ios":
            watch_targets = _xcode_watch_application_dependencies(ctx, objects, target, native_by_name, subs, project_settings["merged"], configuration, path_maps)
            watch_applications = [_xcode_dep_ref(name_to_id, name) for name in watch_targets]
            if watch_applications:
                deps.extend(watch_applications)
                attrs["watch_applications"] = watch_applications
        attrs.update(_xcode_generated_info_plist_attrs(settings, subs, platform, kind))
    elif kind == "framework":
        attrs, product_name = _xcode_library_attrs(ctx, target, settings, subs, platform, files)
        if product_type == "com.apple.product-type.framework" and not _xcode_framework_is_static(settings, product_type):
            attrs["product_name"] = product_name
            attrs["bundle_id"] = _xcode_bundle_id(settings, subs, product_name)
            install_header = _xcode_resolve_vars(_xcode_scalar(settings.get("SWIFT_INSTALL_OBJC_HEADER", "YES")), subs)
            if install_header.upper() == "NO":
                attrs["swift_objc_header_name"] = ""
            elif "SWIFT_OBJC_INTERFACE_HEADER_NAME" in settings or "SWIFT_MODULE_NAME" in settings or "PRODUCT_MODULE_NAME" in settings:
                header_subs = dict(subs)
                header_subs["PRODUCT_MODULE_NAME"] = _xcode_resolve_vars(_xcode_scalar(settings.get("PRODUCT_MODULE_NAME")), subs) or _apple_swift_module_name(product_name)
                header_subs[None] = subs[None] + ["PRODUCT_MODULE_NAME"]
                header_subs["SWIFT_MODULE_NAME"] = _xcode_resolve_vars(_xcode_scalar(settings.get("SWIFT_MODULE_NAME", "$(PRODUCT_MODULE_NAME)")), header_subs)
                header_subs[None].append("SWIFT_MODULE_NAME")
                header_name = _xcode_resolve_vars(_xcode_scalar(settings.get("SWIFT_OBJC_INTERFACE_HEADER_NAME", "$(SWIFT_MODULE_NAME)-Swift.h")), header_subs)
                attrs["swift_objc_header_name"] = "" if "$(" in header_name or "${" in header_name else header_name
            if files["resources"]:
                attrs["resources"] = files["resources"]
                attrs["structured_resources"] = files["structured_resources"]
            if files["asset_catalogs"]:
                attrs["asset_catalogs"] = files["asset_catalogs"]
            spec_kind = "apple_framework"
        else:
            spec_kind = "apple_library"
    elif kind == "library":
        attrs, product_name = _xcode_library_attrs(ctx, target, settings, subs, platform, files)
        spec_kind = "apple_library"
    elif kind == "test":
        attrs, product_name = _xcode_test_attrs(ctx, target, settings, subs, platform, files)
        test_host = _xcode_test_host_ref(objects, target, settings, name_to_id, subs)
        if test_host:
            host_ref = _xcode_dep_ref(name_to_id, test_host)
            deps.append(host_ref)
            attrs["_xcode_test_host"] = host_ref
        if product_type == "com.apple.product-type.bundle.ui-testing":
            attrs["ui_testing"] = True
        plan_settings = test_plan_settings.get(target_name) or {}
        if plan_settings.get("test_env"):
            attrs["test_env"] = plan_settings["test_env"]
        if plan_settings.get("test_arguments"):
            attrs["test_arguments"] = plan_settings["test_arguments"]
        if plan_settings.get("skipped_tests"):
            attrs["skipped_tests"] = plan_settings["skipped_tests"]
        spec_kind = "apple_test_bundle"
    elif kind == "bundle":
        product_name = _xcode_product_name(settings, target, subs)
        attrs = {
            "platform": platform,
            "bundle_name": product_name,
            "bundle_id": _xcode_bundle_id(settings, subs, product_name),
            "resources": files["resources"],
            "structured_resources": files["structured_resources"],
        }
        minimum_os = _xcode_minimum_os(settings, platform)
        if minimum_os:
            attrs["minimum_os"] = minimum_os
        if platform != "macos":
            attrs["sdk_variant"] = ctx["attr"].get("sdk_variant") or "simulator"
        developer_dir = ctx["attr"].get("xcode_developer_dir")
        if developer_dir:
            attrs["xcode_developer_dir"] = developer_dir
        spec_kind = "apple_resource_bundle"
    elif kind == "tool":
        attrs, product_name = _xcode_executable_attrs(ctx, target, settings, subs, platform, files)
        spec_kind = "apple_executable"
        if host_build:
            attrs["_xcode_host_build"] = True
            declarations = _xcode_setting_to_list(settings.get("SWIFT_IMPLEMENTS_MACROS_FOR_MODULE_NAMES"))
            macro_subs = dict(subs)
            for key, value in settings.items():
                if (type(value) in ["list", "tuple"] or (type(value) == "dict" and "list_tokens" in value)) and macro_subs.get(key) == _xcode_scalar(value):
                    macro_subs[key] = " ".join(_xcode_setting_to_list(value))
            modules = _unique(_xcode_clean_flags(_xcode_setting_to_list([_xcode_resolve_vars(value, macro_subs) for value in declarations])))
            if modules:
                attrs["_xcode_macro_modules"] = modules
    else:
        return None

    if attrs.get("resources"):
        attrs["_literal_resources"] = True
    if spec_kind not in ["apple_library", "apple_resource_bundle"]:
        runpaths = _xcode_runpath_flags(settings, subs, swift_list_settings)
        if runpaths:
            linkopts_key = "_local_linkopts" if spec_kind == "apple_framework" else "linkopts"
            attrs[linkopts_key] = _apple_unique_linkopts(runpaths + (attrs.get(linkopts_key) or []))
            response = attrs.get("_xcode_linker_response")
            if response:
                response["prefix"] = runpaths + response["prefix"]
    if spec_kind in ["apple_application", "apple_executable"]:
        attrs["_omit_default_runpath"] = True
    if spec_kind == "apple_framework" and (
        _xcode_scalar(settings.get("GENERATE_INTERMEDIATE_TEXT_BASED_STUBS")).upper() == "NO" or
        _xcode_scalar(settings.get("INLINE_PRIVATE_FRAMEWORKS")).upper() == "YES"
    ):
        attrs["_xcode_omit_link_stub"] = True
    modulemaps = {}
    header_candidates = {}
    framework_candidates = {}
    if kind != "bundle":
        _xcode_search_dirs(settings, subs, ["HEADER_SEARCH_PATHS", "USER_HEADER_SEARCH_PATHS"], candidates = header_candidates)
        _xcode_search_dirs(settings, subs, ["FRAMEWORK_SEARCH_PATHS"], candidates = framework_candidates)
        if any([not source.endswith(".swift") for source in files["sources"]]):
            attrs["_xcode_clang_warning_flags"] = _xcode_clang_warning_flags(settings, subs, swift_list_settings)
        swift_source_count = None
        if spec_kind in ["apple_application", "apple_framework", "apple_library"] and _apple_execution_os() == "macos":
            swift_source_count = len(_filter_swift_sources(files["sources"]))
            if swift_source_count:
                attrs["_xcode_batch_swift_framework"] = True
        swift_flags = _xcode_swift_flags(settings, subs, swift_list_settings, modulemaps) + _xcode_swift_language_flags(settings)
        compilation_flags = _xcode_swift_compilation_flags(settings, swift_source_count, swift_flags)
        modulemaps = {index + len(compilation_flags): path for index, path in modulemaps.items()}
        swift_flags = compilation_flags + swift_flags
        swift_flags.extend(_xcode_swift_warning_flags(settings, subs))
        if _apple_execution_os() == "macos" and _xcode_swift_debug_symbols(settings, subs):
            swift_flags.extend(["-Xfrontend", "-g"])
        if spec_kind == "apple_application" and _apple_execution_os() == "macos":
            attrs["_xcode_swift_debug_default"] = "dwarf" if _xcode_swift_debug_symbols(settings, subs) else "none"
        if swift_flags:
            attrs["swift_flags"] = swift_flags

    authored_modulemap = attrs.get("modulemap") or ""
    if authored_modulemap and not authored_modulemap.startswith("/") and project_dir:
        candidate = project_dir + "/" + authored_modulemap
        if host_file_exists(_xcode_abs(candidate)):
            attrs["modulemap"] = candidate
            authored_modulemap = candidate
    if authored_modulemap:
        modulemap_headers = _xcode_modulemap_headers(authored_modulemap, files["headers"])
        if modulemap_headers:
            attrs["modulemap_headers"] = modulemap_headers

    if _filter_swift_sources(shell_scripts["sources"]) and _apple_execution_os() == "macos":
        if spec_kind == "apple_test_bundle" or (spec_kind in ["apple_library", "apple_framework"] and _xcode_scalar(settings.get("ENABLE_TESTING_SEARCH_PATHS")).upper() == "YES"):
            attrs["_xcode_generated_test_imports"] = True
    prebuild_actions = shell_scripts["actions"] + data_models["actions"] + intents["actions"] + string_symbols["actions"]
    if prebuild_actions:
        attrs["prebuild_actions"] = prebuild_actions
    if shell_scripts["prepackage_actions"]:
        attrs["prepackage_actions"] = shell_scripts["prepackage_actions"]
    if shell_scripts["postbuild_actions"]:
        attrs["postbuild_actions"] = shell_scripts["postbuild_actions"]

    metal_sources = files.get("metal_sources") or []
    if metal_sources and spec_kind in ["apple_application", "apple_framework"]:
        attrs["metal_flags"] = _xcode_metal_flags(settings, subs)
        metal_header_dirs = []
        for header_dir in _xcode_search_dirs(settings, subs, ["MTL_HEADER_SEARCH_PATHS"]):
            header_dir = _xcode_workspace_input_path(header_dir)
            if header_dir and "*" not in header_dir and host_path_exists(_xcode_abs(header_dir)):
                metal_header_dirs.append(header_dir)
        if metal_header_dirs:
            attrs["metal_header_dirs"] = _unique(metal_header_dirs)
        library_name = _xcode_resolve_vars(_xcode_scalar(settings.get("METAL_LIBRARY_FILE_BASE")), subs)
        if library_name and library_name != "default":
            attrs["metal_library_name"] = library_name
    else:
        metal_sources = []

    if not files["sources"] and kind != "bundle":
        # Xcode can link a dynamic framework entirely from package objects.
        if spec_kind != "apple_framework" or not _xcode_target_spm_products(objects, target, {}, platform):
            return None
        attrs["_xcode_package_wrapper"] = True

    attrs = _xcode_lowered_attrs(ctx, attrs, spec_kind, absolute_resource_bundles = absolute_resource_bundles)

    # Apple compilation adds prebuild outputs itself. Only checkout sources
    # must exist when package expansion validates the graph.
    spec = {
        "name": sanitized,
        "kind": spec_kind,
        "deps": _unique(deps),
        "srcs": [_xcode_target_input_path(ctx, path) for path in files["sources"] + metal_sources if path not in files["generated"]],
        "attrs": attrs,
    }
    if shell_scripts["artifact_tools"]:
        spec["dependencies"] = {"artifact_tools": shell_scripts["artifact_tools"]}
    if product_type == "com.apple.product-type.bundle.unit-test" and platform == "ios" and attrs.get("sdk_variant") == "simulator" and not attrs.get("_xcode_test_host"):
        spec["_test_framework_embed_refs"] = _xcode_embedded_product_refs(objects, target, subs, platform, {"10": "", "16": subs["FRAMEWORKS_FOLDER_PATH"]})
    if kind == "framework":
        spec["_native_framework_product"] = product_name + ".framework"
    clang_modulemaps = attrs.pop("_xcode_clang_modulemaps", {})
    if modulemaps or clang_modulemaps or header_candidates or framework_candidates:
        spec["_build_products_framework_paths"] = {
            "swift_flags": modulemaps,
            "clang_flags": clang_modulemaps,
            "headers": header_candidates,
            "frameworks": framework_candidates,
        }
    if spec_kind == "apple_application":
        excluded_framework_refs = _xcode_framework_embed_header_exclusions(objects, target, platform, subs)
        if excluded_framework_refs:
            spec["_framework_embed_header_exclusions"] = excluded_framework_refs
    return spec

def _xcode_renamed_deps(deps, rename):
    return [("./" + rename[dep[2:]]) if dep.startswith("./") and dep[2:] in rename else dep for dep in deps]

def _xcode_dep_ref(name_to_id, name):
    target_name = name_to_id.get(name) or _xcode_sanitized_target_name(name)
    if not target_name:
        return ""
    return "./" + target_name

def _xcode_workspace_impl(ctx):
    return {}

# ---------------------------------------------------------------------------
# Public target kind + native integration
# ---------------------------------------------------------------------------

xcode_workspace = target_kind(
    docs = "Native Xcode project seed. Its resolver reads `project.pbxproj`, flattens `.xcconfig` includes and layered build settings, resolves file references including Xcode file-system synchronized groups, and lowers every native target into the existing Apple target kinds so Struo can compile and test the project directly.",
    attrs = [
        attr("project", "string", docs = "Package-relative path to the `.xcodeproj` or `.xcworkspace` directory, such as `App.xcodeproj`. Inferred when omitted from the single top-level `*.xcworkspace`, or else the single top-level `*.xcodeproj`.", configurable = False),
        attr("configuration", "string", docs = "Xcode build configuration whose settings drive target lowering. Defaults to `Debug`, with test bundles and the targets they reach built with their schemes' Test action configuration; when set, it applies to tests too.", configurable = False),
        attr("build_settings", "map<string,string>", default = "{}", docs = "Native command-line build-setting overrides applied after project, target, and xcconfig settings.", configurable = False),
        attr("bind", "map<string, map<string, map<string, string>>>", default = "{}", docs = "Binding point: shell script phases. Native target name, or `*` for every target with the phase, to shell phase name to environment variable to workspace-relative target ID, usually a system_dependency. Only the selected phases receive the target's artifact root as a build-host input. A target-specific entry adds to or overrides the `*` entry for the same phase.", configurable = False),
        attr("coverage_per_test", "bool", default = "false", docs = "Instrument reachable native products and measure each complete test bundle as an atomic LLVM coverage unit.", configurable = False),
        attr("sdk_variant", "string", default = "simulator", docs = "`simulator` or `device` SDK selection applied to lowered Apple targets on non-macOS platforms.", configurable = False),
        attr("xcode_developer_dir", "string", docs = "Optional `DEVELOPER_DIR` override folded into lowered Apple target cache keys.", configurable = False),
        attr("explicit_modules", "bool", default = "false", docs = "Discover and cache module dependencies for lowered Apple targets.", configurable = False),
        attr("dependency_check", "string", default = "off", docs = "Use error to reject undeclared source imports with explicit modules.", configurable = False, allowed_values = ["off", "error"]),
        attr("swift", "string", default = "swift", docs = "Swift executable used only to evaluate package manifests, never to select dependencies.", configurable = False),
        attr("dependency_trust_identity", "string", default = "anonymous-v1", docs = "Nonsecret verification-policy identity for Git metadata observations.", configurable = False),
        attr("dependency_refresh_identity", "string", default = "initial", docs = "Explicit generation selecting a retained Git metadata observation.", configurable = False),
        attr("dependency_cache_only", "bool", default = "false", docs = "Require retained Git observations and immutable source trees without network acquisition.", configurable = False),
        attr("binary_artifact_authorization_env", "string", docs = "Optional environment-variable name supplying an Authorization header while downloading private binary package artifacts. The variable value is never recorded in the graph or cache.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Package-relative text globs supplied to native integration resolution. Defaults to srcs when empty.", configurable = False),
        attr("_default_test_roots", "list<string>", default = "[]", docs = "Resolver-owned first-party test target names used by targetless test selection.", configurable = False),
    ],
    resolver = _xcode_workspace_resolver,
    deps = [dep("deps", ["apple_linkable", "apple_application", "apple_executable", "apple_test_bundle", "native_linkable", "xcode_workspace"], "Native Xcode targets and their settled package catalogs lowered into Apple build targets.")],
    providers = ["xcode_workspace"],
    verbs = [verb("build", [])],
    examples = [
        example(
            "xcode-workspace-native-project",
            name = "Xcode native integration seed",
            use_when = "Use this when an Xcode project should derive Apple application, framework, and test targets from project.pbxproj.",
            platforms = ["macos"],
        ),
        example(
            "xcode-generated-source-e2e",
            name = "Xcode generated Swift source",
            use_when = "Use this when an Xcode shell phase generates Swift source consumed by the same target.",
            path = "examples/xcode-generated-source-e2e",
            platforms = ["macos"],
        ),
        example(
            "xcode-workspace-new-format",
            name = "Xcode new-format (Xcode 27.2 project.xcproj)",
            use_when = "Use this when the project stores its manifest as the Xcode 27.2 JSON-based project.xcproj instead of the classic project.pbxproj.",
            platforms = ["macos"],
        ),
    ],
    impl = _xcode_workspace_impl,
)

xcode = native_project(
    target_kind = "xcode_workspace",
    name = "xcode",
    target_name = "xcode",
    docs = "Recognizes a native Xcode project from a checked-in `*.xcodeproj/project.pbxproj`.",
    markers = ["*.xcodeproj/project.pbxproj"],
    inputs = ["*.xcodeproj/**/*.xcscheme", "*.xcworkspace/contents.xcworkspacedata", "**/*.xcconfig", "**/Local Podspecs/*.podspec.json"],
    manifests = ["**/*.xcodeproj/project.pbxproj", "**/*.xcodeproj/project.xcproj", "**/*.xcscheme", "**/*.xctestplan", "**/*.xcworkspace/contents.xcworkspacedata", "**/Package.resolved", "**/Package.swift", "**/*.xcconfig", "**/*.xcdatamodeld/.xccurrentversion", "**/*.xcframework/Info.plist", "**/*.modulemap", "**/*.entitlements", "**/*.xcfilelist", "**/Local Podspecs/*.podspec.json", "**/*.swift"],
    export_manifest_filter = "xcode_export_manifest",
    export_filtered_manifests = ["**/*.swift"],
    exclude = _native_project_generated_dirs() + ["Pods", "Carthage", "DerivedData", "node_modules"],
    input_exclude = ["DerivedData", ".build", ".git"],
    export_roots = ["Tuist/.build/tuist-derived", "Tuist/.build/checkouts"],
    on_match = "all",
    max_depth = 16,
    requires_tools = ["xcrun"],
    owns_descendants = True,
)

# A workspace can sit above every project it groups. Owning its descendants
# keeps those projects, and unreferenced demo or tool projects, from becoming
# seeds of their own. The `project.xcworkspace` embedded in every `.xcodeproj`
# also matches, but the project's own seed owns that bundle.
xcode_workspace_file = native_project(
    target_kind = "xcode_workspace",
    name = "xcode_workspace_file",
    target_name = "xcode",
    docs = "Recognizes a native Xcode workspace from a checked-in `*.xcworkspace/contents.xcworkspacedata`, including one whose projects all live in subdirectories.",
    markers = ["*.xcworkspace/contents.xcworkspacedata"],
    inputs = ["*.xcodeproj/**/*.xcscheme", "**/*.xcconfig", "**/Local Podspecs/*.podspec.json"],
    manifests = ["**/*.xcodeproj/project.pbxproj", "**/*.xcodeproj/project.xcproj", "**/*.xcscheme", "**/*.xctestplan", "**/*.xcworkspace/contents.xcworkspacedata", "**/Package.resolved", "**/Package.swift", "**/*.xcconfig", "**/*.xcdatamodeld/.xccurrentversion", "**/*.xcframework/Info.plist", "**/*.modulemap", "**/*.entitlements", "**/*.xcfilelist", "**/Local Podspecs/*.podspec.json", "**/*.swift"],
    export_manifest_filter = "xcode_export_manifest",
    export_filtered_manifests = ["**/*.swift"],
    exclude = _native_project_generated_dirs() + ["Pods", "Carthage", "DerivedData", "node_modules"],
    input_exclude = ["DerivedData", ".build", ".git"],
    export_roots = ["Tuist/.build/tuist-derived", "Tuist/.build/checkouts"],
    on_match = "all",
    max_depth = 16,
    requires_tools = ["xcrun"],
    owns_descendants = True,
)

xcode_new_format = native_project(
    target_kind = "xcode_workspace",
    name = "xcode_new_format",
    target_name = "xcode",
    docs = "Recognizes a native Xcode project from the Xcode 27.2 JSON `*.xcodeproj/project.xcproj` manifest.",
    markers = ["*.xcodeproj/project.xcproj"],
    inputs = ["*.xcodeproj/**/*.xcscheme", "*.xcworkspace/contents.xcworkspacedata", "**/*.xcconfig", "**/Local Podspecs/*.podspec.json"],
    manifests = ["**/*.xcodeproj/project.pbxproj", "**/*.xcodeproj/project.xcproj", "**/*.xcscheme", "**/*.xctestplan", "**/*.xcworkspace/contents.xcworkspacedata", "**/Package.resolved", "**/Package.swift", "**/*.xcconfig", "**/*.xcdatamodeld/.xccurrentversion", "**/*.xcframework/Info.plist", "**/*.modulemap", "**/*.entitlements", "**/*.xcfilelist", "**/Local Podspecs/*.podspec.json", "**/*.swift"],
    export_manifest_filter = "xcode_export_manifest",
    export_filtered_manifests = ["**/*.swift"],
    exclude = _native_project_generated_dirs() + ["Pods", "Carthage", "DerivedData", "node_modules"],
    input_exclude = ["DerivedData", ".build", ".git"],
    export_roots = ["Tuist/.build/tuist-derived", "Tuist/.build/checkouts"],
    on_match = "all",
    max_depth = 16,
    requires_tools = ["xcrun"],
    owns_descendants = True,
)

# The Xcode toolchain family. A record describes one Xcode installation:
# `contents` is the application's Contents directory and `developer_dir` its
# `Developer` directory, and the record holds the version and build. Each SDK
# platform the instance lists is a component whose root is the platform
# directory inside that same `developer_dir`, and its record holds the SDK
# settings build settings derive from. Every path in a record is relative to
# one of these roots.
_XCODE_FACTS_PLATFORMS = {
    "appletvos": "AppleTVOS",
    "appletvsimulator": "AppleTVSimulator",
    "driverkit": "DriverKit",
    "iphoneos": "iPhoneOS",
    "iphonesimulator": "iPhoneSimulator",
    "macosx": "MacOSX",
    "watchos": "WatchOS",
    "watchsimulator": "WatchSimulator",
    "xros": "XROS",
    "xrsimulator": "XRSimulator",
}

_XCODE_FACTS_SDK_SETTINGS = [
    "CanonicalName",
    "DefaultDeploymentTarget",
    "DisplayName",
    "IsBaseSDK",
    "MaximumDeploymentTarget",
    "PropertyConditionFallbackNames",
    "Version",
]

def _xcode_facts_sdk(component):
    return "Developer/SDKs/" + _XCODE_FACTS_PLATFORMS[component] + ".sdk"

def _xcode_facts_component(component):
    sdk = _xcode_facts_sdk(component)
    return {
        "roots": {component: {"within": "developer_dir", "path": "Platforms/" + _XCODE_FACTS_PLATFORMS[component] + ".platform"}},
        "evidence": {component: [
            {"kind": "file", "path": "Info.plist"},
            {"kind": "file", "path": "version.plist"},
            {"kind": "tree", "path": sdk},
            {"kind": "tree", "path": "Developer/Library"},
            {"kind": "tree", "path": "Developer/usr"},
        ]},
        "read": {component: [
            sdk + "/SDKSettings.json",
            sdk + "/System/Library/CoreServices/SystemVersion.plist",
        ]},
    }

def _xcode_facts_version(files):
    text = files.get("version.plist")
    if not text:
        return None
    info = plist_decode(text)
    if info.get("ProjectName") != "IDEApplication" or not info.get("CFBundleShortVersionString"):
        return None
    return {"version": info["CFBundleShortVersionString"], "build": info.get("ProductBuildVersion") or ""}

def _xcode_facts_accepts(selector, candidates):
    found = []
    for index, candidate in enumerate(candidates["contents"]):
        version = _xcode_facts_version(candidate["files"])
        if version == None:
            continue
        if version["version"] == selector.get("version") and selector.get("build", version["build"]) == version["build"]:
            return {"contents": index}
        found.append("%s (%s)" % (version["version"], version["build"]))
    listed = ", ".join(sorted(found)) if found else "no Xcode"
    if not selector.get("version"):
        return "select the Xcode with `select = { version = ..., build = ... }`; installed: " + listed
    return "installed: " + listed

# A Swift interface the default toolchain builds and ships itself, whose
# header names the compiler that built it, as `swiftc --version` does.
_XCODE_FACTS_SWIFT_INTERFACE = "Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/macosx/Cxx.swiftmodule/arm64-apple-macos.swiftinterface"

def _xcode_facts_swift_version(files):
    for line in (files.get(_XCODE_FACTS_SWIFT_INTERFACE) or "").split("\n")[:5]:
        if "Apple Swift version " in line:
            return line.split("Apple Swift version ")[1].split(" ")[0]
    fail("the default toolchain has no readable `%s`, which names its Swift version" % _XCODE_FACTS_SWIFT_INTERFACE)

def _xcode_facts_producer(selector, installation):
    files = installation["files"]
    version = _xcode_facts_version(files["contents"])
    components = {}
    for component in installation["components"]:
        sdk = _xcode_facts_sdk(component)
        read = files[component]
        if sdk + "/SDKSettings.json" not in read:
            fail("the %s SDK of Xcode %s has no readable SDKSettings.json" % (component, version["version"]))
        raw = json_decode(read[sdk + "/SDKSettings.json"])
        settings = {key: raw[key] for key in _XCODE_FACTS_SDK_SETTINGS if key in raw}
        platform = ""
        for character in (raw.get("CanonicalName") or "").elems():
            if character.isdigit() or character == ".":
                break
            platform += character
        supported = (raw.get("SupportedTargets") or {}).get(platform)
        if supported != None:
            settings["SupportedTargets"] = {platform: supported}
        system = read.get(sdk + "/System/Library/CoreServices/SystemVersion.plist")
        components[component] = {
            "sdk": sdk,
            "settings": settings,
            "build": (plist_decode(system).get("ProductBuildVersion") or "") if system else "",
        }
    return {
        "record": {
            "version": version["version"],
            "build": version["build"],
            "default_toolchain": "Toolchains/XcodeDefault.xctoolchain",
            "swift_version": _xcode_facts_swift_version(files["developer_dir"]),
        },
        "components": components,
    }

xcode_toolchain = toolchain_family(
    name = "xcode",
    schema = "struo.xcode.facts.v1",
    docs = "One Xcode installation, selected by `version` and optionally `build`. Components are SDK platforms such as iphoneos, iphonesimulator and macosx.",
    roots = {
        "contents": {"candidates": ["/Applications/*.app/Contents"]},
        "developer_dir": {"within": "contents", "path": "Developer"},
    },
    evidence = {
        "contents": [
            {"kind": "file", "path": "version.plist"},
            {"kind": "tree", "path": "SharedFrameworks"},
        ],
        "developer_dir": [
            {"kind": "tree", "path": "usr/bin"},
            {"kind": "tree", "path": "usr/lib"},
            {"kind": "tree", "path": "Toolchains/XcodeDefault.xctoolchain/usr/bin"},
            {"kind": "tree", "path": "Toolchains/XcodeDefault.xctoolchain/usr/lib"},
        ],
    },
    read = {"contents": ["version.plist"], "developer_dir": [_XCODE_FACTS_SWIFT_INTERFACE]},
    components = {component: _xcode_facts_component(component) for component in _XCODE_FACTS_PLATFORMS},
    default_components = ["iphoneos", "iphonesimulator", "macosx"],
    action_env = {"DEVELOPER_DIR": [{"root": "developer_dir"}], "TOOLCHAINS": None},
    accepts = _xcode_facts_accepts,
    producer = _xcode_facts_producer,
)
