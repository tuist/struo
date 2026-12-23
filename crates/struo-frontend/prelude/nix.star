def _nix_sha256_hex(hash):
    alphabet = "0123456789abcdfghijklmnpqrsvwxyz"
    hex_chars = "0123456789abcdef"
    if not hash.startswith("sha256:") or len(hash) != 59:
        return None
    acc = 0
    scale = 1
    bytes = []
    # Nix base32 prints the most significant groups of a little-endian digest first.
    for i in range(len(hash) - 1, 6, -1):
        digit = alphabet.find(hash[i])
        if digit < 0:
            return None
        acc += digit * scale
        scale *= 32
        if scale >= 256:
            byte = acc % 256
            bytes.append(hex_chars[byte // 16] + hex_chars[byte % 16])
            acc //= 256
            scale //= 256
    return "".join(bytes) if acc == 0 else None

def _nix_store_path(path):
    prefix = "/nix/store/"
    leaf = path.removeprefix(prefix)
    return path.startswith(prefix) and len(leaf) > 33 and leaf[32] == "-" and all([c in "0123456789abcdfghijklmnpqrsvwxyz" for c in leaf[:32].elems()]) and all([c in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+-._?=" for c in leaf[33:].elems()])

def _nix_realize(ctx, source, root, closure = False):
    attrs = ctx["attr"]
    derivation = attrs["derivation"]
    output = attrs.get("store_output") or ""
    system = attrs.get("system") or ""
    if not _nix_store_path(derivation) or not derivation.endswith(".drv") or (root != None and not _nix_store_path(output)):
        _diagnostic_fail("nix_derivation_paths", "derivation", "A source build needs exact Nix store paths for the derivation and its output.", "Set derivation to the .drv path and store_output to one of its outputs.")
    execution = execution_context() or {}
    worker = (execution.get("properties") or {}).get("nix")
    environment = execution.get("environment")
    version = worker.get("schema_version") if type(worker) == "dict" else None
    if (execution.get("executor") or execution.get("provider")) in [None, "local"] or not environment or version not in ([2] if closure else [1, 2]) or worker.get("environment") != environment or not system or worker.get("system") != system:
        _diagnostic_fail("nix_executor_required", "system", "This Nix derivation requires a remote Nix worker for `" + system + "`.", "Select a pinned executor and configure infrastructure.execution.properties.nix with schema_version = " + ("2" if closure else "1 or 2") + ", its environment, and the matching Nix system.")
    realizer = worker.get("realizer") or ""
    if type(realizer) != "string" or not realizer.startswith("/") or ".." in realizer.split("/"):
        _diagnostic_fail("nix_executor_realizer", "system", "The Nix worker must declare an absolute realizer executable path.", "Install the Struo Nix realizer in the pinned worker environment and set its path in infrastructure.execution.properties.nix.realizer.")
    archive = declare_output("realized.nar.xz" if root != None else "realized.export")
    prerequisites = [provider["store_export"] for provider in ctx["deps"]] if closure else []
    args = (["--portable" if root != None else "--export"] + prerequisites) if closure else []
    run_action(
        argv = [realizer, source, derivation, output, system] + args,
        env = {"PATH": "/usr/local/bin:/usr/bin:/bin"},
        inputs = [source] + prerequisites,
        outputs = [archive],
        stdout = archive,
        toolchain_identity = "struo.nix-realizer.v" + str(version) + ":" + environment,
        display_name = "Build system dependency " + ctx["label"]["name"],
        intermediate = root != None,
    )
    if root != None:
        extract_archive(source = archive, destination = root, format = "nar.xz")
    return archive

# Versioned names keep existing manifests pinned across Struo upgrades. Each
# pin is the cache URL and the hash of the uncompressed archive.
_SYSTEM_PACKAGES = {
    "musl-1.2.5-x86_64-linux": {
        "url": "nar/0l8wqb5z0a4vklspr0dsmizsxklhxbr5imgx1hps1czsgbglxnkg.nar.xz",
        "sha256": "05m3wlzl3gmkm438wya81x86p1hzyz5cjqw89xb12h7pwfgffgcy",
    },
    "publicsuffix-list-2024-10-25": {
        "url": "nar/0y3r7586r35jr6ddymgvcxpkqh8wsd7ac3d1i95j74qb2w7q4xbg.nar.xz",
        "sha256": "0i3xzcn0xq1xlp7jqdri96d8br163jpb4zvvdb50lbca1ggvnadx",
    },
}

def _system_dependency_impl(ctx):
    package = ctx["attr"].get("package")
    if package != None and package not in _SYSTEM_PACKAGES and package not in _RUST_PACKAGES:
        _diagnostic_fail("system_dependency_unknown", "package", "Unknown system dependency `" + package + "`.", "Set attrs.package to one of: " + ", ".join(_SYSTEM_PACKAGES.keys() + _RUST_PACKAGES))
    if package and (ctx["srcs"] or ctx["attr"].get("derivation")):
        _diagnostic_fail("system_dependency_conflict", "package", "A named package already pins the download.", "Remove srcs and derivation, or remove attrs.package to use a custom input.")
    if package in _RUST_PACKAGES:
        caches = ctx["attr"].get("binary_caches") or ["https://cache.nixos.org"]
        archives = {}
        for name, pin in _rust_distribution(package).items():
            archives[name] = declare_output(name)
            download(
                urls = [cache.rstrip("/") + "/nar/" + pin + ".nar.xz" for cache in caches],
                integrity = {"sha256": _nix_sha256_hex("sha256:" + pin)},
                destination = archives[name],
                display_name = "Restore " + name[33:],
            )
        return {"label_id": ctx["label"]["id"], "archives": archives, "default_output": archives.values()[0]}
    sources = glob(ctx["srcs"])
    if ctx["attr"].get("derivation"):
        if len(sources) != 1 or ctx["attr"].get("binary_caches"):
            _diagnostic_fail("nix_derivation_input", "srcs", "A Nix source build needs one frozen store export and cannot specify binary cache mirrors.", "Point srcs to a nix-store --export bundle containing the .drv and its realized build inputs.")
        root = declare_output("root")
        _nix_realize(ctx, sources[0], root)
        return {"label_id": ctx["label"]["id"], "artifact_root": root, "default_output": root}
    if ctx["attr"].get("store_output") or ctx["attr"].get("system"):
        _diagnostic_fail("nix_derivation_required", "derivation", "store_output and system only apply to a source build.", "Set derivation to the exact .drv path, or remove source-build attributes to import a .narinfo.")
    if not package and len(sources) != 1:
        _diagnostic_fail("system_dependency_required", "package", "Select a system dependency.", "Set attrs.package to one of: " + ", ".join(_SYSTEM_PACKAGES.keys()) + ", or provide a custom pin in srcs.")
    pin = _SYSTEM_PACKAGES[package] if package else _nix_custom_pin(sources[0])
    caches = ctx["attr"].get("binary_caches") or ["https://cache.nixos.org"]
    root = declare_output("root")
    download(
        urls = [cache.rstrip("/") + "/" + pin["url"] for cache in caches],
        integrity = {"sha256": _nix_sha256_hex("sha256:" + pin["sha256"])},
        extract = "nar",
        destination = root,
        display_name = "Restore system dependency " + ctx["label"]["name"],
    )
    return {"label_id": ctx["label"]["id"], "artifact_root": root, "default_output": root}

def _nix_custom_pin(source):
    info = {}
    for line in host_file_read(workspace_root() + "/" + source).split("\n"):
        if ":" in line:
            key, value = line.split(":", 1)
            if key in ["References", "Compression", "URL", "NarHash"]:
                if key in info:
                    _diagnostic_fail("nix_narinfo_duplicate", "srcs", "The .narinfo repeats " + key + ".", "Use an unmodified export from the binary cache.")
                info[key] = value.strip()
    # Caches leave the field out when there is nothing to reference.
    if info.get("References", ""):
        _diagnostic_fail("nix_store_references_unsupported", "srcs", "This package needs other Nix packages, so it can't run outside the Nix store.", "Use a package with no references, such as a static tool.")
    hash = info.get("NarHash", "")
    url = info.get("URL", "")
    if not _nix_sha256_hex(hash) or not url or url.startswith("/") or ":" in url or ".." in url.split("/") or info.get("Compression") not in ["xz", "zstd", "none"]:
        _diagnostic_fail("nix_narinfo_unsupported", "srcs", "The .narinfo needs a base32 SHA-256 NarHash, a relative URL, and xz, zstd or no compression.", "Use an unmodified export from the binary cache.")
    return {"url": url, "sha256": hash[7:]}

system_dependency = target_kind(
    docs = "Provides a pinned system tool or library to the targets that depend on it. Select a package by name or supply a custom input.",
    attrs = [
        attr("package", "string", docs = "Versioned package name, or rust to follow rust-toolchain.toml. Omit srcs for a named package.", configurable = False, allowed_values = _SYSTEM_PACKAGES.keys() + _RUST_PACKAGES),
        attr("binary_caches", "list<string>", docs = "Ordered binary cache URLs; defaults to https://cache.nixos.org in import mode.", configurable = False),
        attr("derivation", "string", docs = "Exact .drv store path in a frozen store export. Setting this selects remote source realization instead of binary-cache import.", configurable = False),
        attr("store_output", "string", docs = "Exact store path of the reference-free output to publish from a source realization.", configurable = False),
        attr("system", "string", docs = "Nix platform for source realization, such as x86_64-linux. Must match the selected worker's Nix platform.", configurable = False),
    ],
    providers = ["artifact"],
    verbs = [verb("build", ["default", "artifact"])],
    examples = [example("system-dependency-minimal", name = "Restore a system library", use_when = "Use a pinned library without installing it globally.")],
    impl = _system_dependency_impl,
)

def _nix_closure_lock_error(message):
    _diagnostic_fail("nix_closure_lock", "srcs", message, "Regenerate the frozen Nix derivation graph and seed export together.")

def _nix_closure_name(owner, drv):
    return "nix-" + content_sha256(owner + "\n" + drv)

def _nix_closure_resolver(ctx):
    files = ctx["files"]
    if len(files) != 1:
        _nix_closure_lock_error("Select one frozen Nix graph JSON file in srcs.")
    lock = json_decode(files.values()[0])
    if type(lock) != "dict" or lock.get("version") != 1 or type(lock.get("derivations")) != "dict":
        _nix_closure_lock_error("Expected a version 1 Nix graph with a derivations map.")
    graph = lock["derivations"]
    root = ctx["attr"]["derivation"]
    owner = ctx["label"]["id"]
    system = ctx["attr"]["system"]
    seed = ctx["attr"]["seed_export"]
    if not seed or any([part in ["", ".", ".."] for part in seed.split("/")]) or any([c in seed for c in ["*", "?", "[", "]", "\\", ":"]]):
        _diagnostic_fail("nix_seed_export", "seed_export", "Expected a literal package-relative seed export path.", "Set seed_export to the path of seed.export relative to the declaring struo.star.")
    queue = [root]
    seen = {root: True}
    targets = []
    roots = []
    if len(graph) > 4096:
        _nix_closure_lock_error("A Nix graph may contain at most 4096 derivations.")
    for index in range(len(graph) + 1):
        if index == len(queue):
            break
        drv = queue[index]
        entry = graph.get(drv)
        if not _nix_store_path(drv) or not drv.endswith(".drv") or type(entry) != "dict" or type(entry.get("inputs")) != "list" or entry.get("system") != system:
            _nix_closure_lock_error("Missing or incompatible derivation `" + drv + "` for " + system + ".")
        deps = {}
        for prerequisite in entry["inputs"]:
            if type(prerequisite) != "string" or not _nix_store_path(prerequisite) or not prerequisite.endswith(".drv") or prerequisite == root:
                _nix_closure_lock_error("Invalid prerequisite for `" + drv + "`.")
            deps["./" + _nix_closure_name(owner, prerequisite)] = True
            if prerequisite not in seen:
                seen[prerequisite] = True
                queue.append(prerequisite)
        if drv == root:
            roots = sorted(deps.keys())
        else:
            targets.append({
                "name": _nix_closure_name(owner, drv),
                "kind": "nix_store_derivation",
                "visibility": ["private"],
                "deps": sorted(deps.keys()),
                "srcs": [seed],
                "attrs": {"derivation": drv, "system": system},
            })
    return {"targets": targets, "roots": roots, "owner_srcs": [seed]}

def _nix_closure_build(ctx, portable):
    sources = glob([ctx["attr"]["seed_export"]] if portable else ctx["srcs"])
    if len(sources) != 1:
        _diagnostic_fail("nix_derivation_input", "seed_export" if portable else "srcs", "A Nix closure needs one frozen seed export.", "Supply the seed.export generated alongside the derivation graph.")
    root = declare_output("root") if portable else None
    archive = _nix_realize(ctx, sources[0], root, closure = True)
    if portable:
        return {"label_id": ctx["label"]["id"], "artifact_root": root, "default_output": root}
    return {"store_export": archive, "default_output": archive}

def _nix_closure_impl(ctx):
    return _nix_closure_build(ctx, True)

def _nix_store_derivation_impl(ctx):
    return _nix_closure_build(ctx, False)

_NIX_DERIVATION_ATTRS = [
    attr("derivation", "string", docs = "Exact .drv path in the frozen Nix store.", required = True, configurable = False),
    attr("system", "string", docs = "Nix system of the derivations and the remote worker.", required = True, configurable = False),
]

nix_closure = target_kind(
    docs = "Builds a relocatable package from a frozen Nix graph, scheduling each missing derivation separately.",
    attrs = _NIX_DERIVATION_ATTRS + [
        attr("store_output", "string", docs = "Exact store path of the relocatable output to publish.", required = True, configurable = False),
        attr("seed_export", "string", docs = "Package-relative frozen Nix store export paired with the graph selected in srcs.", required = True, configurable = False),
    ],
    deps = [dep("deps", ["nix_store_export"])],
    providers = ["artifact"],
    verbs = [verb("build", ["default", "artifact"])],
    examples = [example("nix-closure-frozen-graph", name = "Build a frozen Nix graph remotely", use_when = "Build a package whose outputs are missing from binary caches on a remote Nix worker.")],
    resolver = _nix_closure_resolver,
    impl = _nix_closure_impl,
)

nix_store_derivation = target_kind(
    docs = "Resolver-owned Nix derivation that passes its realized store output closure to dependent derivations.",
    attrs = _NIX_DERIVATION_ATTRS,
    deps = [dep("deps", ["nix_store_export"])],
    providers = ["nix_store_export"],
    verbs = [verb("build", ["default"])],
    examples = [example("nix-closure-frozen-graph", name = "Build a frozen Nix graph remotely", use_when = "See the per-derivation targets a nix_closure resolver generates.")],
    impl = _nix_store_derivation_impl,
)
