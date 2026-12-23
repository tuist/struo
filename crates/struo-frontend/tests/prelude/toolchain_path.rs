use super::*;

const MANIFEST: &str = r#"
toolchain(
    name = "compiler-12",
    family = "fixture",
    select = {"build": "12.4.1"},
    platforms = ["linux-x86_64"],
    components = ["cross-arm64"],
    facts = "toolchains/compiler-12.facts.json",
)
"#;

const INSTALL: &str = "{{struo.toolchain:compiler-12:install}}";
const SYSROOT: &str = "{{struo.toolchain:compiler-12:sysroot}}";

pub(super) fn sealed(mut record: serde_json::Value) -> String {
    record.as_object_mut().unwrap().remove("digest");
    for variant in record["variants"].as_object_mut().unwrap().values_mut() {
        let variant = variant.as_object_mut().unwrap();
        for component in variant
            .get_mut("components")
            .and_then(serde_json::Value::as_object_mut)
            .into_iter()
            .flat_map(|components| components.values_mut())
        {
            struo_frontend::seal_scope_evidence(component.as_object_mut().unwrap()).unwrap();
        }
        struo_frontend::seal_scope_evidence(variant).unwrap();
    }
    let sum = struo_frontend::canonical_sha256(&record);
    record["digest"] = sum.into();
    serde_json::to_string_pretty(&record).unwrap()
}

fn record(variant_digest: &str, version: &str) -> serde_json::Value {
    serde_json::json!({
        "format": 1,
        "family": "fixture",
        "schema": "struo.fixture.facts.v1",
        "selector": {"build": "12.4.1"},
        "platforms": ["linux-x86_64"],
        "components": ["cross-arm64"],
        "variants": {"linux-x86_64": {
            "roots": {"install": {"env": "COMPILER_HOME", "candidates": ["/opt/compiler-*"]}},
            "evidence": {"format": "v1", "roots": {"install": variant_digest}, "entries": [
                {"root": "install", "kind": "file", "path": "bin/cc"},
                {"root": "install", "kind": "tree", "path": "lib/plugins"},
                {"root": "install", "kind": "glob", "path": "lib/*.so"},
            ]},
            "components": {"cross-arm64": {
                "roots": {"sysroot": {"candidates": ["targets/arm64"]}},
                "evidence": {"format": "v1", "roots": {"sysroot": "sha256:sysroot"}, "entries": [
                    {"root": "sysroot", "kind": "tree", "path": ""},
                ]},
            }},
            "action_env": {"COMPILER_HOME": [{"root": "install"}], "COMPILER_PLUGINS": null},
            "record": {"version": version},
        }},
    })
}

fn workspace(record: &serde_json::Value) -> TempDir {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("struo.star"), MANIFEST).unwrap();
    std::fs::create_dir_all(workspace.path().join("toolchains")).unwrap();
    std::fs::write(
        workspace.path().join("toolchains/compiler-12.facts.json"),
        sealed(record.clone()),
    )
    .unwrap();
    workspace
}

fn default_workspace() -> TempDir {
    workspace(&record("sha256:install", "12.4"))
}

pub(super) fn run(
    workspace: &Path,
    source: &str,
) -> (AnalysisStore, std::result::Result<String, String>) {
    with_active_store(store_for(workspace, ""), || {
        eval_prelude_source_to_repr(format!("{source}\nresult = repr(result)"))
    })
}

const REQUIRE_SYSROOT: &str =
    "requires_toolchain = [toolchain_requirement('compiler-12', 'linux-x86_64', ['cross-arm64'])]";

#[test]
fn toolchain_paths_stay_inside_covered_evidence_and_stay_opaque() {
    let workspace = default_workspace();
    let (_, result) = run(
        workspace.path(),
        "cc = toolchain_path('compiler-12', 'install', 'bin/./cc')\n\
         lib = toolchain_path('compiler-12', 'install', 'lib/libcore.so')\n\
         linker = toolchain_path('compiler-12', 'install', 'lib/plugins/bin/ld')\n\
         result = [toolchain_path_parts(cc), toolchain_path_parts(cc.parent().join('../lib')),\n\
                   cc == toolchain_path('compiler-12', 'install', 'bin/cc'),\n\
                   is_toolchain_path(lib), is_toolchain_path('bin/cc'),\n\
                   sorted([linker, cc])[0] == cc, len({cc: 1, linker: 2})]",
    );
    assert_eq!(
        result.unwrap(),
        "[(\"compiler-12\", \"install\", \"bin/cc\"), (\"compiler-12\", \"install\", \"lib\"), True, True, False, True, 2]"
    );

    for (source, needle) in [
        (
            "toolchain_path('compiler-12', 'install', 'bin/ld')",
            "not covered by the evidence",
        ),
        (
            "toolchain_path('compiler-12', 'install', 'lib/sub/libx.so')",
            "not covered by the evidence",
        ),
        (
            "toolchain_path('compiler-12', 'missing_root', 'usr')",
            "has no root `missing_root`",
        ),
        (
            "toolchain_path('compiler-12', 'install', '../etc/passwd')",
            "leaves its root",
        ),
        (
            "toolchain_path('compiler-12', 'install', '/bin/cc')",
            "relative to their root",
        ),
        (
            "toolchain_path('other', 'install', 'usr')",
            "declared instances: compiler-12",
        ),
        (
            "toolchain_path('compiler-12', 'install', 'bin/cc') + '/x'",
            "`+` is not supported on a toolchain_path",
        ),
        (
            "'usr' in toolchain_path('compiler-12', 'install', 'bin/cc')",
            "`in` is not supported",
        ),
        (
            "toolchain_path('compiler-12', 'install', '').parent()",
            "has no parent",
        ),
    ] {
        let (_, result) = run(workspace.path(), &format!("result = {source}"));
        let error = result.unwrap_err();
        assert!(error.contains(needle), "{source}: {error}");
    }
}

#[test]
fn run_action_records_guarded_placeholders_and_the_execution_identity() {
    let workspace = default_workspace();
    let (store, result) = run(
        workspace.path(),
        &format!(
            "sysroot = toolchain_path('compiler-12', 'sysroot', '')\n\
             result = run_action(\n\
                 [toolchain_path('compiler-12', 'install', 'bin/cc'), '--sysroot', sysroot,\n\
                  toolchain_arg('-I{{}}/include', sysroot)],\n\
                 outputs = ['out/a.o', 'out/a.interface'],\n\
                 env = {{'SYSROOT': sysroot}},\n\
                 relocatable = True,\n\
                 normalize_roots = ['out/a.interface'],\n\
                 {REQUIRE_SYSROOT},\n\
             )"
        ),
    );
    result.unwrap();
    let action = &store.actions[0];
    assert_eq!(
        action.argv.to_vec(),
        [
            format!("{INSTALL}/bin/cc"),
            "--sysroot".to_string(),
            SYSROOT.to_string(),
            format!("-I{SYSROOT}/include"),
        ]
    );
    assert_eq!(action.env["SYSROOT"], SYSROOT);
    let toolchain = action.toolchain.as_ref().unwrap();
    assert!(toolchain.relocatable);
    assert_eq!(toolchain.normalize_roots, ["out/a.interface"]);
    let requirement = &toolchain.requirements[0];
    assert_eq!(requirement.components, ["cross-arm64"]);
    assert!(requirement.execution_identity.starts_with("sha256:"));
    assert_eq!(
        requirement.action_env,
        BTreeMap::from([
            ("COMPILER_HOME".to_string(), Some(INSTALL.to_string())),
            ("COMPILER_PLUGINS".to_string(), None),
        ])
    );
}

fn identity(workspace: &Path, components: &str) -> String {
    let (store, result) = run(
        workspace,
        &format!(
            "result = run_action(['true'], requires_toolchain = [toolchain_requirement('compiler-12', 'linux-x86_64', {components})])"
        ),
    );
    result.unwrap();
    store.actions[0].toolchain.as_ref().unwrap().requirements[0]
        .execution_identity
        .clone()
}

#[test]
fn execution_identity_follows_evidence_and_ignores_the_record_body() {
    let base = identity(default_workspace().path(), "[]");
    let relabelled = workspace(&record("sha256:install", "12.4-relabelled"));
    assert_eq!(
        identity(relabelled.path(), "[]"),
        base,
        "producer fields must not re-key actions"
    );
    let changed = workspace(&record("sha256:other-bytes", "12.4"));
    assert_ne!(identity(changed.path(), "[]"), base);
    assert_ne!(
        identity(default_workspace().path(), "['cross-arm64']"),
        base
    );
}

#[test]
fn run_action_rejects_toolchain_use_the_requirements_do_not_cover() {
    let workspace = default_workspace();
    let cc = "toolchain_path('compiler-12', 'install', 'bin/cc')";
    let sysroot = "toolchain_path('compiler-12', 'sysroot', '')";
    let require_none =
        "requires_toolchain = [toolchain_requirement('compiler-12', 'linux-x86_64', [])]";
    for (source, needle) in [
        (format!("run_action([{cc}])"), "does not require it"),
        (
            format!("run_action(['tool'], env = {{'TOOL': {cc}}})"),
            "does not require it",
        ),
        (
            format!("run_action(['tool', {sysroot}], {require_none})"),
            "which its requirements do not include",
        ),
        (
            format!("run_action(['-B{INSTALL}/bin/ld'], {require_none})"),
            "not covered by the evidence",
        ),
        (
            format!("run_action(['{INSTALL}/bin/cc:{SYSROOT}/lib'], {require_none})"),
            "which its requirements do not include",
        ),
        (
            format!("run_action(['tool'], env = {{'PLUGINS': '{INSTALL}/lib/../../etc'}}, {require_none})"),
            "leaves its root",
        ),
        (
            format!("run_action(['tool'], env = {{'COMPILER_HOME': '/x'}}, {require_none})"),
            "action_env controls",
        ),
        (
            format!("run_action(['tool'], outputs = ['out/a'], normalize_roots = ['out/a'], {require_none})"),
            "requires relocatable = True",
        ),
        (
            format!("run_action(['tool'], relocatable = True, normalize_roots = ['out/b'], {require_none})"),
            "must be a declared output",
        ),
        (
            "run_action(['tool'], relocatable = True)".to_string(),
            "require requires_toolchain",
        ),
        (
            "run_action(['tool'], requires_toolchain = [toolchain_requirement('compiler-12', 'windows-arm64', [])])".to_string(),
            "does not list platform `windows-arm64`",
        ),
        (
            "run_action(['tool'], requires_toolchain = [toolchain_requirement('compiler-12', 'linux-x86_64', ['cross-riscv'])])".to_string(),
            "has no component `cross-riscv`",
        ),
        (
            format!("write_path('out/a', '{INSTALL}')"),
            "cannot contain toolchain placeholders",
        ),
    ] {
        let (_, result) = run(workspace.path(), &format!("result = {source}"));
        let error = result.unwrap_err();
        assert!(error.contains(needle), "{source}: {error}");
    }
}

#[test]
fn decoders_turn_normalized_planner_output_back_into_toolchain_paths() {
    let workspace = default_workspace();
    let scanned = serde_json::json!({"modules": [format!("{SYSROOT}/include/module.map")]})
        .to_string()
        .replace('"', "\\\"");
    let (store, result) = run(
        workspace.path(),
        &format!(
            "decoded = json_decode(\"{scanned}\", toolchain_paths = True)\n\
             plist = plist_decode('<plist version=\"1.0\"><string>{SYSROOT}/share</string></plist>', toolchain_paths = True)\n\
             run_action([toolchain_arg('--map-file={{}}', decoded['modules'][0])], {REQUIRE_SYSROOT})\n\
             result = [toolchain_path_parts(decoded['modules'][0]), toolchain_path_parts(plist)]"
        ),
    );
    assert_eq!(
        result.unwrap(),
        "[(\"compiler-12\", \"sysroot\", \"include/module.map\"), (\"compiler-12\", \"sysroot\", \"share\")]"
    );
    assert_eq!(
        store.actions[0].argv.to_vec(),
        [format!("--map-file={SYSROOT}/include/module.map")]
    );

    let (_, result) = run(
        workspace.path(),
        &format!("result = json_decode('[\"{INSTALL}/bin/ld\"]', toolchain_paths = True)"),
    );
    assert!(result.unwrap_err().contains("not covered by the evidence"));
}

#[test]
fn toolchain_text_carries_paths_through_string_expansion_but_not_host_reads() {
    let workspace = default_workspace();
    let (store, result) = run(
        workspace.path(),
        &format!(
            "frameworks = toolchain_text(toolchain_path('compiler-12', 'sysroot', '').join('Library/Frameworks'))\n\
             cc = toolchain_text(toolchain_arg('--cc={{}}', toolchain_path('compiler-12', 'install', 'bin/cc')))\n\
             flags = '-F$(FRAMEWORKS) -Wl,-rpath,$(FRAMEWORKS)'.replace('$(FRAMEWORKS)', frameworks).split(' ')\n\
             run_action(flags + [cc], env = {{'SEARCH': frameworks + ':/usr/lib'}}, {REQUIRE_SYSROOT})\n\
             result = flags"
        ),
    );
    assert_eq!(
        result.unwrap(),
        format!(
            "[\"-F{SYSROOT}/Library/Frameworks\", \"-Wl,-rpath,{SYSROOT}/Library/Frameworks\"]"
        )
    );
    let action = &store.actions[0];
    assert_eq!(action.argv.to_vec()[2], format!("--cc={INSTALL}/bin/cc"));
    assert_eq!(
        action.env["SEARCH"],
        format!("{SYSROOT}/Library/Frameworks:/usr/lib")
    );

    let install = "toolchain_text(toolchain_path('compiler-12', 'install', 'bin/cc'))";
    for (source, needle) in [
        (
            format!("run_action(['-L' + toolchain_text(toolchain_path('compiler-12', 'install', '')) + '/bin/ld'], {REQUIRE_SYSROOT})"),
            "not covered by the evidence",
        ),
        (format!("host_file_exists({install})"), "known only when an action runs"),
        (format!("host_file_read({install})"), "known only when an action runs"),
        (format!("host_command(['/bin/echo', {install}])"), "known only when an action runs"),
        (format!("host_command(['/bin/true'], env = {{'CC': {install}}})"), "known only when an action runs"),
        (format!("host_read_dir({install})"), "known only when an action runs"),
        ("toolchain_text('bin/cc')".to_string(), "expects a toolchain_path or toolchain_arg"),
    ] {
        let (_, result) = run(workspace.path(), &format!("result = {source}"));
        let error = result.unwrap_err();
        assert!(error.contains(needle), "{source}: {error}");
    }
}
