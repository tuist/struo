use super::super::{
    filesystem::Directory,
    journal::{self, Active},
    prepare,
};
use super::*;

fn fixture() -> (TempDir, TempDir, SourceTransaction) {
    let workspace = TempDir::new().unwrap();
    let outputs = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("manifest"), b"inputs").unwrap();
    std::fs::write(workspace.path().join("lock"), b"old").unwrap();
    std::fs::write(outputs.path().join("new"), b"resolved").unwrap();
    let transaction = SourceTransaction {
        guards: vec![],
        directories: vec![],
        reads: vec![SourceRead {
            path: path("manifest"),
            expected: SourceState::of_bytes(b"inputs"),
            mode: None,
        }],
        updates: vec![update("lock", Some(b"old"), Some(("new", b"resolved")))],
    };
    (workspace, outputs, transaction)
}

#[tokio::test]
async fn external_read_guards_preserve_host_binding_and_reject_stale_configuration() {
    let external = TempDir::new().unwrap();
    let root = external.path().canonicalize().unwrap();
    std::fs::write(root.join("config"), b"original").unwrap();
    let (workspace, outputs, original) = fixture();
    let mut value = serde_json::to_value(&original).unwrap();
    value["guards"] = serde_json::json!([
        {"kind":"file", "root":root, "read":{"path":"config", "expected":SourceState::of_bytes(b"original")}},
        {"kind":"file", "root":root, "read":{"path":"optional/missing", "expected":SourceState::Absent}},
        {"kind":"directory", "root":root, "directory":{"path":"", "entries":["config"], "exclude":["ignored"]}},
    ]);
    let transaction =
        SourceTransaction::from_json_slice(&serde_json::to_vec(&value).unwrap()).unwrap();
    let proposal = transaction
        .check(workspace.path(), outputs.path(), &pool())
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&proposal).unwrap()["guards"],
        value["guards"]
    );
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    assert!(!workspace.path().join(".struo").exists());
    std::fs::write(root.join("ignored"), b"excluded").unwrap();
    transaction
        .check(workspace.path(), outputs.path(), &pool())
        .await
        .unwrap();
    for (name, bytes) in [("config", &b"changed"[..]), ("unexpected", &b"new"[..])] {
        std::fs::write(root.join(name), bytes).unwrap();
        assert!(transaction
            .apply(workspace.path(), outputs.path(), &pool())
            .await
            .is_err());
        assert_eq!(
            std::fs::read(workspace.path().join("lock")).unwrap(),
            b"old"
        );
        assert!(!workspace
            .path()
            .join(".struo/source-transactions/active")
            .exists());
        if name == "config" {
            std::fs::write(root.join(name), b"original").unwrap();
        }
    }
    std::fs::remove_file(root.join("unexpected")).unwrap();
    transaction
        .apply(workspace.path(), outputs.path(), &pool())
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("lock")).unwrap(),
        b"resolved"
    );
    assert_eq!(std::fs::read(root.join("config")).unwrap(), b"original");
    assert!(!root.join(".struo").exists());
}

#[tokio::test]
async fn environment_guards_preserve_presence_and_hash_raw_values() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let marker = "STRUO_SOURCE_ENV_GUARD_CHILD";
    let supplied = "STRUO_SOURCE_ENV_GUARD_VALUE";
    if std::env::var_os(marker).is_none() {
        for value in [
            None,
            Some(vec![]),
            Some(b"changed value".to_vec()),
            Some(vec![b'x', 255]),
        ] {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command.args(["--exact", "source_transaction::tests::semantic_reads::environment_guards_preserve_presence_and_hash_raw_values", "--test-threads=1"])
                .env(marker, "1").env_remove(supplied);
            if let Some(value) = value {
                command.env(supplied, std::ffi::OsString::from_vec(value));
            }
            let output = command.output().unwrap();
            assert!(output.status.success(), "{output:?}");
        }
        return;
    }
    for name in [
        supplied.to_string(),
        "PATH".to_string(),
        format!("STRUO_ABSENT_GUARD_{}", std::process::id()),
    ] {
        let (workspace, outputs, mut transaction) = fixture();
        let actual = std::env::var_os(&name).map_or(SourceState::Absent, |value| {
            SourceState::of_bytes(value.as_bytes())
        });
        let wrong = if actual == SourceState::Absent {
            SourceState::of_bytes(b"")
        } else {
            SourceState::Absent
        };
        transaction.guards = vec![SourceGuard::Environment {
            name: name.clone(),
            expected: wrong,
        }];
        assert!(transaction
            .apply(workspace.path(), outputs.path(), &pool())
            .await
            .is_err());
        assert_eq!(
            std::fs::read(workspace.path().join("lock")).unwrap(),
            b"old"
        );
        assert!(!workspace.path().join(".struo").exists());
        transaction.guards = vec![SourceGuard::Environment {
            name,
            expected: actual,
        }];
        let encoded = serde_json::to_vec(&transaction).unwrap();
        let decoded = SourceTransaction::from_json_slice(&encoded).unwrap();
        assert_eq!(decoded, transaction);
        decoded
            .apply(workspace.path(), outputs.path(), &pool())
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(workspace.path().join("lock")).unwrap(),
            b"resolved"
        );
    }
}

#[test]
fn external_guards_recheck_staged_bytes_membership_and_root_identity() {
    for mutation in [
        "bytes",
        "membership",
        "root",
        "missing",
        "symlink",
        "absence",
        "file-mode",
        "directory-mode",
    ] {
        use std::os::unix::fs::PermissionsExt;
        let (workspace, outputs, mut transaction) = fixture();
        let parent = TempDir::new().unwrap();
        let external = parent.path().join("external");
        std::fs::create_dir(&external).unwrap();
        let external = external.canonicalize().unwrap();
        std::fs::write(external.join("config"), b"original").unwrap();
        std::fs::set_permissions(
            external.join("config"),
            std::fs::Permissions::from_mode(0o640),
        )
        .unwrap();
        std::fs::set_permissions(&external, std::fs::Permissions::from_mode(0o750)).unwrap();
        transaction.guards = vec![
            SourceGuard::File {
                root: external.clone(),
                read: SourceRead {
                    path: path("config"),
                    expected: SourceState::of_bytes(b"original"),
                    mode: Some(0o640),
                },
            },
            SourceGuard::File {
                root: external.clone(),
                read: SourceRead {
                    path: path("optional"),
                    expected: SourceState::Absent,
                    mode: None,
                },
            },
            SourceGuard::Directory {
                root: external.clone(),
                directory: SourceDirectory {
                    path: path(""),
                    entries: vec!["config".into()],
                    exclude: vec![],
                    mode: Some(0o750),
                },
            },
        ];
        let root = Directory::open(workspace.path()).unwrap();
        let prepared = prepare::prepare(
            &transaction,
            &root,
            &Directory::open(outputs.path()).unwrap(),
        )
        .unwrap();
        let active = Active::create(&journal::state_directory(&root).unwrap()).unwrap();
        prepare::stage(&prepared, &active).unwrap();
        active.write_journal(&prepared.proposal).unwrap();
        match mutation {
            "bytes" => std::fs::write(external.join("config"), b"changed").unwrap(),
            "membership" => std::fs::write(external.join("added"), b"new").unwrap(),
            "absence" => std::fs::write(external.join("optional"), b"new").unwrap(),
            "file-mode" => std::fs::set_permissions(
                external.join("config"),
                std::fs::Permissions::from_mode(0o600),
            )
            .unwrap(),
            "directory-mode" => {
                std::fs::set_permissions(&external, std::fs::Permissions::from_mode(0o700))
                    .unwrap();
            }
            _ => {
                let old = parent.path().join("old-root");
                std::fs::rename(&external, &old).unwrap();
                if mutation == "root" {
                    std::fs::create_dir(&external).unwrap();
                    std::fs::write(external.join("config"), b"original").unwrap();
                    std::fs::set_permissions(
                        external.join("config"),
                        std::fs::Permissions::from_mode(0o640),
                    )
                    .unwrap();
                    std::fs::set_permissions(&external, std::fs::Permissions::from_mode(0o750))
                        .unwrap();
                } else if mutation == "symlink" {
                    std::os::unix::fs::symlink(old, &external).unwrap();
                }
            }
        }
        assert!(prepare::publish(&prepared, &active).is_err(), "{mutation}");
        assert_eq!(
            std::fs::read(workspace.path().join("lock")).unwrap(),
            b"old"
        );
        journal::rollback(&root, &active, &prepared.proposal).unwrap();
    }
}

#[tokio::test]
async fn recovery_ignores_removed_external_guard_roots() {
    for committed in [false, true] {
        let (workspace, outputs, mut transaction) = fixture();
        let external = TempDir::new().unwrap();
        let external_root = external.path().canonicalize().unwrap();
        std::fs::write(external_root.join("config"), b"original").unwrap();
        transaction.guards = vec![SourceGuard::File {
            root: external_root,
            read: SourceRead {
                path: path("config"),
                expected: SourceState::of_bytes(b"original"),
                mode: None,
            },
        }];
        let root = Directory::open(workspace.path()).unwrap();
        let prepared = prepare::prepare(
            &transaction,
            &root,
            &Directory::open(outputs.path()).unwrap(),
        )
        .unwrap();
        let active = Active::create(&journal::state_directory(&root).unwrap()).unwrap();
        prepare::stage(&prepared, &active).unwrap();
        active.write_journal(&prepared.proposal).unwrap();
        prepare::publish(&prepared, &active).unwrap();
        if committed {
            active.commit().unwrap();
        }
        external.close().unwrap();
        assert!(SourceTransaction::recover(workspace.path(), &pool())
            .await
            .unwrap());
        assert_eq!(
            std::fs::read(workspace.path().join("lock")).unwrap(),
            if committed {
                &b"resolved"[..]
            } else {
                &b"old"[..]
            }
        );
    }
}

#[cfg(not(target_vendor = "apple"))]
#[tokio::test]
async fn non_utf8_external_roots_reject_before_transaction_state() {
    use std::os::unix::ffi::OsStringExt;
    let parent = TempDir::new().unwrap();
    let root = parent
        .path()
        .join(std::ffi::OsString::from_vec(vec![b'x', 255]));
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let (workspace, outputs, mut transaction) = fixture();
    transaction.guards = vec![SourceGuard::File {
        root,
        read: SourceRead {
            path: path("optional"),
            expected: SourceState::Absent,
            mode: None,
        },
    }];
    assert!(transaction
        .check(workspace.path(), outputs.path(), &pool())
        .await
        .is_err());
    assert!(transaction
        .apply(workspace.path(), outputs.path(), &pool())
        .await
        .is_err());
    assert!(!workspace.path().join(".struo").exists());
}

#[test]
fn many_external_guards_share_one_root_under_a_low_descriptor_limit() {
    let marker = "STRUO_SOURCE_GUARD_FD_CHILD";
    if std::env::var_os(marker).is_none() {
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", "ulimit -n 128; exec \"$@\"", "sh"])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "source_transaction::tests::semantic_reads::many_external_guards_share_one_root_under_a_low_descriptor_limit", "--test-threads=1"])
            .env(marker, "1").output().unwrap();
        assert!(output.status.success(), "{output:?}");
        return;
    }
    let (workspace, outputs, mut transaction) = fixture();
    let external = TempDir::new().unwrap();
    let external = external.path().canonicalize().unwrap();
    transaction.guards = (0..300)
        .map(|index| SourceGuard::File {
            root: external.clone(),
            read: SourceRead {
                path: path(&format!("optional-{index}")),
                expected: SourceState::Absent,
                mode: None,
            },
        })
        .collect();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime
        .block_on(transaction.apply(workspace.path(), outputs.path(), &pool()))
        .unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("lock")).unwrap(),
        b"resolved"
    );
}

#[tokio::test]
async fn semantic_file_mode_changes_reject_publication_without_byte_changes() {
    use std::os::unix::fs::PermissionsExt;
    let (workspace, outputs, original) = fixture();
    let manifest = workspace.path().join("manifest");
    std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o640)).unwrap();
    let mut value = serde_json::to_value(&original).unwrap();
    value["reads"][0]["mode"] = serde_json::json!(0o640);
    let transaction =
        SourceTransaction::from_json_slice(&serde_json::to_vec(&value).unwrap()).unwrap();
    transaction
        .check(workspace.path(), outputs.path(), &pool())
        .await
        .unwrap();
    std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o750)).unwrap();
    assert!(transaction
        .check(workspace.path(), outputs.path(), &pool())
        .await
        .is_err());
    assert!(transaction
        .apply(workspace.path(), outputs.path(), &pool())
        .await
        .is_err());
    assert_eq!(std::fs::read(manifest).unwrap(), b"inputs");
    assert_eq!(
        std::fs::read(workspace.path().join("lock")).unwrap(),
        b"old"
    );
    for (expected, modes) in [
        (SourceState::of_bytes(b"inputs"), vec![0o10000]),
        (SourceState::Absent, vec![0o640]),
        (SourceState::of_bytes(b"inputs"), vec![0o750, 0o640]),
    ] {
        let mut invalid = original.clone();
        invalid.reads = modes
            .into_iter()
            .map(|mode| SourceRead {
                path: path("manifest"),
                expected,
                mode: Some(mode),
            })
            .collect();
        assert!(invalid
            .check(workspace.path(), outputs.path(), &pool())
            .await
            .is_err());
    }
}

#[tokio::test]
async fn stale_manifest_rejects_check_and_apply_with_unchanged_lock() {
    let (workspace, outputs, transaction) = fixture();
    transaction
        .check(workspace.path(), outputs.path(), &pool())
        .await
        .unwrap();
    assert!(!workspace.path().join(".struo").exists());
    std::fs::write(workspace.path().join("manifest"), b"edited").unwrap();
    assert!(transaction
        .check(workspace.path(), outputs.path(), &pool())
        .await
        .is_err());
    assert!(transaction
        .apply(workspace.path(), outputs.path(), &pool())
        .await
        .is_err());
    assert_eq!(
        std::fs::read(workspace.path().join("lock")).unwrap(),
        b"old"
    );
    assert!(!workspace
        .path()
        .join(".struo/source-transactions/active")
        .exists());
}

#[tokio::test]
async fn observed_absence_becoming_present_rejects_publication() {
    for name in ["config", "settings/config"] {
        let (workspace, outputs, mut transaction) = fixture();
        transaction.reads.push(SourceRead {
            path: path(name),
            expected: SourceState::Absent,
            mode: None,
        });
        transaction
            .check(workspace.path(), outputs.path(), &pool())
            .await
            .unwrap();
        if name.contains('/') {
            std::fs::create_dir(workspace.path().join("settings")).unwrap();
        }
        std::fs::write(workspace.path().join(name), b"new input").unwrap();
        assert!(transaction
            .apply(workspace.path(), outputs.path(), &pool())
            .await
            .is_err());
        assert_eq!(
            std::fs::read(workspace.path().join("lock")).unwrap(),
            b"old"
        );
        assert_eq!(
            std::fs::read(workspace.path().join(name)).unwrap(),
            b"new input"
        );
    }
}

#[tokio::test]
async fn valid_manifest_and_lock_transaction_reports_normalized_reads() {
    let (workspace, outputs, mut transaction) = fixture();
    transaction.reads.push(transaction.reads[0].clone());
    transaction.reads.push(SourceRead {
        path: path("lock"),
        expected: SourceState::of_bytes(b"old"),
        mode: None,
    });
    let proposal = transaction
        .check(workspace.path(), outputs.path(), &pool())
        .await
        .unwrap();
    assert_eq!(proposal.reads.len(), 2);
    assert_eq!(proposal.reads[0].path.as_str(), "lock");
    assert_eq!(proposal.reads[1].path.as_str(), "manifest");
    assert_eq!(
        transaction
            .apply(workspace.path(), outputs.path(), &pool())
            .await
            .unwrap(),
        proposal
    );
    assert_eq!(
        std::fs::read(workspace.path().join("manifest")).unwrap(),
        b"inputs"
    );
    assert_eq!(
        std::fs::read(workspace.path().join("lock")).unwrap(),
        b"resolved"
    );
}

#[test]
fn read_preconditions_are_rechecked_after_staging() {
    use std::os::unix::fs::PermissionsExt;
    for permission_only in [false, true] {
        let (workspace, outputs, mut transaction) = fixture();
        let manifest = workspace.path().join("manifest");
        std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o640)).unwrap();
        transaction.reads[0].mode = Some(0o640);
        let root = Directory::open(workspace.path()).unwrap();
        let prepared = prepare::prepare(
            &transaction,
            &root,
            &Directory::open(outputs.path()).unwrap(),
        )
        .unwrap();
        let active = Active::create(&journal::state_directory(&root).unwrap()).unwrap();
        prepare::stage(&prepared, &active).unwrap();
        active.write_journal(&prepared.proposal).unwrap();
        if permission_only {
            std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o750)).unwrap();
        } else {
            std::fs::write(&manifest, b"edited after staging").unwrap();
        }
        assert!(prepare::publish(&prepared, &active).is_err());
        assert_eq!(
            std::fs::read(workspace.path().join("lock")).unwrap(),
            b"old"
        );
        journal::rollback(&root, &active, &prepared.proposal).unwrap();
    }
}

#[tokio::test]
async fn recovery_does_not_require_old_semantic_inputs_or_read_write_preimages() {
    let (workspace, outputs, mut transaction) = fixture();
    transaction.reads.push(SourceRead {
        path: path("lock"),
        expected: SourceState::of_bytes(b"old"),
        mode: None,
    });
    let root = Directory::open(workspace.path()).unwrap();
    let prepared = prepare::prepare(
        &transaction,
        &root,
        &Directory::open(outputs.path()).unwrap(),
    )
    .unwrap();
    let active = Active::create(&journal::state_directory(&root).unwrap()).unwrap();
    prepare::stage(&prepared, &active).unwrap();
    active.write_journal(&prepared.proposal).unwrap();
    prepare::publish(&prepared, &active).unwrap();
    std::fs::write(workspace.path().join("manifest"), b"external edit").unwrap();
    assert!(SourceTransaction::recover(workspace.path(), &pool())
        .await
        .unwrap());
    assert_eq!(
        std::fs::read(workspace.path().join("manifest")).unwrap(),
        b"external edit"
    );
    assert_eq!(
        std::fs::read(workspace.path().join("lock")).unwrap(),
        b"old"
    );
}

#[tokio::test]
async fn conflicting_reads_and_read_write_expectations_are_clear_errors() {
    for read_write in [false, true] {
        let (workspace, outputs, mut transaction) = fixture();
        let name = if read_write { "lock" } else { "manifest" };
        transaction.reads.push(SourceRead {
            path: path(name),
            expected: SourceState::Absent,
            mode: None,
        });
        let error = transaction
            .check(workspace.path(), outputs.path(), &pool())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("conflicting"));
        assert_eq!(
            std::fs::read(workspace.path().join("lock")).unwrap(),
            b"old"
        );
        assert!(!workspace.path().join(".struo").exists());
    }
}

#[test]
fn legacy_serialized_transactions_and_proposals_default_to_no_reads() {
    let legacy = serde_json::json!({"updates": []});
    let transaction: SourceTransaction = serde_json::from_value(legacy.clone()).unwrap();
    let proposal: SourceProposal = serde_json::from_value(legacy.clone()).unwrap();
    assert!(transaction.reads.is_empty());
    assert!(proposal.reads.is_empty());
    assert!(transaction.directories.is_empty());
    assert!(proposal.directories.is_empty());
    assert_eq!(serde_json::to_value(transaction).unwrap(), legacy);
    assert_eq!(serde_json::to_value(proposal).unwrap(), legacy);
}

#[tokio::test]
async fn semantic_read_paths_never_follow_symlinks() {
    let (workspace, outputs, mut transaction) = fixture();
    let external = TempDir::new().unwrap();
    std::fs::write(external.path().join("manifest"), b"inputs").unwrap();
    std::os::unix::fs::symlink(external.path(), workspace.path().join("link")).unwrap();
    transaction.reads[0].path = path("link/manifest");
    assert!(transaction
        .check(workspace.path(), outputs.path(), &pool())
        .await
        .is_err());
    assert_eq!(
        std::fs::read(workspace.path().join("lock")).unwrap(),
        b"old"
    );
}
