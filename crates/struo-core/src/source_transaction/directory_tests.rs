use super::*;

#[test]
fn directory_permission_changes_are_rejected_before_publication() {
    use super::super::{
        filesystem::Directory,
        journal::{self, Active},
        prepare,
    };
    use std::os::unix::fs::PermissionsExt;
    for after_staging in [false, true] {
        let (workspace, outputs, transaction) = fixture();
        let directory = workspace.path().join("packages");
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o750)).unwrap();
        let mut record = serde_json::to_value(transaction).unwrap();
        record["directories"][1]["mode"] = 0o750.into();
        let transaction: SourceTransaction = serde_json::from_value(record).unwrap();
        let root = Directory::open(workspace.path()).unwrap();
        let output_root = Directory::open(outputs.path()).unwrap();
        let prepared = prepare::prepare(&transaction, &root, &output_root).unwrap();
        if after_staging {
            let active = Active::create(&journal::state_directory(&root).unwrap()).unwrap();
            prepare::stage(&prepared, &active).unwrap();
            active.write_journal(&prepared.proposal).unwrap();
            std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert!(prepare::publish(&prepared, &active).is_err());
            journal::rollback(&root, &active, &prepared.proposal).unwrap();
        } else {
            std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert!(prepare::prepare(&transaction, &root, &output_root).is_err());
        }
        assert_eq!(
            std::fs::read(workspace.path().join("lock")).unwrap(),
            b"old"
        );
    }
}

fn fixture() -> (TempDir, TempDir, SourceTransaction) {
    let workspace = TempDir::new().unwrap();
    let outputs = TempDir::new().unwrap();
    std::fs::create_dir_all(workspace.path().join("packages/one")).unwrap();
    std::fs::write(workspace.path().join("lock"), b"old").unwrap();
    std::fs::write(outputs.path().join("new"), b"new").unwrap();
    let transaction = SourceTransaction {
        guards: vec![],
        updates: vec![update("lock", Some(b"old"), Some(("new", b"new")))],
        reads: vec![SourceRead {
            path: path("lock"),
            expected: SourceState::of_bytes(b"old"),
            mode: None,
        }],
        directories: vec![
            SourceDirectory {
                path: path(""),
                entries: vec!["lock".into(), "packages".into()],
                exclude: vec![".struo".into()],
                mode: None,
            },
            SourceDirectory {
                path: path("packages"),
                entries: vec!["one".into()],
                exclude: vec![],
                mode: None,
            },
            SourceDirectory {
                path: path("packages/one"),
                entries: vec![],
                exclude: vec![],
                mode: None,
            },
        ],
    };
    (workspace, outputs, transaction)
}

#[tokio::test]
async fn new_members_at_each_traversed_depth_reject_unchanged_lock() {
    for name in ["packages/two", "packages/one/nested"] {
        let (workspace, outputs, transaction) = fixture();
        transaction
            .check(workspace.path(), outputs.path(), &pool())
            .await
            .unwrap();
        assert!(!workspace.path().join(".struo").exists());
        std::fs::create_dir(workspace.path().join(name)).unwrap();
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
}

#[tokio::test]
async fn unchanged_membership_and_literal_runtime_exclusion_allow_apply() {
    use std::os::unix::fs::PermissionsExt;
    let (workspace, outputs, mut transaction) = fixture();
    std::fs::set_permissions(
        workspace.path().join("packages"),
        std::fs::Permissions::from_mode(0o750),
    )
    .unwrap();
    transaction.directories[1].mode = Some(0o750);
    let proposal = transaction
        .check(workspace.path(), outputs.path(), &pool())
        .await
        .unwrap();
    assert_eq!(proposal.directories, transaction.directories);
    let encoded = serde_json::to_value(&proposal).unwrap();
    assert_eq!(
        encoded["directories"][0],
        serde_json::json!({
            "path": "", "entries": ["lock", "packages"], "exclude": [".struo"]
        })
    );
    let decoded: SourceTransaction = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded, transaction);
    assert_eq!(
        transaction
            .apply(workspace.path(), outputs.path(), &pool())
            .await
            .unwrap(),
        proposal
    );
    assert_eq!(
        std::fs::read(workspace.path().join("lock")).unwrap(),
        b"new"
    );
}

#[test]
fn membership_is_rechecked_after_staging() {
    use super::super::{
        filesystem::Directory,
        journal::{self, Active},
        prepare,
    };
    let (workspace, outputs, transaction) = fixture();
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
    std::fs::create_dir(workspace.path().join("packages/two")).unwrap();
    assert!(prepare::publish(&prepared, &active).is_err());
    assert_eq!(
        std::fs::read(workspace.path().join("lock")).unwrap(),
        b"old"
    );
    journal::rollback(&root, &active, &prepared.proposal).unwrap();
}

#[tokio::test]
async fn missing_retyped_symlink_and_non_utf8_directories_fail_closed() {
    use std::os::unix::{ffi::OsStringExt, fs::symlink};
    let variants = if cfg!(target_vendor = "apple") { 3 } else { 4 };
    for variant in 0..variants {
        let (workspace, outputs, transaction) = fixture();
        let member = workspace.path().join("packages/one");
        if variant < 3 {
            std::fs::remove_dir(&member).unwrap();
            match variant {
                0 => {}
                1 => std::fs::write(&member, b"file").unwrap(),
                _ => symlink(outputs.path(), &member).unwrap(),
            }
        } else {
            std::fs::write(member.join(std::ffi::OsString::from_vec(vec![0xff])), b"x").unwrap();
        }
        assert!(transaction
            .check(workspace.path(), outputs.path(), &pool())
            .await
            .is_err());
        assert!(!workspace.path().join(".struo").exists());
    }
}

#[tokio::test]
async fn invalid_membership_records_and_bounds_fail_before_journal() {
    for variant in 0..7 {
        let (workspace, outputs, mut transaction) = fixture();
        match variant {
            0 => transaction.directories[1].entries = vec!["one/nested".into()],
            1 => transaction.directories[1].exclude = vec!["..".into()],
            2 => transaction.directories[1].entries = vec!["one".into(), "one".into()],
            3 => transaction.directories[1].exclude = vec!["one".into()],
            4 => transaction.directories[1].entries = vec!["x".into(); 1025],
            5 => transaction.directories[1].mode = Some(0o10000),
            _ => {
                let mut duplicate = transaction.directories[1].clone();
                duplicate.mode = Some(0);
                transaction.directories.push(duplicate);
            }
        }
        assert!(transaction
            .apply(workspace.path(), outputs.path(), &pool())
            .await
            .is_err());
        assert!(!workspace
            .path()
            .join(".struo/source-transactions/active")
            .exists());
    }
}

#[tokio::test]
async fn literal_backslash_child_names_and_exclusions_allow_check_and_apply() {
    for excluded in [false, true] {
        let (workspace, outputs, mut transaction) = fixture();
        let name = "notes\\old";
        std::fs::write(workspace.path().join(name), b"unrelated").unwrap();
        if excluded {
            transaction.directories[0].exclude.push(name.into());
        } else {
            transaction.directories[0].entries.push(name.into());
            transaction.directories[0].entries.sort();
        }
        let proposal = transaction
            .check(workspace.path(), outputs.path(), &pool())
            .await
            .unwrap();
        assert!(!workspace.path().join(".struo").exists());
        assert_eq!(
            transaction
                .apply(workspace.path(), outputs.path(), &pool())
                .await
                .unwrap(),
            proposal
        );
        assert_eq!(
            std::fs::read(workspace.path().join(name)).unwrap(),
            b"unrelated"
        );
    }
}
