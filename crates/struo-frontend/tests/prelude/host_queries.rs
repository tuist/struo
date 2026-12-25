use super::*;

#[test]
fn optional_host_reads_enforce_byte_limits_without_truncating_utf8() {
    let workspace = TempDir::new().unwrap();
    let path = workspace.path().join("metadata.json");
    std::fs::write(&path, "éx").unwrap();
    for (limit, expected) in [(2, serde_json::Value::Null), (3, serde_json::json!("éx"))] {
        let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
            eval_prelude_source_to_repr(format!(
                "result = json_encode(host_file_read({:?}, max_bytes = {limit}, capture_errors = True, optional = True)['value'])",
                path.to_str().unwrap(),
            ))
        });
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&result.unwrap()).unwrap(),
            expected
        );
    }
}

#[test]
fn bounded_directory_queries_report_truncation_and_revalidate_the_same_bound() {
    use struo_frontend::analysis::{receipt_observation_holds, Observation};

    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("a"), "").unwrap();
    std::fs::write(workspace.path().join("b"), "").unwrap();
    for (limit, expected_len, expected_complete) in
        [(0, 0, false), (1, 1, false), (2, 2, true), (3, 2, true)]
    {
        let (store, result) = with_active_store(store_for(workspace.path(), ""), || {
            eval_prelude_source_to_repr(format!(
                "listing = host_read_dir({:?}, max_entries = {limit})\nresult = json_encode([len(listing['entries']), listing['complete']])",
                workspace.path().to_str().unwrap(),
            ))
        });
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&result.unwrap()).unwrap(),
            serde_json::json!([expected_len, expected_complete]),
        );
        let observation = store
            .observations
            .entries()
            .iter()
            .find(|entry| matches!(entry, Observation::ReadDir { .. }))
            .unwrap();
        assert_eq!(receipt_observation_holds(observation), expected_complete);
        std::fs::write(workspace.path().join("c"), "").unwrap();
        assert!(!receipt_observation_holds(observation));
        std::fs::remove_file(workspace.path().join("c")).unwrap();
    }
}

#[test]
fn private_empty_file_requires_confined_execution() {
    let workspace = TempDir::new().unwrap();
    for sandbox in ["off", "read-only-workspace"] {
        let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
            eval_prelude_source_to_repr(format!(
                "run_action(argv = ['cat', private_empty_file()], env = {{'INPUT': private_empty_file()}}, sandbox = {sandbox:?}, network = 'deny', cacheable = False)\nresult = 'accepted'"
            ))
        });
        if sandbox == "off" {
            assert!(result
                .unwrap_err()
                .contains("private paths require read-only-workspace"));
        } else {
            assert_eq!(result.unwrap(), "accepted");
        }
    }
}

#[test]
fn named_environment_snapshot_supplies_a_source_publication_precondition() {
    let raw = std::env::var_os("PATH");
    let state = raw
        .as_ref()
        .map_or(struo_foundation::SourceState::Absent, |value| {
            struo_foundation::SourceState::of_bytes(value.as_encoded_bytes())
        });
    let expected =
        serde_json::json!({"state": state, "value": raw.as_ref().and_then(|value| value.to_str())});
    let workspace = TempDir::new().unwrap();
    let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(format!(
            "snapshot = host_env_snapshot('PATH', include_value = True)\nresult = 'ok' if snapshot == json_decode({:?}) else repr(snapshot)",
            expected.to_string(),
        ))
    });
    assert_eq!(result.unwrap(), "ok");
}

#[test]
fn compiler_runtime_keeps_only_program_directories_with_compiler_passes() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path().canonicalize().unwrap();
    let passes = root.join("passes");
    let include = root.join("include");
    std::fs::create_dir_all(&passes).unwrap();
    std::fs::create_dir_all(&include).unwrap();
    std::fs::write(passes.join("cc1"), "").unwrap();
    // A clang-like driver lists the default program path among its programs.
    let source = format!(
        r##"{prelude}
def host_cached_command(argv, inputs, env = None, cwd = None, check = True, identity = None, files = None, merge_stderr = False):
    if argv[1] == "-print-search-dirs":
        return "programs: =/usr/bin:/bin:{passes}\nlibraries: =/usr/lib\n"
    if argv[1].startswith("-print-file-name="):
        return argv[1].removeprefix("-print-file-name=") + "\n"
    return "#include <...> search starts here:\n {include}\nEnd of search list.\n"
result = json_encode(_c_compiler_runtime_dirs("cc"))
"##,
        prelude = all_prelude_source(),
        passes = passes.display(),
        include = include.display(),
    );
    let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&result.unwrap()).unwrap(),
        serde_json::json!([
            format!("{}/", include.display()),
            format!("{}/", passes.display())
        ]),
    );
}
