use super::*;

#[test]
fn bind_permission_requires_confined_discovery() {
    let temporary = TempDir::new().unwrap();
    let (_, result) = with_active_store(store_for(temporary.path(), ""), || {
        run("host_command([\"/bin/true\"], allow_network_bind = True)")
    });
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("allow_network_bind requires read_only_workspace"));
}

#[test]
fn read_only_stdout_caching_requires_explicit_bounded_capture() {
    let tmp = TempDir::new().unwrap();
    let capture = r#"run_action(argv = ["tool"], sandbox = "read-only-workspace", network = "deny", cacheable = True, inputs = ["src"], toolchain_identity = "v1", stdout = ".struo/out/result", outputs = [".struo/out/result"])"#;
    for (from, to) in [
        ("cacheable = True, ", ""),
        ("deny", "bind-only"),
        ("[\"src\"]", "[]"),
        ("v1", ""),
        ("argv", "track_reads = True, argv"),
        ("argv", "rewritten_inputs = [\"src\"], argv"),
        (
            "[\".struo/out/result\"]",
            "[\".struo/out/result\", \".struo/out/other\"]",
        ),
    ] {
        let (_, result) =
            with_active_store(
                store_for(tmp.path(), ""),
                || run(&capture.replace(from, to)),
            );
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("read-only-workspace"),
            "{from}"
        );
    }
    let (store, result) = with_active_store(store_for(tmp.path(), ""), || run(capture));
    result.unwrap();
    assert!(store.actions[0].cacheable);
}

#[test]
fn original_path_read_only_actions_require_owned_outputs() {
    let tmp = TempDir::new().unwrap();
    for policy in ["deny", "bind-only"] {
        let store = store_for(tmp.path(), "package");
        let (store, ()) = with_active_store(store, || {
            run(&format!(r#"run_action(argv = ["tool"], cacheable = False, network = "{policy}", sandbox = "read-only-workspace", stdout = ".struo/out/metadata", outputs = [".struo/out/metadata"])"#)).unwrap();
        });
        assert_eq!(store.actions.len(), 1);
        assert_eq!(store.actions[0].network.as_deref(), Some(policy));
        assert_eq!(
            store.actions[0].sandbox.as_deref(),
            Some("read-only-workspace")
        );
    }
    for extra in [
        "cacheable = True, network = \"deny\"",
        "cacheable = False, network = \"unrestricted\"",
        "cacheable = False, network = \"deny\", outputs = [\"source\"]",
        "cacheable = False, network = \"deny\", clean_paths = [\"source\"]",
        "cacheable = False, network = \"deny\", create_dirs = [\"scratch\"]",
        "cacheable = False, network = \"deny\", inherit_parent_env = True",
        "cacheable = False, network = \"deny\", intermediate = True",
        "cacheable = True, network = \"bind-only\"",
        "cacheable = False, network = \"bind-only\", outputs = [\"source\"]",
        "cacheable = False, network = \"bind-only\", stdout = \"source\", outputs = [\"source\"]",
    ] {
        let source =
            format!("run_action(argv = [\"tool\"], sandbox = \"read-only-workspace\", {extra})");
        let error = run(&source).unwrap_err().to_string();
        assert!(error.contains("read-only-workspace"), "{extra}: {error}");
    }
    for sandbox in ["off", "inputs", "copied-inputs"] {
        let source = format!(
            r#"run_action(argv = ["tool"], cacheable = False, network = "bind-only", sandbox = "{sandbox}")"#
        );
        let error = run(&source).unwrap_err().to_string();
        assert!(error.contains("read-only-workspace"), "{sandbox}: {error}");
    }
}

#[test]
fn private_paths_and_pipe_overlaps_are_validated_before_execution() {
    let temporary = TempDir::new().unwrap();
    let (store, result) = with_active_store(store_for(temporary.path(), ""), || {
        run(
            r#"run_action(argv = ["tool", private_path("work")], env = {"ROOT": private_path("")}, cwd = private_path("work"), cacheable = False, network = "deny", sandbox = "read-only-workspace", outputs = [".struo/out/tree"])"#,
        )
    });
    result.unwrap();
    assert_eq!(store.actions.len(), 1);
    assert_eq!(
        store.actions[0].cwd.as_deref(),
        Some("{{struo.private_root}}/work")
    );
    for source in [
        "run_action(argv = ['tool'], env = {'ROOT': private_path('work')})",
        "run_action(argv = ['tool'], cwd = private_path('work'))",
        "host_command(['/bin/true', private_path('work')])",
        "private_path('../escape')",
        "private_path('/absolute')",
        "run_action(argv = ['tool'], cacheable = False, network = 'deny', sandbox = 'read-only-workspace', outputs = ['.struo/out/tree', '.struo/out/tree/log'], stdout = '.struo/out/tree/log')",
        "run_action(argv = ['tool'], cacheable = False, network = 'deny', sandbox = 'read-only-workspace', outputs = ['.struo/out/tree', '.struo/out/tree/log'], stdout = '.struo/out/tree')",
    ] {
        let (_, result) = with_active_store(store_for(temporary.path(), ""), || run(source));
        assert!(result.is_err(), "accepted {source}");
    }
}
