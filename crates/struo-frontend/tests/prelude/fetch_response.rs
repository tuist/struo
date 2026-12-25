use super::*;

fn declaration(arguments: &str) -> (AnalysisStore, starlark::Result<()>) {
    let workspace = TempDir::new().unwrap();
    let store = store_for(workspace.path(), "metadata");
    with_active_store(store, || {
        Module::with_temp_heap(|module| {
            let ast = AstModule::parse(
                "response.star",
                format!("fetch_response({arguments})"),
                &Dialect::Standard,
            )?;
            Evaluator::new(&module).eval_module(ast, &globals_for_prelude())?;
            Ok(())
        })
    })
}

#[test]
fn metadata_response_declares_source_policy_without_reading_the_host() {
    let (store, result) = declaration(
        r#"url = "https://example.invalid/metadata?format=1", destination = "out/metadata",
        trust_identity = "public-key-v2", refresh_identity = "generation-3", max_bytes = 4096,
        allow_not_found = True, authorization_env = "NOT_PRESENT",
        capture_errors = True, follow_redirects = True,
        request_headers = {"accept": "application/example+json"},
        response_headers = ["link", "content-type", "link"],
        integrity = {"sha256": "ab" * 32}"#,
    );
    result.unwrap();
    assert_eq!(store.actions.len(), 1);
    let action = &store.actions[0];
    assert!(action.cacheable);
    assert_eq!(action.outputs, ["out/metadata"]);
    assert!(action.inputs.is_empty());
    assert!(store.observations.entries().is_empty());
    let operation = serde_json::to_value(action.operation.as_ref().unwrap()).unwrap();
    assert_eq!(operation["kind"], "fetch_response");
    assert_eq!(
        operation["url"],
        "https://example.invalid/metadata?format=1"
    );
    assert_eq!(operation["trust_identity"], "public-key-v2");
    assert_eq!(operation["refresh_identity"], "generation-3");
    assert_eq!(operation["max_bytes"], 4096);
    assert_eq!(operation["allow_not_found"], true);
    assert_eq!(operation["capture_errors"], true);
    assert_eq!(operation["follow_redirects"], true);
    assert_eq!(operation["authorization_env"], "NOT_PRESENT");
    assert_eq!(
        operation["request_headers"],
        serde_json::json!({"accept": "application/example+json"})
    );
    assert_eq!(
        operation["response_headers"],
        serde_json::json!(["content-type", "link"])
    );
}

#[test]
fn git_reference_response_declares_transport_without_host_work() {
    for url in [
        "git+file:///missing/repository",
        "git+https://example.invalid/repository",
    ] {
        let (store, result) = declaration(&format!("url = {url:?}, destination = 'out/refs', trust_identity = 'public', refresh_identity = 'first', max_bytes = 8192"));
        result.unwrap();
        assert_eq!(store.actions.len(), 1);
        assert!(store.observations.entries().is_empty());
    }
    for policy in [
        "allow_not_found = True",
        "capture_errors = True",
        "follow_redirects = True",
        "authorization_env = 'TOKEN'",
        "integrity = {'sha256': 'ab' * 32}",
    ] {
        let (store, result) = declaration(&format!("url = 'git+file:///missing/repository', destination = 'out/refs', trust_identity = 'public', refresh_identity = 'first', max_bytes = 8192, {policy}"));
        assert!(result.is_err(), "{policy}");
        assert!(store.actions.is_empty());
    }
}

#[test]
fn git_revision_response_retains_expression_and_rejects_invalid_protocol_options() {
    let (store, result) = declaration("url = 'git+https://example.invalid/repository', git_revision = 'origin/main~1', destination = 'out/revision', trust_identity = 'public', refresh_identity = 'first', max_bytes = 65");
    result.unwrap();
    let operation = serde_json::to_value(store.actions[0].operation.as_ref().unwrap()).unwrap();
    assert_eq!(operation["git_revision"], "origin/main~1");
    assert!(store.observations.entries().is_empty());
    let (store, result) = declaration("url = 'git+https://example.invalid/repository', git_revision = 'AbCd~1', git_object_prefix = True, destination = 'out/revision', trust_identity = 'public', refresh_identity = 'first', max_bytes = 65");
    result.unwrap();
    let operation = serde_json::to_value(store.actions[0].operation.as_ref().unwrap()).unwrap();
    assert_eq!(operation["git_object_prefix"], true);
    for revision in ["", "abc", "HEAD", "zabc", &"a".repeat(65)] {
        let (_, result) = declaration(&format!("url = 'git+https://example.invalid/repository', git_revision = {revision:?}, git_object_prefix = True, destination = 'out/revision', trust_identity = 'public', refresh_identity = 'first', max_bytes = 65"));
        assert!(result.is_err(), "accepted prefix {revision:?}");
    }
    let (_, result) = declaration("url = 'git+https://example.invalid/repository', git_object_prefix = True, destination = 'out/revision', trust_identity = 'public', refresh_identity = 'first', max_bytes = 65");
    assert!(result.is_err());
    for (url, expression) in [
        ("https://example.invalid/repository", "main"),
        ("git+https://example.invalid/repository", "--help"),
        ("git+https://example.invalid/repository", "HEAD:source"),
        ("git+https://example.invalid/repository", ""),
    ] {
        let (store, result) = declaration(&format!("url = {url:?}, git_revision = {expression:?}, destination = 'out/revision', trust_identity = 'public', refresh_identity = 'first', max_bytes = 65"));
        assert!(result.is_err());
        assert!(store.actions.is_empty());
    }
}

#[test]
fn metadata_response_rejects_unsafe_or_unbounded_declarations() {
    for changed in [
        "url = 'https://user:secret@example.test/data'",
        "url = 'https://example.test/data#fragment'",
        "url = 'ftp://example.test/data'",
        "destination = '../escape'",
        "destination = ''",
        "trust_identity = ''",
        "refresh_identity = ''",
        "max_bytes = 0",
        "max_bytes = -1",
        "authorization_env = ''",
    ] {
        let mut arguments = BTreeMap::from([
            ("url", "url = 'https://example.test/data'"),
            ("destination", "destination = 'out/response'"),
            ("trust_identity", "trust_identity = 'public'"),
            ("refresh_identity", "refresh_identity = 'generation'"),
            ("max_bytes", "max_bytes = 4096"),
        ]);
        arguments.insert(changed.split('=').next().unwrap().trim(), changed);
        let (store, result) = declaration(&arguments.into_values().collect::<Vec<_>>().join(", "));
        assert!(result.is_err(), "{changed}");
        assert!(store.actions.is_empty(), "{changed}");
    }
}

// A network fetch's reservation only gates how many run at once, so a target
// kind can declare a small one for small responses. It never holds a CPU slot.
#[test]
fn network_fetches_reserve_the_memory_their_kind_declares() {
    let (store, result) = declaration(
        r#"url = "https://example.invalid/index", destination = "out/index",
        trust_identity = "t", refresh_identity = "r", max_bytes = 4096, memory_bytes = 65536"#,
    );
    result.unwrap();
    assert_eq!(
        store.actions[0].resources,
        struo_foundation::ResourceRequest::network(65536)
    );
    let (store, result) = declaration(
        r#"url = "https://example.invalid/index", destination = "out/index",
        trust_identity = "t", refresh_identity = "r", max_bytes = 4096"#,
    );
    result.unwrap();
    assert_eq!(
        store.actions[0].resources,
        struo_foundation::ResourceRequest::default()
    );
    for memory in ["0", "-1"] {
        let (_, result) = declaration(&format!(
            r#"url = "https://example.invalid/index", destination = "out/index",
            trust_identity = "t", refresh_identity = "r", max_bytes = 4096, memory_bytes = {memory}"#
        ));
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("fetch_response memory_bytes must be positive"),
            "memory_bytes = {memory}"
        );
    }

    let workspace = TempDir::new().unwrap();
    let (store, result) = with_active_store(store_for(workspace.path(), "archive"), || {
        Module::with_temp_heap(|module| {
            let ast = AstModule::parse(
                "download.star",
                format!(
                    r#"download(urls = ["https://example.invalid/a.tgz"], destination = "out/a",
                    integrity = {{"sha256": "{}"}}, extract = "tar.gz", memory_bytes = 1048576)"#,
                    "ab".repeat(32)
                ),
                &Dialect::Standard,
            )?;
            Evaluator::new(&module).eval_module(ast, &globals_for_prelude())?;
            starlark::Result::Ok(())
        })
    });
    result.unwrap();
    assert_eq!(
        store.actions[0].resources,
        struo_foundation::ResourceRequest::network(1_048_576)
    );
}

// The default estimate admitted only about 42 crate downloads at once on a
// 16 GB host, so a cold build waited on downloads queued behind each other.
#[test]
fn cargo_registry_fetches_declare_estimates_that_keep_their_bounds() {
    let source = format!(
        r#"{prelude}
_cargo_registry_metadata_impl({{"label": {{"id": "index"}}, "attr": {{"url": "https://index.crates.io/3/l/log"}}}})
_cargo_source_impl({{"label": {{"id": "source"}}, "attr": {{"url": "https://static.crates.io/crates/log/0.4.0/download", "checksum": "{checksum}"}}}})
result = repr("ok")
"#,
        prelude = all_prelude_source(),
        checksum = "ab".repeat(32),
    );
    let workspace = TempDir::new().unwrap();
    let (store, result) = with_active_store(store_for(workspace.path(), "index"), || {
        eval_prelude_source_to_repr(source)
    });
    assert_eq!(result.unwrap(), r#""ok""#);
    let memory = |kind: &str| {
        store
            .actions
            .iter()
            .find(|action| {
                serde_json::to_value(action.operation.as_ref().unwrap()).unwrap()["kind"] == kind
            })
            .unwrap()
            .resources
            .clone()
    };
    // A fetch buffers at most a sixteenth of its reservation: 8 MiB here.
    assert_eq!(
        memory("fetch_response"),
        struo_foundation::ResourceRequest::network(128 * 1024 * 1024)
    );
    assert_eq!(
        memory("download"),
        struo_foundation::ResourceRequest::network(64 * 1024 * 1024)
    );
}
