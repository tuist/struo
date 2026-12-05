use std::cell::Cell;
use std::time::Duration;

use tokio::sync::oneshot;

use super::*;

#[tokio::test]
async fn a_ready_action_refills_the_slot_while_its_predecessor_is_running() {
    let (release, wait) = oneshot::channel();
    let release = Cell::new(Some(release));
    let wait = Cell::new(Some(wait));
    let calls = (0..3).map(|index| {
        let release = &release;
        let wait = &wait;
        async move {
            match index {
                0 => wait.take().unwrap().await.unwrap(),
                2 => release.take().unwrap().send(()).unwrap(),
                _ => {}
            }
            Ok::<_, ()>(index)
        }
    });
    let outcomes: Vec<_> = tokio::time::timeout(Duration::from_secs(2), run(calls, 2))
        .await
        .unwrap()
        .collect();
    assert_eq!(outcomes, [Ok(0), Ok(1), Ok(2)]);
}

#[tokio::test]
async fn failure_stops_refills_but_drains_earlier_started_work() {
    let (release, wait) = oneshot::channel();
    let wait = Cell::new(Some(wait));
    let unstarted = Cell::new(false);
    let calls = (0..3).map(|index| {
        let wait = &wait;
        let unstarted = &unstarted;
        async move {
            match index {
                0 => wait.take().unwrap().await.unwrap(),
                2 => unstarted.set(true),
                _ => {}
            }
            Err::<(), _>(index)
        }
    });
    let mut execution = std::pin::pin!(run(calls, 2));
    assert!(futures::poll!(&mut execution).is_pending());
    release.send(()).unwrap();
    let outcomes: Vec<_> = tokio::time::timeout(Duration::from_secs(2), execution)
        .await
        .unwrap()
        .collect();
    assert_eq!(outcomes, [Err(0), Err(1)]);
    assert!(!unstarted.get());
}

#[cfg(unix)]
fn command(inputs: &[&str], outputs: &[&str]) -> DeclaredAction {
    serde_json::from_value(serde_json::json!({
        "inputs": inputs,
        "outputs": outputs,
        "depends_on_prior_actions": false,
    }))
    .unwrap()
}

#[cfg(unix)]
#[test]
fn a_symlink_alias_keeps_a_writer_behind_an_earlier_reader() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir(workspace.path().join("real")).unwrap();
    std::os::unix::fs::symlink("real", workspace.path().join("alias")).unwrap();
    let first = [command(&["real/header.h"], &["first.o"])];
    let safe = command(&[], &["second.o"]);
    let writer = command(&[], &["alias/header.h"]);
    assert_eq!(
        additional_actions(
            workspace.path(),
            &first,
            [&safe, &writer].into_iter(),
            |_| true
        ),
        1,
    );
}

#[cfg(unix)]
#[test]
fn a_directory_reader_does_not_run_ahead_of_a_child_writer() {
    let workspace = tempfile::tempdir().unwrap();
    let first = [command(&[], &["objects/first.o"])];
    let reader = command(&["objects"], &["archive.a"]);
    assert_eq!(
        additional_actions(workspace.path(), &first, [&reader].into_iter(), |_| true),
        0,
    );
}

#[cfg(unix)]
#[test]
fn a_cached_directory_child_requires_restoration_before_admission() {
    use struo_cas::Digest;

    use crate::commands::graph::analysis::actions::{pending_outputs, AvailableInput};

    let workspace = tempfile::tempdir().unwrap();
    let first = [command(&[], &["first.o"])];
    let reader = command(&["headers"], &["second.o"]);
    let available = |materialized| {
        BTreeMap::from([(
            "headers/sample.h".to_owned(),
            AvailableInput {
                blob_digest: Digest::of_bytes(b"sample"),
                materialized,
                same_target: true,
            },
        )])
    };
    for (materialized, admitted) in [(false, 0), (true, 1)] {
        let available = available(materialized);
        assert_eq!(
            additional_actions(workspace.path(), &first, [&reader].into_iter(), |action| {
                !pending_outputs::uses_unmaterialized_inputs(&available, action)
            }),
            admitted,
        );
    }
}
