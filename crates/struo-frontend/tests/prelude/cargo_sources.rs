use super::*;

#[test]
fn cargo_legacy_lockfile_preserves_registry_checksums() {
    let workspace = bound_cargo_example();
    let lock_path = workspace.path().join("Cargo.lock");
    std::fs::write(
        &lock_path,
        r#"[[package]]
name = "hello"
version = "0.0.0"
dependencies = ["itoa 1.0.14 (registry+https://github.com/rust-lang/crates.io-index)"]

[[package]]
name = "itoa"
version = "1.0.14"
source = "registry+https://github.com/rust-lang/crates.io-index"

[metadata]
"checksum itoa 1.0.14 (registry+https://github.com/rust-lang/crates.io-index)" = "d75a2a4b1b190afb6f5425f10f6a8f959d2ea0b9c2b1d79553551850539e4674"
"#,
    )
    .unwrap();
    bind_cargo_example_snapshot(workspace.path());
    let lock_bytes = std::fs::read(&lock_path).unwrap();

    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    assert_eq!(std::fs::read(&lock_path).unwrap(), lock_bytes);
    for target in &graph {
        assert!(target.diagnostics.is_empty(), "{:?}", target.diagnostics);
    }
    let dependency = graph
        .iter()
        .find(|target| target.label.id == "itoa-1.0.14")
        .unwrap();
    assert_eq!(
        dependency.attrs.get("checksum"),
        Some(&struo_frontend::AttrValue::String(
            "d75a2a4b1b190afb6f5425f10f6a8f959d2ea0b9c2b1d79553551850539e4674".to_string()
        ))
    );
    let struo_frontend::AttrValue::Map(inventory) = &dependency.attrs["_dependency_inventory"]
    else {
        panic!("missing package inventory")
    };
    assert_eq!(inventory["name"].as_str(), Some("itoa"));
    assert_eq!(inventory["version"].as_str(), Some("1.0.14"));
    assert!(!inventory.contains_key("osv_ecosystem"));
}

#[test]
fn cargo_dependency_inventory_preserves_provenance_without_exposing_locators() {
    let fixture = r#"
def resolve(source, manifest, resolver = "cargo", configuration = ""):
    ctx = {"label": {"package": "", "name": resolver, "id": resolver}, "attrs": {}, "files": {".cargo/config.toml": configuration}}
    package = {"id": "dependency", "name": "same", "version": "1.2.3", "source": source,
        "checksum": "a" * 64, "manifest_path": manifest,
        "license": None if manifest == "/local/two/Cargo.toml" else "MIT AND Apache-2.0" if source and "private.example" in source else "MIT OR Apache-2.0",
        "license_file": "LICENSE",
        "targets": [{"name": "same", "kind": ["lib"], "crate_types": ["lib"], "src_path": manifest.removesuffix("Cargo.toml") + "src/lib.rs", "edition": "2021"}]}
    metadata = {"workspace_members": ["root"], "packages": [package], "resolve": {"nodes": [{"id": "dependency", "features": [], "deps": []}]}}
    return _cargo_metadata_resolution(ctx, metadata, None, True)["specs"][0]["attrs"]["_dependency_inventory"]
records = [resolve(source, path) for source, path in [
    ("registry+https://github.com/rust-lang/crates.io-index", "/cache/same/Cargo.toml"),
    ("sparse+https://index.crates.io/", "/cache/same/Cargo.toml"),
    ("sparse+https://user:secret@private.example/index?token=secret", "/cache/same/Cargo.toml"),
    ("sparse+https://private.example/index?token=different", "/cache/same/Cargo.toml"),
    ("git+https://user:secret@example.com/repo?branch=main#" + "b" * 40, "/cache/same/Cargo.toml"),
    (None, "/local/one/Cargo.toml"), (None, "/local/two/Cargo.toml"),
]]
records += [resolve("registry+https://github.com/rust-lang/crates.io-index", "/cache/same/Cargo.toml", resolver, configuration) for resolver, configuration in [
    ("one", '[source.crates-io]\nreplace-with = "mirror"\n[source.mirror]\nregistry = "sparse+https://private.example/index/"\n'),
    ("two", '[source.unused]\nregistry = "sparse+https://unused.example/"\n[source.crates-io]\nreplace-with = "alias"\n[source.alias]\nregistry = "sparse+https://user:secret@private.example/index/?token=secret"\n'),
    ("cycle", '[source.crates-io]\nreplace-with = "crates-io"\n'),
]]
records += [resolve("registry+https://github.com/rust-lang/crates.io-index", "/cache/same/Cargo.toml", kind,
    '[source.crates-io]\nreplace-with = "local"\n[source.local]\n' + kind + ' = "' + path + '"\n')
    for kind, path in [(kind, path) for kind in ["directory", "local-registry"] for path in ["vendor#one", "vendor#two", "vendor?one", "vendor?two"]]]
result = json_encode(records)
"#;
    let records =
        eval_prelude_source_to_repr(format!("{}\n{fixture}", all_prelude_source())).unwrap();
    assert!(!records.contains("secret"));
    assert!(!records.contains("example.com"));
    let records: Vec<serde_json::Value> = serde_json::from_str(&records).unwrap();
    assert_eq!(records[0]["source_id"], records[1]["source_id"]);
    assert_eq!(records[0]["osv_ecosystem"], "crates.io");
    assert_eq!(records[0]["license_declaration"], "MIT OR Apache-2.0");
    assert_eq!(records[2]["license_declaration"], "MIT AND Apache-2.0");
    assert_eq!(records[5]["license_declaration"], "MIT OR Apache-2.0");
    assert_eq!(
        records[5]["license_provenance"],
        "Cargo.toml#package.license"
    );
    assert!(records[6].get("license_declaration").is_none());
    assert_eq!(records[2]["source_id"], records[3]["source_id"]);
    assert_ne!(records[0]["source_id"], records[2]["source_id"]);
    assert_eq!(records[4]["revision"], "b".repeat(40));
    assert_ne!(records[5]["source_id"], records[6]["source_id"]);
    assert_eq!(records[7]["source_id"], records[8]["source_id"]);
    assert_ne!(records[7]["source_id"], records[0]["source_id"]);
    assert_ne!(records[7]["resolver_id"], records[8]["resolver_id"]);
    assert_eq!(records[9]["source_id"], "");
    for pair in records[10..].as_chunks::<2>().0 {
        assert_ne!(pair[0]["source_id"], pair[1]["source_id"]);
    }
    assert!(records[2..]
        .iter()
        .all(|record| record.get("osv_ecosystem").is_none()));
}

#[test]
fn cargo_dependency_inventory_bound_snapshots_preserve_source_replacements() {
    let workspace = bound_cargo_example();
    let mut identities = Vec::new();
    for replacement in [
        "directory = \"third_party/rust/vendor\"",
        "registry = \"sparse+https://user:secret@private.example/index?token=secret\"",
    ] {
        std::fs::write(workspace.path().join(".cargo/config.toml"), format!(
            "[source.crates-io]\nreplace-with = \"replacement\"\n[source.replacement]\n{replacement}\n"
        )).unwrap();
        bind_cargo_example_snapshot(workspace.path());
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        assert!(graph.iter().all(|target| target.diagnostics.is_empty()));
        let dependency = graph
            .iter()
            .find(|target| target.label.id == "itoa-1.0.14")
            .unwrap();
        let struo_frontend::AttrValue::Map(inventory) = &dependency.attrs["_dependency_inventory"]
        else {
            panic!("missing inventory")
        };
        assert!(!inventory.contains_key("osv_ecosystem"));
        assert!(!format!("{inventory:?}").contains("secret"));
        identities.push(inventory["source_id"].clone());
    }
    assert_ne!(identities[0], identities[1]);

    let original = identities[1].clone();
    std::fs::write(workspace.path().join(".cargo/config.toml"),
        "[source.crates-io]\nreplace-with = \"renamed\"\n[source.renamed]\nregistry = \"sparse+https://private.example/index?token=changed\"\n[source.unused]\nregistry = \"sparse+https://unused.example/\"\n"
    ).unwrap();
    bind_cargo_example_snapshot(workspace.path());
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let dependency = graph
        .iter()
        .find(|target| target.label.id == "itoa-1.0.14")
        .unwrap();
    let struo_frontend::AttrValue::Map(inventory) = &dependency.attrs["_dependency_inventory"]
    else {
        panic!("missing inventory")
    };
    assert_eq!(inventory["source_id"], original);
}

pub(super) fn bound_cargo_example() -> TempDir {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("prelude/examples/rust-binary-with-crate");
    let workspace = TempDir::new().unwrap();
    for entry in walkdir::WalkDir::new(&source) {
        let entry = entry.unwrap();
        let destination = workspace
            .path()
            .join(entry.path().strip_prefix(&source).unwrap());
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(destination).unwrap();
        } else {
            std::fs::copy(entry.path(), destination).unwrap();
        }
    }
    let manifest = workspace.path().join("struo.star");
    std::fs::write(
        &manifest,
        std::fs::read_to_string(&manifest).unwrap().replace(
            "lockfile = \"Cargo.lock\"",
            "lockfile = \"Cargo.lock\",\n    metadata_file = \"cargo-metadata.json\"",
        ),
    )
    .unwrap();
    bind_cargo_example_snapshot(workspace.path());
    workspace
}

fn bind_cargo_example_snapshot(root: &Path) {
    let path = root.join("cargo-metadata.json");
    let mut metadata: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for (input, content) in metadata["struo_snapshot"]["inputs"]
        .as_object_mut()
        .unwrap()
    {
        *content = std::fs::read_to_string(root.join(input)).unwrap().into();
    }
    let output = Command::new("rustc").arg("-vV").output().unwrap();
    assert!(output.status.success());
    let version = String::from_utf8(output.stdout).unwrap();
    let host = version
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .unwrap();
    metadata["struo_snapshot"]["selection"]["host_triple"] = host.into();
    std::fs::write(path, serde_json::to_vec_pretty(&metadata).unwrap()).unwrap();
}

fn fixture() -> String {
    format!(
        r#"{}
backend = {{
    "id": "backend-id", "name": "backend", "version": "0.1.0",
    "manifest_path": "/cargo/backend/Cargo.toml",
    "source": "git+https://example.com/repo#locked", "checksum": "checksum",
    "targets": [
        {{"name": "backend", "kind": ["lib"], "src_path": "/cargo/backend/src/lib.rs"}},
        {{"kind": ["custom-build"], "src_path": "/cargo/backend/build.rs"}},
    ],
}}
graphics = {{
    "id": "graphics-id", "name": "graphics", "version": "0.2.2",
    "manifest_path": "/cargo/graphics/Cargo.toml", "targets": [],
}}
packages = [backend, graphics]
ctx = {{"label": {{"package": "desktop", "id": "desktop/cargo"}}, "attrs": {{
    "build_script_sources": {{"backend@0.1.0": {{"../graphics/src/scene.rs": "graphics@0.2.2/src/scene.rs"}}}},
}}}}
"#,
        all_prelude_source()
    )
}

#[test]
fn cargo_sources_preserve_locked_identity_and_separate_host_layouts() {
    let source = format!(
        r#"{}
files = _cargo_build_script_source_files(ctx, packages, {{}}, True, "vendor", {{}})["backend-id"]
def specs():
    result = []
    for name, host in [("backend-0.1.0", False), ("backend-0.1.0-host", True)]:
        spec = _cargo_metadata_target_spec(ctx, backend, backend["targets"][0], {{"features": ["selected"]}},
            "unused", "unused/src/lib.rs", name, "rust_crate", ["./dep"], ["./build-dep"],
            {{"dep": "renamed"}}, "" if host else "destination-triple", host_tool = host,
            host_source_root = "/cargo/backend", source_files = files)
        attrs = spec["attrs"]
        result.append([attrs["source"], attrs["checksum"], attrs["features"], attrs["crate_aliases"],
            spec["deps"], spec["build_deps"], attrs["_cargo_source_root"],
            attrs["_cargo_materialized_source_root"], attrs["_cargo_build_script_sources"],
            attrs["rustc_env"]["CARGO_MANIFEST_DIR"]])
    return result
result = repr(specs())
"#,
        fixture()
    );
    let result = eval_prelude_source_to_repr(source).unwrap();
    assert_eq!(
        result
            .matches("git+https://example.com/repo#locked")
            .count(),
        2
    );
    assert_eq!(result.matches("checksum").count(), 2);
    assert_eq!(result.matches("selected").count(), 2);
    assert_eq!(result.matches("renamed").count(), 2);
    assert_eq!(result.matches("./build-dep").count(), 2);
    assert_eq!(result.matches("./dep").count(), 2);
    for target in ["backend-0.1.0", "backend-0.1.0-host"] {
        assert!(result.contains(&format!(".struo/out/desktop/{target}/source-layout/")));
    }
    assert_eq!(result.matches("/cargo/graphics/src/scene.rs").count(), 2);
}

#[test]
fn cargo_sources_read_path_providers_in_place_and_others_from_the_vendor_directory() {
    let result = eval_prelude_source_to_repr(format!(
        r#"{}
def source_file(provider):
    return _cargo_build_script_source_files(ctx, [backend, provider], {{}}, False, "third-party", {{}})["backend-id"]["graphics/src/scene.rs"]
result = repr([source_file(dict(graphics, _graph_host_source_root = "/cargo/graphics")), source_file(dict(graphics, _graph_host_source_root = ""))])
"#,
        fixture()
    ))
    .unwrap();
    assert!(
        result.contains(r#"["/cargo/graphics/src/scene.rs", "#),
        "{result}"
    );
    assert!(
        result.contains(r#"desktop/third-party/graphics-0.2.2/src/scene.rs"]"#),
        "{result}"
    );
}

#[test]
fn cargo_sources_resolve_provider_origins_against_the_complete_lock() {
    for (locked, selected) in [
        ("[backend, graphics, other]", "[backend, graphics]"),
        ("[backend, graphics, other]", "[backend, other]"),
        ("[backend, other]", "[backend, graphics]"),
    ] {
        let error = eval_prelude_source_to_repr(format!(
            r#"{}
other = dict(graphics, id = "other", source = "git+https://example.com/other#locked")
ctx["locked_packages"] = {locked}
_cargo_build_script_source_files(ctx, {selected}, {{}}, True, "vendor", {{}})
result = repr(None)
"#,
            fixture()
        ))
        .unwrap_err();
        assert!(error.contains("cargo.build_script_sources"), "{error}");
    }
}

#[test]
fn cargo_sources_reject_ambiguous_packages_and_unsafe_paths() {
    for expression in [
        r#"_cargo_source_package("graphics", [graphics, dict(graphics, id = "other")])"#,
        r#"_cargo_source_package("missing", packages)"#,
        r#"_cargo_build_script_source_files(ctx, packages, {"backend-id": True}, True, "vendor", {})"#,
        r#"ctx["attrs"]["build_script_sources"] = {"backend": {"../../escape": "graphics/src/scene.rs"}}
_cargo_build_script_source_files(ctx, packages, {}, True, "vendor", {})"#,
        r#"ctx["attrs"]["build_script_sources"] = {"backend": {"../__package/build.rs": "graphics/src/scene.rs"}}
_cargo_build_script_source_files(ctx, packages, {}, True, "vendor", {})"#,
        r#"ctx["attrs"]["build_script_sources"] = {"backend": {"../graphics/src/scene.rs": "graphics/../secret"}}
_cargo_build_script_source_files(ctx, packages, {}, True, "vendor", {})"#,
    ] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\n{expression}\nresult = repr(None)",
            fixture()
        ))
        .unwrap_err();
        assert!(error.contains("cargo.build_script_sources"), "{error}");
    }
}

#[test]
fn cargo_sources_reject_case_aliases_and_overlapping_destinations() {
    for destinations in [
        vec!["../__PACKAGE/build.rs"],
        vec!["../__Package/src/lib.rs"],
        vec!["../__package./build.rs"],
        vec!["../__package /build.rs"],
        vec!["../__PACK~1/build.rs"],
        vec!["../graphics/src/scene.rs."],
        vec!["../graphics/src/scene.rs "],
        vec!["../graphics/NUL.rs"],
        vec!["../graphics/com1/scene.rs"],
        vec!["../graphics/LPT9.rs"],
        vec!["../graphics/é.rs", "../graphics/e\u{301}.rs"],
        vec!["../graphics/s.rs", "../graphics/ſ.rs"],
        vec!["../graphics/src/scene.rs", "../Graphics/SRC/SCENE.rs"],
        vec!["../graphics/src", "../GRAPHICS/SRC/scene.rs"],
        vec!["../graphics/src/scene.rs", "../GRAPHICS/SRC"],
    ] {
        let mappings = destinations
            .iter()
            .map(|destination| {
                format!(
                    "{}: \"graphics/src/scene.rs\"",
                    serde_json::to_string(destination).unwrap()
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let error = eval_prelude_source_to_repr(format!(
            "{}\nctx[\"attrs\"][\"build_script_sources\"] = {{\"backend\": {{{mappings}}}}}\n_cargo_build_script_source_files(ctx, packages, {{}}, True, \"vendor\", {{}})\nresult = repr(None)",
            fixture()
        ))
        .unwrap_err();
        assert!(error.contains("cargo.build_script_sources"), "{error}");
    }
    let result = eval_prelude_source_to_repr(format!(
        r#"{}
ctx["attrs"]["build_script_sources"] = {{"backend": {{"../graphics/src/scene.rs": "graphics/src/é.rs"}}}}
files = _cargo_build_script_source_files(ctx, packages, {{}}, True, "vendor", {{}})
result = repr(files["backend-id"]["graphics/src/scene.rs"] == "/cargo/graphics/src/é.rs")
"#,
        fixture()
    ))
    .unwrap();
    assert_eq!(result, "True");
}

#[test]
fn cargo_sources_skip_only_uniquely_locked_inactive_consumers_in_platform_snapshots() {
    for (selector, duplicate, succeeds) in [
        ("backend", false, true),
        ("backend@0.1.0", false, true),
        ("backned@0.1.0", false, false),
        ("backend@0.1.0", true, false),
    ] {
        let mut lock = "[[package]]\nname = \"backend\"\nversion = \"0.1.0\"\nsource = \"git+https://example.com/mac#locked\"\n".to_string();
        if duplicate {
            lock.push_str("[[package]]\nname = \"backend\"\nversion = \"0.1.0\"\nsource = \"git+https://example.com/other#locked\"\n");
        }
        let source = format!(
            r#"{}
def _rustc_toolchain(target):
    return ("rustc", "test", "x86_64-unknown-linux-gnu")
ctx = {{
    "label": {{"package": "", "id": "cargo"}},
    "attr": {{
        "target": "x86_64-unknown-linux-gnu",
        "metadata_file": "target.json", "host_metadata_file": "host.json",
        "build_script_sources": {{{selector:?}: {{"../graphics/src/scene.rs": "graphics@0.2.2/src/scene.rs"}}}},
    }},
    "files": {{"Cargo.toml": "", "Cargo.lock": {lock:?}}},
}}
def snapshot(host):
    return {{
        "packages": [], "workspace_members": [], "resolve": {{"nodes": []}},
        "struo_snapshot": {{
            "inputs": _cargo_snapshot_inputs(ctx),
            "selection": _cargo_snapshot_selection(ctx, host, "x86_64-unknown-linux-gnu"),
        }},
    }}
ctx["files"]["target.json"] = _json_encode(snapshot(False))
ctx["files"]["host.json"] = _json_encode(snapshot(True))
result = repr(_cargo_resolved_metadata(ctx)["specs"])
"#,
            all_prelude_source()
        );
        let result = eval_prelude_source_to_repr(source);
        if succeeds {
            assert_eq!(result.unwrap(), "[]");
        } else {
            let error = result.unwrap_err();
            assert!(error.contains("cargo.build_script_sources"), "{error}");
        }
    }
}

#[test]
fn cargo_sources_materialize_files_as_declared_build_script_inputs() {
    let workspace = TempDir::new().unwrap();
    let host = workspace.path().join("host");
    std::fs::create_dir_all(&host).unwrap();
    std::fs::write(host.join("build.rs"), "fn main() {}").unwrap();
    let source_file = workspace.path().join("scene.rs");
    std::fs::write(&source_file, "source input").unwrap();
    let destination = ".struo/out/backend/source-layout/graphics/src/scene.rs";
    let source = format!(
        r#"{}
def _rustc_toolchain(target):
    return ("rustc", "rustc-test", "test-host-triple")
ctx = {{"label": {{"package": "", "name": "backend", "id": "backend"}}, "srcs": [], "deps": [], "attr": {{
    "crate_root": ".struo/out/backend/source-layout/__package/src/lib.rs",
    "build_script": ".struo/out/backend/source-layout/__package/build.rs",
    "_cargo_source_root": {host:?},
    "_cargo_materialized_source_root": ".struo/out/backend/source-layout/__package",
    "_cargo_build_script_sources": {{{destination:?}: {source_file:?}}},
}}}}
_rust_compile(ctx, "rlib", "src/lib.rs", "libbackend.rlib")
result = repr("ok")
"#,
        all_prelude_source(),
        host = host.to_string_lossy(),
        source_file = source_file.to_string_lossy(),
    );
    let (store, result) = with_active_store(store_for(workspace.path(), "backend"), || {
        eval_prelude_source_to_repr(source)
    });
    result.unwrap();
    assert!(store.actions.iter().any(|action| matches!(
        action.operation,
        Some(DeclaredActionOperation::MaterializeHostFile { ref destination, .. })
            if destination.ends_with("graphics/src/scene.rs")
    )));
    for identifier in [
        "backend:build-script-rustc",
        "backend:build-script",
        "backend:rustc",
    ] {
        let action = action_by_identifier(&store, identifier);
        assert!(
            action.inputs.contains(&destination.to_string()),
            "{identifier}: {:?}",
            action.inputs
        );
        assert!(action
            .inputs
            .contains(&".struo/out/backend/source-layout/__package".to_string()));
    }
}
