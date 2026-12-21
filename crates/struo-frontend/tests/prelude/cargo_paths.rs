use super::*;

#[test]
fn glob_matches_checks_missing_paths_without_crossing_separators() {
    let result = eval_prelude_source_to_repr(
        r#"result = repr([glob_matches("./.config/*.toml", ".config/missing.toml"), glob_matches(".config/*.toml", ".config/nested/missing.toml")])"#.to_owned(),
    );
    assert_eq!(result.unwrap(), "[True, False]");
}

fn workspace_library(workspace: &str, owner: &str, package_root: &str) -> Result<String, String> {
    let os = if workspace.starts_with('/') {
        "linux"
    } else {
        "windows"
    };
    let source = format!(
        r#"{}
def host_os():
    return {os:?}
def host_path_canonicalize(path):
    return path

package = {{
    "id": "app", "name": "app", "version": "0.1.0", "edition": "2024",
    "manifest_path": {manifest:?},
    "targets": [{{"name": "app", "kind": ["lib"], "src_path": {src:?}}}],
}}
def resolved_metadata():
    return {{"metadata": {{"packages": [package], "workspace_members": ["app"]}}, "specs": [], "split_host": False}}

ctx = {{
    "label": {{"package": {owner:?}, "name": "cargo", "id": "cargo"}},
    "attr": {{}}, "files": {{"Cargo.toml": "[workspace]"}},
    "_cargo_shared_attrs": {{"build_script_tools": [], "cargo_config_env": {{}}, "rustflags": {{"host": [], "target": []}}}},
}}
target = _cargo_workspace_emit(ctx, resolved_metadata())["targets"][0]
result = repr([target["srcs"], target["attrs"]["crate_root"]])
"#,
        all_prelude_source(),
        manifest = format!("{package_root}/Cargo.toml"),
        src = format!("{package_root}/src/lib.rs"),
    );
    let store = store_for(Path::new(workspace), owner);
    with_active_store(store, || eval_prelude_source_to_repr(source)).1
}

#[test]
fn cargo_coverage_opt_in_reaches_generated_tests_and_product_compilation() {
    let source = format!(
        r#"{}
package = {{
    "id": "app", "name": "app", "version": "0.1.0", "edition": "2024",
    "manifest_path": "/workspace/Cargo.toml",
    "targets": [{{"name": "app", "kind": ["lib"], "src_path": "/workspace/src/lib.rs", "test": True}}],
}}
def resolved_metadata():
    return {{"metadata": {{"packages": [package], "workspace_members": ["app"]}}, "specs": [], "split_host": False}}
HOST = ["linux"]
def host_os():
    return HOST[0]
def configurations():
    results = []
    # Windows has no isolated coverage collector, so the opt-in is ignored there.
    for host, enabled in [("linux", False), ("linux", True), ("windows", True)]:
        HOST[0] = host
        ctx = {{"label": {{"package": "", "name": "cargo", "id": "cargo"}},
            "attr": {{"coverage_per_test": enabled, "coverage_sources": ["src/product.rs"], "llvm_cov": "cov", "llvm_profdata": "profdata"}},
            "files": {{"Cargo.toml": "[workspace]"}},
            "_cargo_shared_attrs": {{"build_script_tools": [], "cargo_config_env": {{}}, "rustflags": {{"host": [], "target": []}}}}}}
        targets = _cargo_workspace_emit(ctx, resolved_metadata())["targets"]
        results.append([[target["kind"], target["attrs"].get("coverage"), target["attrs"].get("coverage_per_test"),
            target["attrs"].get("coverage_sources"), target["attrs"].get("llvm_cov"), target["attrs"].get("llvm_profdata")] for target in targets])
    return results
result = repr(configurations())
"#,
        all_prelude_source()
    );
    let result = with_active_store(store_for(Path::new("/workspace"), ""), || {
        eval_prelude_source_to_repr(source)
    })
    .1
    .unwrap();
    assert_eq!(
        result,
        r#"[[["rust_library", None, None, None, None, None], ["rust_test", None, None, None, None, None]], [["rust_library", True, None, None, None, None], ["rust_test", None, True, ["src/product.rs"], "cov", "profdata"]], [["rust_library", None, None, None, None, None], ["rust_test", None, None, None, None, None]]]"#
    );
}

#[test]
fn cargo_coverage_sources_reach_only_the_tests_whose_binary_compiles_them() {
    let source = format!(
        r#"{}
def package(name, deps):
    return {{
        "id": name, "name": name, "version": "0.1.0", "edition": "2024",
        "manifest_path": "/workspace/crates/" + name + "/Cargo.toml",
        "dependencies": [{{"name": dep, "req": "*", "kind": None, "path": "/workspace/crates/" + dep}} for dep in deps],
        "targets": [{{"name": name, "kind": ["lib"], "src_path": "/workspace/crates/" + name + "/src/lib.rs", "test": True}}],
    }}
DEPS = {{"a": [], "b": ["a"], "c": []}}
def node(name):
    return {{"id": name, "features": [], "deps": [{{"name": dep, "pkg": dep, "dep_kinds": [{{"kind": None, "target": None}}]}} for dep in DEPS[name]]}}
# A graph resolution emits one package at a time, from a slice holding only it
# and its dependencies; the workspace's manifests stay whole.
def resolved_metadata(names = ["a", "b", "c"]):
    return {{"metadata": {{
        "packages": [package(name, DEPS[name]) for name in names],
        "workspace_members": names,
        "_struo_workspace_inputs": ["Cargo.toml", "crates/a/Cargo.toml", "crates/b/Cargo.toml", "crates/c/Cargo.toml"],
        "resolve": {{"nodes": [node(name) for name in names]}},
    }}, "specs": [], "split_host": False}}
ctx = {{"label": {{"package": "", "name": "cargo", "id": "cargo"}},
    "attr": {{"coverage_per_test": True, "coverage_sources": ["crates/a/src/a.rs", "crates/b/src/b.rs", "crates/c/src/c.rs", "generated/shared.rs"]}},
    "files": {{"Cargo.toml": "[workspace]"}}}}
def tests(targets):
    return sorted([[target["srcs"], target["attrs"].get("coverage_sources")] for target in targets if target["kind"] == "rust_test"])
together = tests(_cargo_workspace_emit(ctx, resolved_metadata())["targets"])
alone = tests([target for name in ["a", "b", "c"] for target in _cargo_workspace_emit(ctx, dict(resolved_metadata([name] + DEPS[name]), emit_package_ids = {{name: True}}))["targets"]])
result = repr(together) if together == alone else repr([together, alone])
"#,
        all_prelude_source()
    );
    let result = with_active_store(store_for(Path::new("/workspace"), ""), || {
        eval_prelude_source_to_repr(source)
    })
    .1
    .unwrap();
    assert_eq!(
        result,
        r#"[[["crates/a/**/*"], ["crates/a/src/a.rs", "generated/shared.rs"]], [["crates/b/**/*"], ["crates/a/src/a.rs", "crates/b/src/b.rs", "generated/shared.rs"]], [["crates/c/**/*"], ["crates/c/src/c.rs", "generated/shared.rs"]]]"#
    );
}

#[test]
fn cargo_workspace_accepts_windows_verbatim_and_metadata_path_spellings() {
    let drive = r"D:\a\_temp\desktop-package\source";
    let verbatim_drive = r"\\?\D:\a\_temp\desktop-package\source";
    let unc = r"\\server\share\desktop-package\source";
    let verbatim_unc = r"\\?\UNC\server\share\desktop-package\source";
    let long_member = format!("crates/{}", "member".repeat(50));
    for (workspace, metadata_root, owner, member) in [
        (drive, drive, "", "crates/credentials"),
        (verbatim_drive, drive, "", "crates/credentials"),
        (drive, verbatim_drive, "", "crates/credentials"),
        (verbatim_drive, verbatim_drive, "", "crates/credentials"),
        (unc, unc, "", "crates/credentials"),
        (verbatim_unc, unc, "", "crates/credentials"),
        (unc, verbatim_unc, "", "crates/credentials"),
        (verbatim_unc, verbatim_unc, "", "crates/credentials"),
        (verbatim_drive, drive, "apps/desktop", ""),
        (verbatim_unc, unc, "apps/desktop", long_member.as_str()),
        (verbatim_drive, drive, "", ""),
        ("/workspace", "/workspace", "apps/desktop", "member"),
    ] {
        let project_root = if owner.is_empty() {
            metadata_root.to_string()
        } else {
            format!("{metadata_root}/{owner}")
        };
        let package_root = if member.is_empty() {
            project_root
        } else {
            format!("{project_root}/{member}")
        };
        let root = if member.is_empty() { "." } else { member };
        let crate_root = if member.is_empty() {
            "src/lib.rs".to_string()
        } else {
            format!("{member}/src/lib.rs")
        };
        assert_eq!(
            workspace_library(workspace, owner, &package_root).unwrap(),
            format!(r#"[["{root}/**/*"], "{crate_root}"]"#),
            "workspace={workspace}, owner={owner}, package={package_root}",
        );
    }
}

#[test]
fn cargo_materialized_sources_keep_verbatim_paths_but_compare_source_spellings() {
    for (root, source_root) in [
        (r"\\?\D:\cargo", "D:/cargo"),
        (r"\\?\UNC\server\share\cargo", "//server/share/cargo"),
    ] {
        let member = "long-package/".repeat(25);
        let source = format!(
            r#"{}
package = {{
    "id": "dependency", "name": "dependency", "version": "1.0.0",
    "source": "registry+https://github.com/rust-lang/crates.io-index",
    "manifest_path": {manifest:?},
    "targets": [{{"name": "dependency", "kind": ["lib"], "src_path": {src:?}}}],
}}
ctx = {{"label": {{"package": "", "id": "cargo"}}, "attrs": {{"split_host_variants": False}}}}
metadata = {{"packages": [package], "workspace_members": ["app"]}}
attrs = _cargo_metadata_resolution(ctx, metadata, materialize_sources = True)["specs"][0]["attrs"]
result = repr([attrs["_cargo_source_root"], attrs["crate_root"]])
"#,
            all_prelude_source(),
            manifest = format!("{root}/{member}Cargo.toml"),
            src = format!("{source_root}/{member}lib/entry.rs"),
        );
        let preserved_root = format!("{root}/{member}").replace('\\', "/");
        let preserved_root = preserved_root.trim_end_matches('/');
        assert_eq!(
            eval_prelude_source_to_repr(source).unwrap(),
            format!(r#"["{preserved_root}", ".struo/out/dependency-1.0.0/source/lib/entry.rs"]"#),
        );
    }
}

#[test]
fn cargo_workspace_loads_path_dependencies_from_a_canonical_root() {
    let workspace = TempDir::new().unwrap();
    for (path, contents) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers = ['crates/*']\nresolver = '2'\n",
        ),
        (
            "crates/app/Cargo.toml",
            "[package]\nname = 'app'\nversion = '0.1.0'\n[dependencies]\ncredentials = { path = '../credentials' }\n",
        ),
        (
            "crates/credentials/Cargo.toml",
            "[package]\nname = 'credentials'\nversion = '0.1.0'\n",
        ),
        (
            "crates/app/src/lib.rs",
            "pub fn answer() -> u32 { credentials::answer() }\n",
        ),
        (
            "crates/credentials/src/lib.rs",
            "pub fn answer() -> u32 { 42 }\n",
        ),
        (
            "struo.toml",
            "[workspace]\ninclude = ['struo.toml']\nexclude = ['**/Cargo.toml']\n[[target]]\nname = 'Desktop'\nkind = 'cargo_workspace'\nsrcs = ['Cargo.toml', 'Cargo.lock', 'crates/*/Cargo.toml', 'crates/*/src/**/*.rs']\n",
        ),
    ] {
        let path = workspace.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    let output = Command::new("cargo")
        .args(["generate-lockfile", "--offline"])
        .current_dir(workspace.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let root = workspace.path().canonicalize().unwrap();
    let graph = struo_frontend::load_graph_workspace(&root).unwrap();
    let app = graph
        .iter()
        .find(|target| target.label.id == "cargo_app")
        .unwrap();
    assert_eq!(app.deps, ["cargo_credentials"]);
    let credentials = graph
        .iter()
        .find(|target| target.label.id == "cargo_credentials")
        .unwrap();
    assert_eq!(credentials.srcs, ["crates/credentials/**/*"]);
}

#[test]
fn cargo_workspace_still_rejects_packages_outside_the_project() {
    for (workspace, owner, package_root) in [
        (r"\\?\D:\source", "", "D:/source-other/crate"),
        (r"\\?\D:\source", "apps/desktop", "D:/source/crates/app"),
        (r"\\?\D:\source", "", "E:/source/crate"),
        (
            r"\\?\UNC\server\share\source",
            "",
            "//other/share/source/crate",
        ),
        (
            r"\\?\UNC\server\share\source",
            "",
            "//server/other/source/crate",
        ),
        (r"\\?\Volume{abc}\source", "", "Volume{abc}/source/crate"),
        ("/workspace", "", "/Workspace/crate"),
    ] {
        let error = workspace_library(workspace, owner, package_root).unwrap_err();
        assert!(
            error.contains("outside the adapted project root"),
            "{error}"
        );
    }
}

#[test]
fn cargo_first_party_roots_stay_relative_to_the_owning_package() {
    let source = format!(
        r#"{}
package = {{
    "name": "app", "version": "0.1.0", "edition": "2024",
    "manifest_path": "/workspace/apps/desktop/Cargo.toml",
    "targets": [{{"kind": ["custom-build"], "src_path": "/workspace/apps/desktop/build.rs"}}],
}}
target = {{"name": "app", "kind": ["bin"], "src_path": "/workspace/apps/desktop/src/main.rs"}}
def check_roots():
    results = []
    for owner in ["", "apps/desktop"]:
        for root in [".", "member"]:
            attrs = _cargo_workspace_attrs(package, target, {{"features": []}}, root, {{}})
            ctx = {{"label": {{"package": owner, "id": "app"}}, "attr": attrs}}
            results.append([
                attrs["crate_root"],
                _rust_crate_root(ctx, "src/main.rs"),
                _package_relative(ctx, attrs["build_script"]),
            ])
    return results
result = repr(check_roots())
"#,
        all_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["src/main.rs", "src/main.rs", "build.rs"], ["member/src/main.rs", "member/src/main.rs", "member/build.rs"], ["src/main.rs", "apps/desktop/src/main.rs", "apps/desktop/build.rs"], ["member/src/main.rs", "apps/desktop/member/src/main.rs", "apps/desktop/member/build.rs"]]"#
    );
}

fn root_package_workspace(manifest: &str, build_script_data: &str) -> Result<String, String> {
    root_package_workspace_configured(manifest, build_script_data, &[])
}

fn root_package_workspace_configured(
    manifest: &str,
    build_script_data: &str,
    tokens: &[&str],
) -> Result<String, String> {
    let source = format!(
        r#"{}
def package(name, root, kinds):
    return {{
        "id": name, "name": name, "version": "0.1.0", "edition": "2021",
        "manifest_path": "/workspace/" + root + "Cargo.toml",
        "targets": [{{"name": name, "kind": [kind], "src_path": "/workspace/" + root + path, "test": kind == "lib"}} for kind, path in kinds],
    }}
packages = [
    package("app", "", [("lib", "src/lib.rs"), ("custom-build", "build.rs")]),
    package("util", "crates/util/", [("lib", "src/lib.rs")]),
    package("leaf", "crates/util/leaf/", [("lib", "src/lib.rs")]),
    package("derive", "crates/derive/", [("proc-macro", "src/lib.rs")]),
]
def resolved_metadata():
    return {{
        "metadata": {{"packages": packages, "workspace_members": ["app", "util", "leaf", "derive"], "target_directory": "/workspace/build/cargo"}},
        "specs": [
            {{"name": "serde", "kind": "rust_crate", "attrs": {{"package_name": "serde", "version": "1.0.0"}}}},
            {{"name": "zstd_sys", "kind": "rust_crate", "attrs": {{"package_name": "zstd-sys", "version": "2.0.0"}}}},
            {{"name": "quote", "kind": "rust_proc_macro", "attrs": {{"package_name": "quote", "version": "1.0.0"}}}},
        ],
        "split_host": False,
    }}
ctx = {{
    "label": {{"package": "", "name": "cargo", "id": "cargo"}},
    "attr": {{"build_script_data": {build_script_data}}},
    "configuration": {{"tokens": {tokens:?}}},
    "files": {{
        "Cargo.toml": {manifest:?},
        "crates/util/Cargo.toml": "", "crates/util/leaf/Cargo.toml": "", "crates/derive/Cargo.toml": "",
        "crates/util/fixtures/sample/Cargo.toml": "",
        ".cargo/config.toml": "[profile.dev.package.util]\ncodegen-units = 1\n",
    }},
}}
result = repr([
    [target["name"], target["attrs"].get("srcs_exclude"), target["attrs"].get("_cargo_profile_flags"), target["attrs"].get("build_script_data")]
    for target in _cargo_workspace_emit(ctx, resolved_metadata())["targets"]
])
"#,
        all_prelude_source(),
    );
    with_active_store(store_for(Path::new("/workspace"), ""), || {
        eval_prelude_source_to_repr(source)
    })
    .1
}

const ROOT_EXCLUDES: &str =
    r#"[".git/**", "build/cargo/**", "crates/derive/**", "crates/util/**", "target/**"]"#;

#[test]
fn cargo_workspace_bounds_each_package_by_cargo_rules() {
    let result = root_package_workspace("[workspace]", "{}").unwrap();
    for expected in [
        format!(r#"["cargo_app", {ROOT_EXCLUDES}, ["-Cdebuginfo=2", "-Cembed-bitcode=no"], None]"#),
        // A crate no manifest refers to, such as a test fixture, stays an
        // input of the package around it.
        r#"["cargo_util", ["crates/util/leaf/**", "crates/util/target/**"], ["-Cdebuginfo=2", "-Ccodegen-units=1", "-Cembed-bitcode=no"], None]"#.to_string(),
        r#"["cargo_leaf", ["crates/util/leaf/target/**"], ["-Cdebuginfo=2", "-Cembed-bitcode=no"], None]"#.to_string(),
    ] {
        assert!(result.contains(&expected), "missing {expected} in {result}");
    }
}

#[test]
fn cargo_dev_profile_reaches_workspace_and_external_crates() {
    let manifest = r#"[workspace]
[profile.dev]
debug = "line-tables-only"
[profile.dev.package."*"]
opt-level = 2
[profile.dev.package.app]
opt-level = 3
[profile.dev.package.zstd-sys]
opt-level = "s"
debug-assertions = false
[profile.dev.build-override]
opt-level = 1
overflow-checks = false
"#;
    let result = root_package_workspace(manifest, "{}").unwrap();
    for expected in [
        // `package."*"` reaches dependencies but not workspace members, and
        // rustc ties overflow checks to debug assertions.
        r#"["serde", None, ["-Copt-level=2", "-Cdebuginfo=line-tables-only", "-Cdebug-assertions=on", "-Cembed-bitcode=no"], None]"#.to_string(),
        // Turning debug assertions off keeps overflow checks on, as Cargo does.
        r#"["zstd_sys", None, ["-Copt-level=s", "-Cdebuginfo=line-tables-only", "-Coverflow-checks=on", "-Cembed-bitcode=no"], None]"#.to_string(),
        // Host crates drop the base debug info; `"*"` outranks `build-override`.
        r#"["quote", None, ["-Copt-level=2", "-Cdebuginfo=0", "-Cdebug-assertions=on", "-Coverflow-checks=off", "-Cembed-bitcode=no"], None]"#.to_string(),
        format!(r#"["cargo_app", {ROOT_EXCLUDES}, ["-Copt-level=3", "-Cdebuginfo=line-tables-only", "-Cdebug-assertions=on", "-Cembed-bitcode=no"], None]"#),
        r#"["cargo_leaf", ["crates/util/leaf/target/**"], ["-Cdebuginfo=line-tables-only", "-Cembed-bitcode=no"], None]"#.to_string(),
        // A workspace proc macro takes `build-override` but not `"*"`.
        r#"["cargo_derive", ["crates/derive/target/**"], ["-Copt-level=1", "-Cdebuginfo=0", "-Cdebug-assertions=on", "-Coverflow-checks=off", "-Cembed-bitcode=no"], None]"#.to_string(),
    ] {
        assert!(result.contains(&expected), "missing {expected} in {result}");
    }
}

#[test]
fn cargo_host_crates_stay_unoptimized_and_test_targets_use_the_test_profile() {
    let manifest = r#"[workspace]
[profile.dev]
opt-level = 3
codegen-units = 4
[profile.dev.package."serde@1.0.0"]
debug = 0
[profile.dev.package."serde@9.0.0"]
opt-level = 1
[profile.test]
opt-level = 1
"#;
    let result = root_package_workspace(manifest, "{}").unwrap();
    for expected in [
        // Cargo's built-in `build-override` resets the optimization level,
        // codegen units, and debug info of proc macros, external and
        // workspace alike.
        r#"["quote", None, ["-Cdebuginfo=0", "-Cembed-bitcode=no"], None]"#.to_string(),
        r#"["cargo_derive", ["crates/derive/target/**"], ["-Cdebuginfo=0", "-Cembed-bitcode=no"], None]"#.to_string(),
        // A `name@version` override applies only to that version.
        r#"["serde", None, ["-Copt-level=3", "-Cdebuginfo=0", "-Cdebug-assertions=on", "-Ccodegen-units=4", "-Cembed-bitcode=no"], None]"#.to_string(),
        format!(r#"["cargo_app", {ROOT_EXCLUDES}, ["-Copt-level=3", "-Cdebuginfo=2", "-Cdebug-assertions=on", "-Ccodegen-units=4", "-Cembed-bitcode=no"], None]"#),
        format!(r#"["cargo_app_unit_tests", {ROOT_EXCLUDES}, ["-Copt-level=1", "-Cdebuginfo=2", "-Cdebug-assertions=on", "-Ccodegen-units=4", "-Cembed-bitcode=no"], None]"#),
    ] {
        assert!(result.contains(&expected), "missing {expected} in {result}");
    }
}

// `cargo build --release` on a manifest whose release profile sets only
// `debug = 1` passes `-C opt-level=3 -C debuginfo=1` to target crates and
// nothing else, leaves crates for the execution host at opt-level 0 without
// debug info, and tests use the same profile, as `cargo test --release` does.
// The dev profile must not leak into a release build.
#[test]
fn the_release_token_selects_cargos_release_profile() {
    let manifest = r#"[workspace]
[profile.dev]
opt-level = 2
[profile.release]
debug = 1
[profile.release.package."*"]
codegen-units = 4
"#;
    let result = root_package_workspace_configured(manifest, "{}", &["release"]).unwrap();
    for expected in [
        format!(r#"["cargo_app", {ROOT_EXCLUDES}, ["-Copt-level=3", "-Cdebuginfo=1", "-Cembed-bitcode=no"], None]"#),
        r#"["serde", None, ["-Copt-level=3", "-Cdebuginfo=1", "-Ccodegen-units=4", "-Cembed-bitcode=no"], None]"#.to_string(),
        // `package."*"` outranks the built-in `build-override`, as in dev.
        r#"["quote", None, ["-Cdebuginfo=0", "-Cdebug-assertions=off", "-Ccodegen-units=4", "-Cembed-bitcode=no"], None]"#.to_string(),
        // The Cargo configuration's `profile.dev.package.util` stays out.
        r#"["cargo_util", ["crates/util/leaf/**", "crates/util/target/**"], ["-Copt-level=3", "-Cdebuginfo=1", "-Cembed-bitcode=no"], None]"#.to_string(),
        format!(r#"["cargo_app_unit_tests", {ROOT_EXCLUDES}, ["-Copt-level=3", "-Cdebuginfo=1", "-Cembed-bitcode=no"], None]"#),
    ] {
        assert!(result.contains(&expected), "missing {expected} in {result}");
    }
    let source = format!(
        r#"{}
def profile(tokens):
    return _rust_build_script_profile_env({{"label": {{"id": "app"}}, "attr": {{"_cargo_profile_flags": ["-Copt-level=3", "-Cdebuginfo=1"]}}, "configuration": {{"tokens": tokens}}}})
result = repr([profile(["release"]), profile([])])
"#,
        all_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[{"DEBUG": "true", "OPT_LEVEL": "3", "PROFILE": "release"}, {"DEBUG": "true", "OPT_LEVEL": "3", "PROFILE": "debug"}]"#
    );
}

#[test]
fn cargo_keeps_bitcode_only_where_the_profile_enables_lto() {
    let manifest = r#"[workspace]
[profile.dev]
lto = "thin"
"#;
    let result = root_package_workspace(manifest, "{}").unwrap();
    for expected in [
        r#"["serde", None, ["-Cdebuginfo=2"], None]"#.to_string(),
        format!(r#"["cargo_app", {ROOT_EXCLUDES}, ["-Cdebuginfo=2"], None]"#),
        // Cargo never runs LTO for crates compiled for the execution host.
        r#"["quote", None, ["-Cdebuginfo=0", "-Cembed-bitcode=no"], None]"#.to_string(),
    ] {
        assert!(result.contains(&expected), "missing {expected} in {result}");
    }
}

#[test]
fn cargo_strip_profile_layers_reach_workspace_and_external_crates() {
    let manifest = r#"[workspace]
[profile.dev]
debug = false
strip = true
[profile.dev.package.app]
strip = false
[profile.dev.package.serde]
strip = "none"
[profile.dev.build-override]
strip = "debuginfo"
"#;
    let result = root_package_workspace(manifest, "{}").unwrap();
    for expected in [
        r#"["serde", None, ["-Cdebuginfo=0", "-Cstrip=none", "-Cembed-bitcode=no"], None]"#.to_string(),
        r#"["quote", None, ["-Cdebuginfo=0", "-Cstrip=debuginfo", "-Cembed-bitcode=no"], None]"#.to_string(),
        format!(r#"["cargo_app", {ROOT_EXCLUDES}, ["-Cdebuginfo=0", "-Cstrip=none", "-Cembed-bitcode=no"], None]"#),
        r#"["cargo_leaf", ["crates/util/leaf/target/**"], ["-Cdebuginfo=0", "-Cstrip=symbols", "-Cembed-bitcode=no"], None]"#.to_string(),
    ] {
        assert!(result.contains(&expected), "missing {expected} in {result}");
    }
}

#[test]
fn cargo_implicit_strip_requires_known_no_debug_units() {
    let source = format!(
        r#"{}
attrs = {{}}
_cargo_profile_debug_attrs(attrs, {{"debug": False}})
ctx = {{"label": {{"id": "app", "package": "", "name": "app"}}, "attr": attrs}}
result = repr([
    _cargo_implicit_strip_flags(ctx, []),
    _cargo_implicit_strip_flags(ctx, [{{}}]),
    _cargo_implicit_strip_flags(ctx, [{{"cargo_profile_debug": False, "deps": [{{"cargo_profile_debug": True}}]}}]),
    _cargo_implicit_strip_flags({{"label": ctx["label"], "attr": {{}}}}, []),
])
"#,
        all_prelude_source()
    );
    let result = eval_prelude_source_to_repr(source).unwrap();
    assert_eq!(
        result,
        r#"[["-Cstrip=debuginfo"], [], ["-Cstrip=debuginfo"], []]"#
    );
}

#[test]
fn cargo_build_script_data_reaches_only_the_named_build_script_package() {
    let result = root_package_workspace("[workspace]", r#"{"app": ["proto/**"]}"#).unwrap();
    assert!(
        result.contains(&format!(
            r#"["cargo_app", {ROOT_EXCLUDES}, ["-Cdebuginfo=2", "-Cembed-bitcode=no"], ["proto/**"]]"#
        )),
        "{result}"
    );
    assert!(
        result.contains(r#"["cargo_util", ["crates/util/leaf/**", "crates/util/target/**"], ["-Cdebuginfo=2", "-Ccodegen-units=1", "-Cembed-bitcode=no"], None]"#),
        "{result}"
    );

    let error = root_package_workspace("[workspace]", r#"{"utill": ["proto/**"]}"#).unwrap_err();
    assert!(error.contains("cargo.build_script_data"), "{error}");
    assert!(error.contains("`utill`"), "{error}");
    assert!(error.contains("Use one of: app"), "{error}");
}

#[test]
fn cargo_shares_native_forge_dependencies_only_on_supported_hosts() {
    let source = format!(
        r#"{}
ctx = {{"label": {{"id": "cargo"}}, "attr": {{"codegen_backend": "forge"}}}}
host = "x86_64-unknown-linux-gnu"
result = _json_encode([
    _cargo_requires_host_variants(ctx, "", host),
    _cargo_requires_host_variants(ctx, "", "aarch64-apple-darwin"),
    _cargo_requires_host_variants(ctx, "", "x86_64-unknown-linux-musl"),
    _cargo_requires_host_variants(ctx, "wasm32-unknown-unknown", host),
    _cargo_requires_host_variants(dict(ctx, attr = {{"codegen_backend_overrides": {{"lib": "/other.so"}}}}), "", host),
    _cargo_requires_host_variants(dict(ctx, attr = {{"codegen_backend": "forge", "dep_rustc_flags": ["-Cpanic=abort"]}}), "", host),
])
"#,
        all_prelude_source()
    );
    let value = with_active_store(store_for(Path::new("/workspace"), ""), || {
        eval_prelude_source_to_repr(source)
    })
    .1
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Vec<bool>>(&value).unwrap(),
        [false, false, true, true, true, true]
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn cargo_native_rustflags_precedence_and_host_roles() {
    let source = format!(
        r#"{}
def host_env(name, default = ""):
    return environment.get(name, default)
def _rustc_toolchain(target):
    return ("rustc", "identity", "x86_64-unknown-linux-gnu")
def host_command(argv):
    if "wasm32-unknown-unknown" in argv:
        return 'target_os="unknown"\ntarget_arch="wasm32"\n'
    return 'unix\ntarget_os="linux"\ntarget_arch="x86_64"\ntarget_feature="sse2"\ntarget_feature="fxsr"\n'
config = '''[build]
rustflags = "--cfg fallback"
[target.x86_64-unknown-linux-gnu]
rustflags = ["--cfg", "triple"]
[target.'cfg(unix)']
rustflags = ["--cfg", "unix_flag"]
[target.'cfg(all())']
rustflags = ["--cfg", "tokio_unstable", "-C", "target-feature=-crt-static"]
[target.'cfg(all(target_os = "linux", any(target_arch = "x86_64", windows), not(target_feature = "avx")))']
rustflags = ["--cfg", "nested"]
[target.'cfg(windows)']
rustflags = ["--cfg", "wrong"]
'''
def run_cases():
    results = []
    for target in ["", "x86_64-unknown-linux-gnu", "wasm32-unknown-unknown"]:
        ctx = {{"label": {{"package": "", "name": "cargo", "id": "cargo"}}, "attr": {{"target": target}}, "files": {{".cargo/config.toml": config}}}}
        flags = _cargo_config_rustflags(ctx)
        specs = _cargo_resolver_target_specs(ctx, [
            {{"name": "lib", "kind": "rust_library"}},
            {{"name": "macro", "kind": "rust_proc_macro"}},
            {{"name": "tool", "kind": "rust_library", "host_tool": True}},
        ])
        results.append([flags, [[s["attrs"]["rustc_flags"], s["attrs"]["_cargo_build_script_flags"]] for s in specs], _cargo_requires_host_variants(ctx, target, "x86_64-unknown-linux-gnu")])
    return results
environment = {{}}
native = run_cases()
environment = {{"RUSTFLAGS": " --cfg plain  ", "CARGO_ENCODED_RUSTFLAGS": "--cfg\x1fencoded value"}}
encoded = run_cases()
environment = {{"RUSTFLAGS": " --cfg plain  "}}
plain = run_cases()
environment = {{}}
ctx = {{"label": {{"package": "", "name": "cargo", "id": "cargo"}}, "attr": {{}}, "files": {{".cargo/config": '[build]\nrustflags = "--cfg legacy"', ".cargo/config.toml": config}}}}
legacy = _cargo_config_rustflags(ctx)
fallback = _cargo_config_rustflags({{"attr": {{}}, "files": {{".cargo/config.toml": '[build]\nrustflags = "--cfg fallback"\n[target.ignored]\nrustflags = []'}}}})
environment = {{"CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS": "--cfg env_triple"}}
target_env = _cargo_config_rustflags(ctx)
environment = {{"CARGO_BUILD_RUSTFLAGS": "--cfg env_build"}}
build_env = _cargo_config_rustflags(ctx)
environment = {{"CARGO_ENCODED_RUSTFLAGS": "", "RUSTFLAGS": "--cfg plain"}}
empty_encoded = run_cases()
environment = {{"RUSTFLAGS": ""}}
empty_plain = run_cases()
result = _json_encode([native, encoded, plain, legacy, fallback, target_env, build_env, empty_encoded, empty_plain])
"#,
        all_prelude_source()
    );
    let value = with_active_store(store_for(Path::new("/workspace"), ""), || {
        eval_prelude_source_to_repr(source)
    })
    .1
    .unwrap();
    let value: serde_json::Value = serde_json::from_str(&value).unwrap();
    let flags = serde_json::json!([
        "--cfg",
        "triple",
        "--cfg",
        "tokio_unstable",
        "-C",
        "target-feature=-crt-static",
        "--cfg",
        "nested",
        "--cfg",
        "unix_flag"
    ]);
    assert_eq!(value[0][0][0]["target"], flags);
    assert_eq!(
        value[0][2][0]["target"],
        serde_json::json!([
            "--cfg",
            "tokio_unstable",
            "-C",
            "target-feature=-crt-static"
        ])
    );
    for (group, expected) in [
        (0, flags),
        (1, serde_json::json!(["--cfg", "encoded value"])),
        (2, serde_json::json!(["--cfg", "plain"])),
    ] {
        for role in 0..3 {
            assert_eq!(value[group][0][1][role][0], expected);
            assert_eq!(value[group][0][1][role][1], expected);
            assert_eq!(value[group][1][1][role][1], serde_json::json!([]));
            if role > 0 {
                assert_eq!(value[group][1][1][role][0], serde_json::json!([]));
            }
        }
        assert_eq!(value[group][1][2], true);
        assert_eq!(value[group][2][2], true);
    }
    assert_eq!(value[3]["target"], serde_json::json!(["--cfg", "legacy"]));
    assert_eq!(value[4]["target"], serde_json::json!(["--cfg", "fallback"]));
    assert_eq!(
        value[5]["target"],
        serde_json::json!(["--cfg", "env_triple"])
    );
    assert_eq!(
        value[6]["target"],
        serde_json::json!(["--cfg", "legacy", "--cfg", "env_build"])
    );
    for group in [7, 8] {
        for target in 0..3 {
            assert_eq!(value[group][target][0]["target"], serde_json::json!([]));
            assert_eq!(value[group][target][0]["host"], serde_json::json!([]));
        }
    }
}

#[test]
fn cargo_cfg_predicates_use_rustc_facts() {
    let source = format!(
        r#"{}
cfg = {{"unix": [True], "target_os": ["linux"], "target_feature": ["sse2", "fxsr"]}}
result = repr([_cargo_cfg_matches(key, cfg) for key in [
    "cfg(all())", "cfg(any())", "cfg(unix)", "cfg(windows)",
    'cfg(all(unix, not(windows), any(target_os="linux", target_os="macos"),))',
    'cfg(target_feature="fxsr")', 'cfg(target_feature="avx")',
    'cfg(feature="user_feature")', 'cfg(not(any()))',
]])
"#,
        all_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        "[True, False, True, False, True, True, False, False, True]"
    );
}

#[test]
fn cargo_workspace_rustflags_reach_products_tests_and_encoded_build_environment() {
    let source = format!(
        r#"{}
def host_env(name, default = ""):
    return default
def resolved_metadata():
    return {{"metadata": {{"packages": [{{
        "id": "app", "name": "app", "version": "0.1.0", "edition": "2024",
        "manifest_path": "/workspace/Cargo.toml",
        "targets": [{{"name": "app", "kind": ["lib"], "src_path": "/workspace/src/lib.rs", "test": True}}],
    }}, {{
        "id": "derive", "name": "derive", "version": "0.1.0", "edition": "2024",
        "manifest_path": "/workspace/derive/Cargo.toml",
        "targets": [{{"name": "derive", "kind": ["proc-macro"], "src_path": "/workspace/derive/src/lib.rs", "test": True}}],
    }}], "workspace_members": ["app", "derive"]}}, "specs": [], "split_host": False}}
ctx = {{"label": {{"package": "", "name": "cargo", "id": "cargo"}}, "attr": {{}},
    "files": {{"Cargo.toml": "[package]\nname='app'\nversion='0.1.0'", ".cargo/config.toml": '[target."cfg(all())"]\nrustflags=["--cfg", "tokio_unstable", "-C", "target-feature=-crt-static"]'}}}}
targets = _cargo_workspace_emit(ctx, resolved_metadata())["targets"]
ctx["attr"]["target"] = "x86_64-unknown-linux-gnu"
explicit_targets = _cargo_workspace_emit(ctx, resolved_metadata())["targets"]
result = _json_encode([[[s["kind"], s["attrs"]["rustc_flags"], _rust_encoded_rustflags({{"label": ctx["label"], "attr": s["attrs"]}}), s["attrs"]["_cargo_build_script_flags"]] for s in group] for group in [targets, explicit_targets]])
"#,
        all_prelude_source()
    );
    let result = with_active_store(store_for(Path::new("/workspace"), ""), || {
        eval_prelude_source_to_repr(source)
    })
    .1
    .unwrap();
    let result: serde_json::Value = serde_json::from_str(&result).unwrap();
    for (index, kind) in ["rust_library", "rust_test", "rust_proc_macro", "rust_test"]
        .iter()
        .enumerate()
    {
        let builtin = if index == 3 {
            vec!["--extern", "proc_macro"]
        } else {
            vec![]
        };
        let configured = [
            "--cfg",
            "tokio_unstable",
            "-C",
            "target-feature=-crt-static",
        ];
        let expected = [builtin.as_slice(), configured.as_slice()].concat();
        assert_eq!(result[0][index][0], *kind);
        assert_eq!(result[0][index][1], serde_json::json!(expected));
        assert_eq!(result[0][index][2], expected.join("\x1f"));
        assert_eq!(result[0][index][3], serde_json::json!(configured));
        assert_eq!(result[1][index][3], serde_json::json!([]));
        if index >= 2 {
            assert_eq!(result[1][index][1], serde_json::json!(builtin));
        } else {
            assert_eq!(result[1][index][1], result[0][index][1]);
        }
    }
}

#[test]
fn cargo_rustflags_cfg_probe_uses_initial_flags_and_repeats_once() {
    let source = format!(
        r#"{}
def host_env(name, default = ""):
    return default
def _rustc_toolchain(target):
    return ("rustc", "identity", "x86_64-unknown-linux-gnu")
probes = []
def host_command(argv):
    probes.append(argv)
    return "seed\n" if "seed" in argv else ""
ctx = {{"label": {{"id": "cargo"}}, "attr": {{}}, "files": {{".cargo/config.toml": '''[build]
rustflags = ["--cfg", "seed"]
[target.'cfg(seed)']
rustflags = ["--cfg", "seed", "--cfg", "selected"]
'''}}}}
flags = _cargo_config_rustflags(ctx)
result = repr([flags["target"], probes])
"#,
        all_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        r#"[["--cfg", "seed", "--cfg", "selected"], [["rustc", "--print", "cfg", "--cfg", "seed"], ["rustc", "--print", "cfg", "--cfg", "seed", "--cfg", "selected"]]]"#
    );
}
