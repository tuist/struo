def _cargo_layout_target(package, value, kind, path, name):
    macro = kind == "lib" and value.get("proc-macro", value.get("proc_macro", False))
    return {
        "name": value.get("name", name),
        "src_path": _cargo_manifest_path(_parent_dir(package["manifest_path"]), value.get("path", path)),
        "kind": ["proc-macro" if macro else kind],
        "crate_types": ["proc-macro"] if macro else value.get("crate-type", ["lib" if kind == "lib" else "bin"]),
        "edition": value.get("edition", package["edition"]),
        "test": value.get("test", kind in ["lib", "bin", "test"]),
        "doctest": value.get("doctest", kind == "lib"),
        "harness": value.get("harness", True),
        "required-features": value.get("required-features", []),
    }

def _cargo_layout_path_key(root, path):
    return "/".join([part for part in _cargo_manifest_path(root, path).split("/") if part not in ["", "."]])

def _cargo_manifest_targets(package, document, files):
    files = {path: True for path in files}
    root = _parent_dir(package["manifest_path"])
    targets = []
    library = document.get("lib")
    if library != None or (document.get("package", {}).get("autolib", True) and "src/lib.rs" in files):
        targets.append(_cargo_layout_target(package, library or {}, "lib", "src/lib.rs", package["name"].replace("-", "_")))
    for kind, directory, automatic in [("bin", "src/bin", "autobins"), ("test", "tests", "autotests"), ("example", "examples", "autoexamples"), ("bench", "benches", "autobenches")]:
        declared = document.get(kind) or []
        inferred = {}
        if kind == "bin" and "src/main.rs" in files:
            inferred[package["name"]] = "src/main.rs"
        prefix = directory + "/"
        for path in sorted(files):
            if not path.startswith(prefix):
                continue
            rest = path[len(prefix):]
            if "/" not in rest and rest.endswith(".rs"):
                inferred[rest.removesuffix(".rs")] = path
            elif rest.count("/") == 1 and rest.endswith("/main.rs"):
                inferred[rest.removesuffix("/main.rs")] = path
        claimed = {}
        claimed_paths = {}
        for value in declared:
            name = value.get("name")
            if not name:
                fail("Cargo " + kind + " target requires a name")
            path = value.get("path", inferred.get(name))
            if path == None:
                fail("Cargo " + kind + " target `" + name + "` has no source path")
            targets.append(_cargo_layout_target(package, value, kind, path, name))
            claimed[name] = True
            claimed_paths[_cargo_layout_path_key(root, path)] = True
        auto = document.get("package", {}).get(automatic, package["edition"] != "2015" or not declared)
        if auto:
            for name in sorted(inferred):
                if name not in claimed and _cargo_layout_path_key(root, inferred[name]) not in claimed_paths:
                    targets.append(_cargo_layout_target(package, {}, kind, inferred[name], name))
    build = document.get("package", {}).get("build")
    if build != False and (type(build) == "string" or "build.rs" in files):
        targets.append(_cargo_layout_target(package, {"test": False}, "custom-build", build if type(build) == "string" else "build.rs", "build-script-build"))
    return targets
