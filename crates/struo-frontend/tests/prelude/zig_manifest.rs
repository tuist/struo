use super::{all_prelude_source, eval_prelude_string_function_in, starlark_string_literal};

fn update(source: &str, edits: &str) -> Result<String, String> {
    eval_prelude_string_function_in(
        all_prelude_source(),
        "zig_update_manifest",
        &format!("({}, {edits})", starlark_string_literal(source)),
    )
}

#[test]
fn zig_manifest_updates_preserve_unedited_bytes_and_lazy_state() {
    let source = concat!(
        "// header\r\n.{\r\n",
        "    .name = .app, .version = \"1.0.0\",\r\n",
        "    .dependencies = .{\r\n",
        "        .@\"ma\\x74h\" = .{ .url = \"old\", // mirror\r\n",
        "            .hash = \"old-hash\", .lazy = true },\r\n",
        "        .other = .{ .path = \"other\" }, // keep\r\n",
        "    },\r\n",
        "    .paths = .{ \"build.zig\", \"src\" },\r\n",
        "}\r\n",
    );
    assert_eq!(update(source, "{}").unwrap(), source);
    assert_eq!(
        update(source, r#"{"math": {"url": "new", "hash": "new-hash"}}"#).unwrap(),
        source
            .replace("\"old\"", "\"new\"")
            .replace("\"old-hash\"", "\"new-hash\"")
    );
}

#[test]
fn zig_manifest_converts_locations_without_losing_other_fields() {
    let source = ".{ .dependencies = .{ .a = .{ .path = \"local\", .lazy = true } } }";
    let remote = update(
        source,
        r#"{"a": {"url": "https://host/a.tar.gz", "hash": "pin"}}"#,
    )
    .unwrap();
    assert!(!remote.contains(".path"), "{remote}");
    assert!(
        remote.contains(".url = \"https://host/a.tar.gz\""),
        "{remote}"
    );
    assert!(remote.contains(".hash = \"pin\""), "{remote}");
    assert!(remote.contains(".lazy = true"), "{remote}");
    let local = update(&remote, r#"{"a": {"path": "../shared", "lazy": None}}"#).unwrap();
    assert!(
        !local.contains(".url") && !local.contains(".hash"),
        "{local}"
    );
    assert!(!local.contains(".lazy"), "{local}");
    assert!(local.contains(".path = \"../shared\""), "{local}");
}

#[test]
fn zig_manifest_adds_and_removes_entries_with_or_without_trailing_commas() {
    for source in [
        ".{ .name = .app }",
        ".{ .name = .app, }",
        ".{ .dependencies = .{} }",
    ] {
        let first = update(source, r#"{"z": {"path": "z"}, "a-b": {"path": "a"}}"#).unwrap();
        let reversed = update(source, r#"{"a-b": {"path": "a"}, "z": {"path": "z"}}"#).unwrap();
        assert_eq!(first, reversed);
        assert!(first.contains(".@\"a-b\" = .{ .path = \"a\" }"), "{first}");
        assert!(
            first.find("a-b").unwrap() < first.find(".@\"z\" =").unwrap(),
            "{first}"
        );
        let removed = update(&first, r#"{"a-b": None, "z": None}"#).unwrap();
        assert!(!removed.contains(".path"), "{removed}");
    }
    let source = ".{ .dependencies = .{ .a = .{ .path = \"a\" }, .b = .{ .path = \"b\" } } }";
    let result = update(source, r#"{"a": None}"#).unwrap();
    assert_eq!(result, source.replace(".a = .{ .path = \"a\" },", ""));
}

#[test]
fn zig_manifest_matches_unicode_aliases_and_does_not_select_nested_dependencies() {
    let source = r#".{ .ignored = .{ .dependencies = .{} }, .dependencies = .{ .@"caf\u{e9}" = .{ .path = "old" } } }"#;
    assert_eq!(
        update(source, r#"{"café": {"path": "new"}}"#).unwrap(),
        source.replace("\"old\"", "\"new\"")
    );
    let source = r#".{ .dependencies = .{ .@"caf\xc3\xa9" = .{ .path = "old" } } }"#;
    assert_eq!(
        update(source, r#"{"café": {"path": "new"}}"#).unwrap(),
        source.replace("\"old\"", "\"new\"")
    );
}

#[test]
fn zig_manifest_rejects_ambiguous_or_unpinned_updates() {
    let source = r#".{ .dependencies = .{ .a = .{ .url = "old" } } }"#;
    for edits in [
        r#"{"a": {"url": "new"}}"#,
        r#"{"a": {"url": "new", "path": "local", "hash": "pin"}}"#,
        r#"{"a": {"hash": "pin", "lazy": "true"}}"#,
        r#"{"a": {"hash": "pin", "typo": "value"}}"#,
    ] {
        assert!(update(source, edits).is_err(), "accepted {edits}");
    }
    assert!(update(
        ".{ .dependencies = .{ .a = .{}, .a = .{} } }",
        r#"{"a": None}"#
    )
    .is_err());
}

#[test]
fn zig_manifest_preserves_opaque_native_values_and_padded_unicode_aliases() {
    for value in ["','", "'{'", "'\"'", r#""\xff""#, "'\\\''"] {
        let source = format!(
            r#".{{ .unknown = {value}, .dependencies = .{{ .a = .{{ .path = "old", .unknown = {value} }} }} }}"#
        );
        assert_eq!(
            update(&source, r#"{"a": {"path": "new"}}"#).unwrap(),
            source.replace("\"old\"", "\"new\"")
        );
    }
    let source = r#".{ .dependencies = .{ .@"\u{0000061}" = .{ .path = "old" } } }"#;
    assert_eq!(
        update(source, r#"{"a": {"path": "new"}}"#).unwrap(),
        source.replace("\"old\"", "\"new\"")
    );
    let source =
        r#".{ .dependencies = .{ .@"\xff" = .{ .path = "opaque" }, .a = .{ .path = "old" } } }"#;
    assert_eq!(
        update(source, r#"{"a": {"path": "new"}}"#).unwrap(),
        source.replace("\"old\"", "\"new\"")
    );
}

#[test]
fn zig_manifest_graph_reader_ignores_unknown_native_values() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(temp.path().join("local/src")).unwrap();
    std::fs::write(
        temp.path().join("local/src/root.zig"),
        "pub const value = 7;",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("local/build.zig.zon"),
        ".{ .name = .local, .unknown = \"\\xff\" }",
    )
    .unwrap();
    std::fs::write(temp.path().join("build.zig.zon"), r#".{ .@"\xff" = 1, .unknown = "\xff", .character = ',', .dependencies = .{ .local = .{ .path = "local" } } }"#).unwrap();
    std::fs::write(
        temp.path().join("struo.star"),
        r#"zig_dependencies(
    name = "deps",
    srcs = ["build.zig.zon", "local/build.zig.zon"],
)
"#,
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(temp.path()).unwrap();
    assert!(graph.iter().any(|target| target.kind == "zig_package"));
}

#[test]
fn zig_inventory_distinguishes_same_named_local_packages_in_different_owners() {
    let temp = tempfile::tempdir().unwrap();
    for owner in ["a", "b"] {
        let root = temp.path().join(owner);
        std::fs::create_dir_all(root.join("dep/src")).unwrap();
        std::fs::write(root.join("dep/src/root.zig"), owner).unwrap();
        std::fs::write(
            root.join("dep/build.zig.zon"),
            ".{ .name = .same, .version = \"1.2.3\" }",
        )
        .unwrap();
        std::fs::write(
            root.join("build.zig.zon"),
            ".{ .dependencies = .{ .dep = .{ .path = \"dep\" } } }",
        )
        .unwrap();
    }
    std::fs::write(
        temp.path().join("struo.star"),
        "def deps():\n    zig_dependencies(name = \"deps\", srcs = [\"build.zig.zon\", \"dep/build.zig.zon\"])\n\ndirectory(\"a\", deps)\ndirectory(\"b\", deps)\n",
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(temp.path()).unwrap();
    let packages = graph
        .iter()
        .filter(|target| target.kind == "zig_package")
        .collect::<Vec<_>>();
    assert_eq!(packages.len(), 2);
    let inventories = packages
        .iter()
        .map(|target| {
            let struo_frontend::AttrValue::Map(record) = &target.attrs["_dependency_inventory"]
            else {
                panic!("package inventory missing")
            };
            assert_eq!(record["name"].as_str(), Some("same"));
            assert_eq!(record["version"].as_str(), Some("1.2.3"));
            record
        })
        .collect::<Vec<_>>();
    assert_ne!(inventories[0]["source_id"], inventories[1]["source_id"]);
}

#[test]
fn zig_manual_vendor_inventory_keeps_selected_source_only_archives() {
    let temp = tempfile::tempdir().unwrap();
    for directory in ["module/src", "vendor/N-V-direct", "vendor/N-V-transitive"] {
        std::fs::create_dir_all(temp.path().join(directory)).unwrap();
    }
    std::fs::write(
        temp.path().join("struo.star"),
        r#"zig_dependencies(
    name = "deps",
    srcs = ["build.zig.zon", "module/build.zig.zon"],
    packages = ["data", "module"],
    vendor_dir = "vendor",
)
"#,
    )
    .unwrap();
    std::fs::write(temp.path().join("build.zig.zon"), r#".{ .dependencies = .{ .data = .{ .url = "https://example.com/data.tar.gz", .hash = "N-V-direct" }, .module = .{ .path = "module" }, .unused = .{ .url = "https://example.com/unused.tar.gz", .hash = "N-V-unused" } } }"#).unwrap();
    std::fs::write(temp.path().join("module/build.zig.zon"), r#".{ .name = .module, .version = "1.2.3", .dependencies = .{ .nested = .{ .url = "https://example.com/nested.tar.gz", .hash = "N-V-transitive" } } }"#).unwrap();
    std::fs::write(
        temp.path().join("module/src/root.zig"),
        "pub const value = 1;",
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(temp.path()).unwrap();
    let diagnostics = struo_frontend::validate_workspace_graph(temp.path(), &graph).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let owner = graph
        .iter()
        .find(|target| target.kind == "zig_dependencies")
        .unwrap();
    let roots = serde_json::to_value(&owner.attrs["_dependency_inventories"]).unwrap();
    let roots = roots.as_array().unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0]["name"], "data");
    assert_eq!(roots[0]["version"], "");
    let targets = graph
        .iter()
        .filter(|target| target.kind == "zig_package")
        .collect::<Vec<_>>();
    assert_eq!(
        targets.len(),
        1,
        "source-only packages must not become modules"
    );
    assert!(owner.deps.contains(&targets[0].label.id));
    let package = serde_json::to_value(&targets[0].attrs["_dependency_inventory"]).unwrap();
    assert_eq!(package["name"], "module");
    let nested = serde_json::to_value(&targets[0].attrs["_dependency_inventories"]).unwrap();
    let nested = nested.as_array().unwrap();
    assert_eq!(nested.len(), 1);
    assert_eq!(nested[0]["name"], "nested");
    assert_eq!(nested[0]["version"], "");
    assert_ne!(roots[0]["source_id"], nested[0]["source_id"]);
    assert!(roots[0].get("osv_ecosystem").is_none());
    assert!(nested[0].get("osv_ecosystem").is_none());
    assert_eq!(
        graph.len(),
        2,
        "unselected archives must not enter the graph"
    );
}

#[test]
fn zig_manifest_publishes_complete_lazy_free_packages_before_unrelated_sources() {
    let temp = tempfile::tempdir().unwrap();
    for (name, dependencies) in [
        ("fast", ".leaf = .{ .path = \"../leaf\" }"),
        ("leaf", ""),
        (
            "cautious",
            ".optional = .{ .path = \"../leaf\", .lazy = true }",
        ),
        ("parent", ".cautious = .{ .path = \"../cautious\" }"),
        (
            "data_user",
            ".data = .{ .url = \"https://invalid.example/data.tar.gz\", .hash = \"N-V-data\" }",
        ),
        ("data_parent", ".data_user = .{ .path = \"../data_user\" }"),
    ] {
        std::fs::create_dir_all(temp.path().join(format!("{name}/src"))).unwrap();
        std::fs::write(
            temp.path().join(format!("{name}/src/root.zig")),
            "pub const value = 7;",
        )
        .unwrap();
        std::fs::write(
            temp.path().join(format!("{name}/build.zig.zon")),
            format!(".{{ .name = .{name}, .dependencies = .{{ {dependencies} }} }}"),
        )
        .unwrap();
    }
    std::fs::write(
        temp.path().join("build.zig.zon"),
        r#".{ .dependencies = .{
        .fast = .{ .path = "fast" },
        .cautious = .{ .path = "cautious" },
        .parent = .{ .path = "parent" },
        .data_user = .{ .path = "data_user" },
        .data_parent = .{ .path = "data_parent" },
        .slow = .{ .url = "https://invalid.example/slow.tar.gz", .hash = "slow-pin" },
    } }"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("struo.star"),
        r#"zig_dependencies(
    name = "dependencies",
    srcs = ["build.zig.zon"],
)
"#,
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(temp.path()).unwrap();
    for name in ["fast", "leaf"] {
        let target = graph
            .iter()
            .find(|target| {
                target
                    .label
                    .name
                    .starts_with(&format!("zig-package-{name}_x45_{name}-"))
            })
            .unwrap();
        assert!(
            target.deferred.is_none(),
            "{name} waited for unrelated sources"
        );
    }
    for (name, encoded) in [
        ("cautious", "cautious"),
        ("parent", "parent"),
        ("data_user", "data_uuser"),
        ("data_parent", "data_uparent"),
        ("slow", "slow"),
    ] {
        let target = graph
            .iter()
            .find(|target| {
                target
                    .label
                    .name
                    .starts_with(&format!("zig-package-{encoded}_x45_"))
            })
            .unwrap();
        assert!(
            target.deferred.is_some(),
            "{name} published before convergence"
        );
    }
    let source = graph
        .iter()
        .find(|target| {
            target.kind == "zig_package_source" && target.attrs["hash"].as_str() == Some("N-V-data")
        })
        .unwrap();
    let struo_frontend::AttrValue::Map(inventory) = &source.attrs["_dependency_inventory"] else {
        panic!("source-only archive inventory missing")
    };
    assert_eq!(inventory["name"].as_str(), Some("data"));
    assert_eq!(inventory["version"].as_str(), Some(""));
    assert!(!inventory.contains_key("osv_ecosystem"));
}

#[test]
#[allow(clippy::too_many_lines)]
fn lazy_diamonds_wait_for_later_eager_discovery_and_share_verified_sources() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("struo.star"),
        r#"zig_dependencies(
    name = "dependencies",
    srcs = ["build.zig.zon"],
)
"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("build.zig.zon"),
        r#".{ .dependencies = .{
        .a = .{ .url = "https://invalid.example/a.tar.gz", .hash = "eager-pin" },
        .b = .{ .url = "https://invalid.example/b.tar.gz", .hash = "lazy-pin" },
        .stable = .{ .url = "https://invalid.example/stable.tar.gz", .hash = "stable-pin" },
    } }"#,
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(temp.path()).unwrap();
    let engine = struo_frontend::analysis::AnalysisEngine::for_workspace(temp.path()).unwrap();
    let lazy = (
        "lazy-pin",
        r#".{ .name = .b, .dependencies = .{ .renamed = .{ .url = "https://invalid.example/unused.tar.gz", .hash = "leaf-pin", .lazy = true } } }"#,
    );
    let eager = (
        "eager-pin",
        r#".{ .name = .a, .dependencies = .{ .leaf = .{ .url = "https://invalid.example/leaf.tar.gz", .hash = "leaf-pin" } } }"#,
    );
    let stable = ("stable-pin", ".{ .name = .stable }");
    let leaf = ("leaf-pin", ".{ .name = .leaf }");
    let mut expected = None;
    for snapshots in [
        vec![vec![lazy, stable], vec![eager], vec![leaf]],
        vec![vec![eager, stable], vec![lazy], vec![leaf]],
        vec![vec![lazy, eager, stable], vec![leaf]],
    ] {
        let mut current = graph
            .iter()
            .find(|target| target.deferred.is_some())
            .unwrap()
            .clone();
        let mut settled = std::collections::BTreeMap::new();
        for (index, snapshot) in snapshots.iter().enumerate() {
            let request = &current.deferred.as_ref().unwrap().request;
            let mut inputs = serde_json::Map::new();
            let request_args = request.args.to_value();
            for (pin, manifest) in snapshot {
                let producer = request_args["pending"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .find(|(_, value)| value.as_str() == Some(*pin))
                    .unwrap()
                    .0;
                inputs.insert(
                    producer.clone(),
                    serde_json::json!([{
                        "output": format!(".struo/out/{producer}/zig-pkg/{pin}"),
                        "kind": "tree",
                        "entries": ["build.zig.zon", "src/root.zig"],
                        "files": {"build.zig.zon": manifest},
                    }]),
                );
            }
            let inputs = serde_json::json!({"inputs": inputs});
            let result = engine.expand_graph(temp.path(), &current, &inputs).unwrap();
            for target in result
                .targets
                .iter()
                .filter(|target| target.kind == "zig_package" && target.deferred.is_none())
            {
                settled.insert(
                    target.label.id.clone(),
                    serde_json::to_value((&target.attrs, &target.deps)).unwrap(),
                );
            }
            if index + 1 < snapshots.len() {
                assert_eq!(
                    result
                        .targets
                        .iter()
                        .filter(|target| target.kind == "zig_package" && target.deferred.is_some())
                        .count(),
                    2,
                    "a lazy-containing package or its unfinished eager sibling published early"
                );
                if index == 0 {
                    let stable = result
                        .targets
                        .iter()
                        .find(|target| {
                            serde_json::to_value(&target.attrs).unwrap()["import_name"] == "stable"
                        })
                        .unwrap();
                    assert!(stable.deferred.is_none());
                }
                current = result
                    .targets
                    .into_iter()
                    .find(|target| target.deferred.is_some())
                    .unwrap();
            } else {
                assert!(result
                    .targets
                    .iter()
                    .all(|target| target.deferred.is_none()));
                let attrs = |target: &struo_frontend::GraphTarget| {
                    serde_json::to_value(&target.attrs).unwrap()
                };
                let branch = result
                    .targets
                    .iter()
                    .find(|target| attrs(target)["import_name"] == "b")
                    .unwrap();
                let names = attrs(branch)["import_names"].as_object().unwrap().clone();
                let renamed = names
                    .iter()
                    .find(|(_, alias)| *alias == "renamed")
                    .unwrap()
                    .0;
                let lazy_leaf = result
                    .targets
                    .iter()
                    .find(|target| &target.label.id == renamed)
                    .unwrap();
                let eager_leaf = result
                    .targets
                    .iter()
                    .find(|target| attrs(target)["import_name"] == "leaf")
                    .unwrap();
                assert_eq!(attrs(lazy_leaf)["_verified_identity"], "leaf-pin");
                assert_eq!(
                    attrs(lazy_leaf)["source_root"],
                    attrs(eager_leaf)["source_root"]
                );
            }
        }
        if let Some(expected) = &expected {
            assert_eq!(
                &settled, expected,
                "arrival order changed settled package semantics"
            );
        }
        expected = Some(settled);
    }
}

#[cfg(unix)]
#[test]
#[ignore = "requires SPEC_ZIG pointing to native Zig 0.16 and tar"]
fn zig_manifest_proposals_are_accepted_by_native_zig() {
    use std::process::{Command, Output};

    fn success(output: Output) -> String {
        assert!(
            output.status.success(),
            "stdout={}\nstderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    let zig = std::env::var("SPEC_ZIG").expect("set SPEC_ZIG");
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let probe = temp.path().join("probe");
    let package = temp.path().join("package");
    for dir in [&home, &probe, &package, &probe.join("local")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(package.join("payload.txt"), "verified bytes\n").unwrap();
    std::fs::write(
        probe.join("build.zig"),
        "pub fn build(_: *@import(\"std\").Build) void {}\n",
    )
    .unwrap();
    std::fs::write(probe.join("local/build.zig.zon"), ".{ .name = .leaf, .version = \"1.0.0\", .fingerprint = 0xc69f00e75e70192d, .paths = .{\"\"} }").unwrap();
    let archive = temp.path().join("package.tar.gz");
    success(
        Command::new("tar")
            .args(["czf"])
            .arg(&archive)
            .arg("-C")
            .arg(&package)
            .arg("payload.txt")
            .output()
            .unwrap(),
    );
    let pin = success(
        Command::new(&zig)
            .current_dir(&probe)
            .env("HOME", &home)
            .arg("fetch")
            .arg(&archive)
            .output()
            .unwrap(),
    );
    let pin = pin.trim();
    let url = format!("file://{}", archive.display());
    let original = concat!(
        "// kept\r\n.{ .name = .app, .version = \"0.0.0\", .fingerprint = 0xc96e70cfce20ab8f, .paths = .{\"\"},\r\n",
        " .note =\r\n\\\\keep }, .fake = .{ // literal\r\n,\r\n",
        " .character = ',', .raw = \"\\xff\",\r\n",
        " .dependencies = .{ .@\"ex\\u{0000069}sting\" = .{ .path = \"local\", .lazy = true }, .deletion = .{ .path = \"local\" } } }\r\n",
    );
    let source_path = temp.path().join("original.zon");
    std::fs::write(&source_path, original).unwrap();
    let pinned = update(original, &format!(r#"{{"existing": {{"url": {}, "hash": {}, "lazy": False}}, "deletion": None, "test": {{"path": "local"}}}}"#, starlark_string_literal(&url), starlark_string_literal(pin))).unwrap();
    let local = update(
        &pinned,
        r#"{"existing": {"path": "local", "lazy": None}, "café": {"path": "local"}}"#,
    )
    .unwrap();
    let unpinned = original.replace(
        ".path = \"local\", .lazy = true",
        &format!(".url = {}", starlark_string_literal(&url)),
    );
    let inserted_hash = update(
        &unpinned,
        &format!(
            r#"{{"existing": {{"hash": {}}}}}"#,
            starlark_string_literal(pin)
        ),
    )
    .unwrap();
    for proposal in [&pinned, &local, &inserted_hash] {
        std::fs::write(probe.join("build.zig.zon"), proposal).unwrap();
        success(
            Command::new(&zig)
                .current_dir(&probe)
                .env("HOME", &home)
                .args(["build", "--fetch"])
                .output()
                .unwrap(),
        );
        assert_eq!(std::fs::read_to_string(&source_path).unwrap(), original);
    }
    assert_eq!(
        std::fs::read_to_string(probe.join("zig-pkg").join(pin).join("payload.txt")).unwrap(),
        "verified bytes\n"
    );
}
