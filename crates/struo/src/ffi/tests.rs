use super::*;

fn response_json(response: *mut c_char) -> serde_json::Value {
    let json = unsafe { CStr::from_ptr(response).to_string_lossy().into_owned() };
    struo_string_free(response);
    serde_json::from_str(&json).unwrap()
}

#[test]
fn version_returns_owned_string() {
    let response = struo_version();
    let version = unsafe { CStr::from_ptr(response).to_string_lossy().into_owned() };
    struo_string_free(response);

    assert_eq!(version, env!("CARGO_PKG_VERSION"));
}

#[test]
fn digest_bytes_returns_json_response() {
    let response = struo_digest_bytes(b"hello".as_ptr(), 5);
    let json = response_json(response);

    assert_eq!(json["status"], "ok");
    assert_eq!(json["value"], Digest::of_bytes(b"hello").to_hex());
}

#[test]
fn digest_bytes_rejects_null_pointer_with_non_zero_length() {
    let response = struo_digest_bytes(std::ptr::null(), 1);
    let json = response_json(response);

    assert_eq!(json["status"], "error");
    assert_eq!(json["message"], "data cannot be null when len is non-zero");
}

#[test]
fn action_key_matches_rust_builder() {
    let request = serde_json::json!({
        "namespace": "compile",
        "inputs": [
            {"kind": "bytes", "label": "tool", "bytes": [115, 119, 105, 102, 116, 99]},
            {"kind": "digest", "label": "source", "digest": Digest::of_bytes(b"source").to_hex()}
        ]
    })
    .to_string();
    let response = struo_action_key_json(CString::new(request).unwrap().as_ptr());
    let json = response_json(response);
    let mut expected = ActionKeyBuilder::new("compile");
    expected
        .push_bytes("tool", "swiftc")
        .push_digest("source", Digest::of_bytes(b"source"));

    assert_eq!(json["status"], "ok");
    assert_eq!(json["value"], expected.finish().to_hex());
}

#[test]
fn cache_request_rejects_invalid_utf8() {
    let request = [0xff, 0x00];
    let response = struo_cache_put_blob_json(request.as_ptr().cast());
    let json = response_json(response);

    assert_eq!(json["status"], "error");
    assert_eq!(
        json["message"],
        "request_json must use Unicode Transformation Format, 8-bit"
    );
}

#[test]
fn raw_strings_with_interior_null_bytes_return_error_json() {
    let response = string_to_raw("before\0after");
    let value = unsafe { CStr::from_ptr(response).to_string_lossy().into_owned() };
    struo_string_free(response);

    assert_eq!(value, RESPONSE_SERIALIZATION_ERROR);
}

#[test]
fn put_blob_returns_digest() {
    let _env_lock = crate::TEST_ENV_LOCK.lock().unwrap();
    let tmp = tempfile::TempDir::new().unwrap();
    std::env::set_var("XDG_CACHE_HOME", tmp.path());
    let request = serde_json::json!({
        "bytes": [104, 101, 108, 108, 111]
    })
    .to_string();

    let response = struo_cache_put_blob_json(CString::new(request).unwrap().as_ptr());
    let json = response_json(response);

    assert_eq!(json["status"], "ok");
    assert_eq!(json["value"], Digest::of_bytes(b"hello").to_hex());
    std::env::remove_var("XDG_CACHE_HOME");
}

#[test]
fn explicit_root_and_file_operations_roundtrip() {
    let tmp = tempfile::TempDir::new().unwrap();
    let cache_root = tmp.path().join("cache");
    let input = tmp.path().join("input.bin");
    let output = tmp.path().join("nested/output.bin");
    std::fs::write(&input, b"file payload").unwrap();
    let put_request = serde_json::json!({
        "local_cache_root": cache_root,
        "path": input
    })
    .to_string();

    let put = response_json(struo_cache_put_file_json(
        CString::new(put_request).unwrap().as_ptr(),
    ));
    let get_request = serde_json::json!({
        "local_cache_root": tmp.path().join("cache"),
        "digest": put["value"],
        "path": output
    })
    .to_string();
    let get = response_json(struo_cache_get_blob_to_file_json(
        CString::new(get_request).unwrap().as_ptr(),
    ));

    assert_eq!(put["status"], "ok");
    assert_eq!(get["status"], "ok");
    assert_eq!(get["value"], 12);
    assert_eq!(
        std::fs::read(tmp.path().join("nested/output.bin")).unwrap(),
        b"file payload"
    );
}

#[test]
fn cache_selection_rejects_two_roots() {
    let request = serde_json::json!({
        "local_cache_root": "/tmp/local",
        "workspace_root": "/tmp/workspace",
        "bytes": []
    })
    .to_string();

    let response = response_json(struo_cache_put_blob_json(
        CString::new(request).unwrap().as_ptr(),
    ));

    assert_eq!(response["status"], "error");
    assert!(response["message"]
        .as_str()
        .unwrap()
        .contains("cannot be used together"));
}

#[test]
fn cache_request_rejects_malformed_json() {
    let request = CString::new("not json").unwrap();
    let response = struo_cache_put_blob_json(request.as_ptr());
    let json = response_json(response);

    assert_eq!(json["status"], "error");
    assert_eq!(json["kind"], "invalid_argument");
    assert!(!json["message"].as_str().unwrap().is_empty());
}

#[test]
fn cache_request_rejects_invalid_digest() {
    let request = serde_json::json!({
        "digest": "not-a-digest"
    })
    .to_string();

    let response = struo_cache_get_blob_json(CString::new(request).unwrap().as_ptr());
    let json = response_json(response);

    assert_eq!(json["status"], "error");
    assert_eq!(json["message"], "invalid digest: not-a-digest");
}

#[test]
fn action_result_request_rejects_invalid_digest() {
    let request = serde_json::json!({
        "action_digest": "not-a-digest",
        "result": {
            "exit_code": 0,
            "stdout": null,
            "stderr": null,
            "outputs": {}
        }
    })
    .to_string();

    let response = struo_cache_put_action_result_json(CString::new(request).unwrap().as_ptr());
    let json = response_json(response);

    assert_eq!(json["status"], "error");
    assert_eq!(json["message"], "invalid digest: not-a-digest");
}

#[test]
fn cache_calls_can_initialize_runtime_concurrently() {
    let _env_lock = crate::TEST_ENV_LOCK.lock().unwrap();
    let tmp = tempfile::TempDir::new().unwrap();
    std::env::set_var("XDG_CACHE_HOME", tmp.path());
    let request = CString::new(r#"{"bytes":[104,101,108,108,111]}"#).unwrap();

    std::thread::scope(|scope| {
        for _ in 0..8 {
            let request = &request;
            scope.spawn(move || {
                let json = response_json(struo_cache_put_blob_json(request.as_ptr()));
                assert_eq!(json["status"], "ok");
                assert_eq!(json["value"], Digest::of_bytes(b"hello").to_hex());
            });
        }
    });

    std::env::remove_var("XDG_CACHE_HOME");
}

#[test]
fn a_thread_with_a_small_stack_can_open_a_workspace() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        "use_infrastructure(execution = {\"provider\": \"farm\"})\n",
    )
    .unwrap();
    let request = serde_json::json!({
        "workspace_root": root.path(),
        "digest": Digest::of_bytes(b"absent").to_hex(),
    });
    let response = std::thread::Builder::new()
        .stack_size(128 << 10)
        .spawn(move || call(struo_cache_has_blob_json, &request))
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(response["value"], false, "{response}");
}

#[test]
fn errors_tell_missing_content_from_a_wrong_request() {
    let root = tempfile::tempdir().unwrap();
    let kind = |function, request: serde_json::Value| call(function, &request)["kind"].clone();
    let cas = root.path().join("cas");
    let absent = Digest::of_bytes(b"absent").to_hex();
    assert_eq!(
        kind(
            struo_cache_get_blob_json,
            serde_json::json!({"local_cache_root": cas, "digest": absent}),
        ),
        "not_found"
    );
    assert_eq!(
        kind(
            struo_cache_get_blob_json,
            serde_json::json!({"local_cache_root": cas, "digest": "nope"}),
        ),
        "invalid_digest"
    );
    let action = serde_json::json!({"argv": ["true"]});
    assert_eq!(
        kind(
            struo_compute_submit_json,
            serde_json::json!({"local_cache_root": cas, "action": action}),
        ),
        "invalid_argument"
    );
    assert_eq!(
        kind(
            struo_compute_submit_json,
            serde_json::json!({"workspace_root": root.path(), "action": action}),
        ),
        "misconfigured"
    );
}

fn call(
    function: extern "C" fn(*const c_char) -> *mut c_char,
    request: &serde_json::Value,
) -> serde_json::Value {
    let request = CString::new(request.to_string()).unwrap();
    response_json(function(request.as_ptr()))
}

#[test]
fn compute_runs_an_action_through_submit_and_wait() {
    let root = tempfile::tempdir().unwrap();
    let cache_root = root.path().join("cas");
    let input = root.path().join("input.txt");
    std::fs::write(&input, "hello\n").unwrap();
    let put = call(
        struo_cache_put_tree_json,
        &serde_json::json!({"local_cache_root": cache_root, "path": input}),
    );
    let digest = digest_from_hex(put["value"].as_str().unwrap()).unwrap();
    let submit = |command: &str, policy: &str| {
        call(
            struo_compute_submit_json,
            &serde_json::json!({
                "local_cache_root": cache_root,
                "state_root": root.path().join("state"),
                "pool": [{"provider": "here", "executor": "local"}],
                "action": {
                    "argv": ["/bin/sh", "-c", command],
                    "env": {"PATH": "/usr/bin:/bin"},
                    "inputs": {"input.txt": digest.to_hex()},
                    "outputs": ["result.txt"],
                    "timeout_ms": 60_000,
                    "cache_policy": policy,
                },
            }),
        )
    };

    let submitted = submit("tr a-z A-Z < input.txt > result.txt", "read_write");
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let operation = submitted["value"]["operation"].clone();
    let done = loop {
        let state = call(
            struo_operation_wait_json,
            &serde_json::json!({"operation": operation, "timeout_ms": 1_000}),
        );
        assert_eq!(state["status"], "ok", "{state}");
        if state["value"]["state"] != "running" {
            break state["value"].clone();
        }
    };
    let forgotten = call(
        struo_operation_wait_json,
        &serde_json::json!({"operation": operation}),
    );

    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["placement"], "here");
    assert_eq!(done["result"]["exit_code"], 0);
    let output =
        digest_from_hex(done["result"]["outputs"]["result.txt"].as_str().unwrap()).unwrap();
    let restored = root.path().join("restored.txt");
    let got = call(
        struo_cache_get_tree_json,
        &serde_json::json!({"local_cache_root": cache_root, "digest": output.to_hex(), "path": restored}),
    );
    assert_eq!(got["status"], "ok", "{got}");
    assert_eq!(std::fs::read_to_string(restored).unwrap(), "HELLO\n");
    assert_eq!(forgotten["status"], "error");

    let slow = submit("sleep 30", "off");
    let operation = slow["value"]["operation"].clone();
    let cancelled = call(
        struo_operation_cancel_json,
        &serde_json::json!({"operation": operation}),
    );
    assert_eq!(cancelled["value"]["state"], "cancelled", "{cancelled}");
    let after = call(
        struo_operation_wait_json,
        &serde_json::json!({"operation": operation}),
    );
    assert_eq!(
        after["status"], "error",
        "a cancelled operation was still waitable"
    );
}

#[test]
fn a_build_reports_events_and_its_outcome_through_wait() {
    let root = tempfile::tempdir().unwrap();
    let run = |command: &str| {
        let submitted = call(
            struo_build_submit_json,
            &serde_json::json!({
                "local_cache_root": root.path().join("cas"),
                "build": {
                    "root": root.path(),
                    "targets": [
                        {"kind": "genrule", "name": "hello", "outs": ["hello.txt"], "cmd": command},
                    ],
                },
            }),
        );
        assert_eq!(submitted["status"], "ok", "{submitted}");
        let mut events = Vec::new();
        loop {
            let state = call(
                struo_operation_wait_json,
                &serde_json::json!({
                    "operation": submitted["value"]["operation"],
                    "timeout_ms": 1_000,
                }),
            );
            assert_eq!(state["status"], "ok", "{state}");
            let mut state = state["value"].clone();
            if let serde_json::Value::Array(reported) = state["events"].take() {
                events.extend(reported);
            }
            if state["state"] != "running" {
                return (state, events);
            }
        }
    };

    let (built, events) = run("echo hi | tee $@");
    assert_eq!(built["state"], "built", "{built}");
    assert_eq!(built["targets"][0]["target"], "hello");
    let (path, digest) = built["targets"][0]["outputs"]
        .as_object()
        .and_then(|outputs| outputs.iter().next())
        .unwrap();
    assert_eq!(std::fs::read(root.path().join(path)).unwrap(), b"hi\n");
    assert!(digest_from_hex(digest.as_str().unwrap()).is_ok());
    let last = events
        .iter()
        .rfind(|event| event["event"] == "target_finished")
        .unwrap();
    assert_eq!(last["target"], "hello");
    assert_eq!(last["succeeded"], true);

    let (failed, _) = run("exit 3");
    assert_eq!(failed["state"], "failed", "{failed}");
    assert!(failed["failure"]["message"]
        .as_str()
        .unwrap()
        .contains("hello"));
}
