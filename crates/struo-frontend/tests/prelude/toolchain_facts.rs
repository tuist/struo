use super::*;

const MANIFEST: &str = r#"
toolchain(
    name = "compiler-12",
    family = "fixture",
    select = {"version": "26.4", "build": "12.4.1"},
    platforms = ["linux-x86_64"],
    components = ["cross-arm64"],
    facts = "toolchains/compiler-12.facts.json",
)
"#;

fn digest(value: &serde_json::Value) -> String {
    struo_frontend::canonical_sha256(value)
}

fn sealed(mut record: serde_json::Value) -> String {
    record.as_object_mut().unwrap().remove("digest");
    let sum = digest(&record);
    record["digest"] = sum.into();
    serde_json::to_string_pretty(&record).unwrap()
}

fn valid_record(sidecar: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "format": 1,
        "family": "fixture",
        "schema": "struo.fixture.facts.v2",
        "selector": {"version": "26.4", "build": "12.4.1"},
        "platforms": ["linux-x86_64"],
        "components": ["cross-arm64"],
        "variants": {"linux-x86_64": {"record": {"cc": {"root": "install", "path": "bin/cc"}}}},
        "sidecars": [{"name": "modules", "path": "compiler-12.modules.json", "sha256": digest(sidecar)}],
    })
}

fn workspace(manifest: &str, record: Option<String>, sidecar: Option<&str>) -> TempDir {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("struo.star"), manifest).unwrap();
    std::fs::create_dir_all(workspace.path().join("toolchains")).unwrap();
    if let Some(record) = record {
        std::fs::write(
            workspace.path().join("toolchains/compiler-12.facts.json"),
            record,
        )
        .unwrap();
    }
    if let Some(sidecar) = sidecar {
        std::fs::write(
            workspace.path().join("toolchains/compiler-12.modules.json"),
            sidecar,
        )
        .unwrap();
    }
    workspace
}

fn facts(workspace: &Path, call: &str) -> std::result::Result<String, String> {
    let (_, result) = with_active_store(store_for(workspace, ""), || {
        eval_prelude_source_to_repr(format!("result = repr({call})"))
    });
    result
}

const CALL: &str = "toolchain_facts('fixture', schema = 'struo.fixture.facts.v2', reads = ['struo.fixture.facts.v1'])";

#[test]
fn toolchain_facts_is_none_without_an_instance() {
    let workspace = workspace("", None, None);
    assert_eq!(facts(workspace.path(), CALL).unwrap(), "None");
}

#[test]
fn toolchain_facts_returns_the_verified_record_and_sidecars() {
    let sidecar = serde_json::json!({"core": ["base"]});
    // Pretty printing with CRLF line endings must not change the digest.
    let text = serde_json::to_string_pretty(&sidecar)
        .unwrap()
        .replace('\n', "\r\n");
    let workspace = workspace(MANIFEST, Some(sealed(valid_record(&sidecar))), Some(&text));
    let result = facts(
        workspace.path(),
        &format!("[{CALL}['instance'], {CALL}['sidecars']['modules']['core'], {CALL}['variants']['linux-x86_64']['record']['cc']['path']]"),
    )
    .unwrap();
    assert!(
        result.contains("compiler-12") && result.contains("base") && result.contains("bin/cc"),
        "{result}"
    );
}

#[test]
fn toolchain_facts_rejects_records_that_do_not_match() {
    let sidecar = serde_json::json!({"core": []});
    let sidecar_text = sidecar.to_string();
    let mut tampered =
        serde_json::from_str::<serde_json::Value>(&sealed(valid_record(&sidecar))).unwrap();
    tampered["schema"] = "struo.fixture.facts.v1".into();
    let mut other_select = valid_record(&sidecar);
    other_select["selector"]["build"] = "12.4.9".into();
    let mut newer = valid_record(&sidecar);
    newer["format"] = 2.into();
    let mut unknown_schema = valid_record(&sidecar);
    unknown_schema["schema"] = "struo.fixture.facts.v0".into();
    for (record, sidecar, needle) in [
        (None, Some(sidecar_text.as_str()), "toolchain_facts_stale"),
        (
            Some(tampered.to_string()),
            Some(sidecar_text.as_str()),
            "does not match its `digest`",
        ),
        (
            Some(sealed(other_select)),
            Some(sidecar_text.as_str()),
            "different `select`",
        ),
        (
            Some(sealed(newer)),
            Some(sidecar_text.as_str()),
            "toolchain_facts_unsupported",
        ),
        (
            Some(sealed(unknown_schema)),
            Some(sidecar_text.as_str()),
            "has schema",
        ),
        (
            Some(sealed(valid_record(&sidecar))),
            None,
            "which is missing",
        ),
        (
            Some(sealed(valid_record(&sidecar))),
            Some("{\"core\": [\"Changed\"]}"),
            "do not match its digest",
        ),
    ] {
        let workspace = workspace(MANIFEST, record, sidecar);
        let error = facts(workspace.path(), CALL).unwrap_err();
        assert!(error.contains(needle), "{needle}: {error}");
        if needle != "toolchain_facts_unsupported" {
            assert!(
                error.contains("struo edit refresh-toolchain-facts compiler-12"),
                "{error}"
            );
        }
    }
}

#[test]
fn toolchain_facts_accepts_an_older_readable_schema() {
    let sidecar = serde_json::json!({});
    let mut record = valid_record(&sidecar);
    record["schema"] = "struo.fixture.facts.v1".into();
    let workspace = workspace(MANIFEST, Some(sealed(record)), Some(&sidecar.to_string()));
    assert!(facts(workspace.path(), &format!("{CALL}['schema']"))
        .unwrap()
        .contains("v1"));
}

#[test]
fn toolchain_facts_names_instances_when_selection_is_ambiguous() {
    let manifest = format!(
        "{MANIFEST}toolchain(name = \"compiler-13\", family = \"fixture\", facts = \"toolchains/compiler-13.facts.json\")\n"
    );
    let workspace = workspace(&manifest, None, None);
    let error = facts(workspace.path(), CALL).unwrap_err();
    assert!(
        error.contains("`compiler-12`, `compiler-13`") && error.contains("default = True"),
        "{error}"
    );
    let error = facts(
        workspace.path(),
        "toolchain_facts('fixture', schema = 'x', instance = 'missing')",
    )
    .unwrap_err();
    assert!(
        error.contains("no `toolchain(name = \"missing\")`"),
        "{error}"
    );
}
