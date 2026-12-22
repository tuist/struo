//! Retained results on a service that can only overwrite.

use super::fault_server::{connected_cache, FaultServer};
use super::*;

async fn answer(cache: &TuistCache, body: &[u8]) -> ActionResult {
    ActionResult {
        exit_code: 0,
        stdout: None,
        stderr: None,
        outputs: [(
            "response".to_string(),
            cache.local.put_blob(body).await.unwrap(),
        )]
        .into(),
    }
}

#[tokio::test]
async fn a_second_machine_reuses_the_first_answer() {
    let temp = tempfile::tempdir().unwrap();
    let server = FaultServer::default();
    let url = server.serve().await;
    let first = connected_cache(&temp, "first", &url).await;
    let second = connected_cache(&temp, "second", &url).await;
    let key = Digest::of_bytes(b"observation");
    let original = answer(&first, b"original").await;
    let later = answer(&second, b"later").await;

    assert_eq!(first.retained_action_result(&key).await.unwrap(), None);
    assert_eq!(
        first
            .establish_action_result(&key, &original)
            .await
            .unwrap(),
        original
    );
    assert_eq!(
        second.establish_action_result(&key, &later).await.unwrap(),
        original
    );
    assert_eq!(
        second.retained_action_result(&key).await.unwrap(),
        Some(original.clone())
    );
    let restored = temp.path().join("restored");
    second
        .copy_blob_to_file(&original.outputs["response"], &restored)
        .await
        .unwrap();
    assert_eq!(std::fs::read(restored).unwrap(), b"original");
}

#[tokio::test]
async fn the_service_answer_wins_over_a_local_one_and_survives_blob_eviction() {
    let temp = tempfile::tempdir().unwrap();
    let server = FaultServer::default();
    let url = server.serve().await;
    let first = connected_cache(&temp, "first", &url).await;
    let second = connected_cache(&temp, "second", &url).await;
    let key = Digest::of_bytes(b"observation");
    let original = answer(&first, b"original").await;
    let later = answer(&second, b"later").await;
    second.local.put_action_result(&key, &later).await.unwrap();

    assert_eq!(second.retained_action_result(&key).await.unwrap(), None);
    first
        .establish_action_result(&key, &original)
        .await
        .unwrap();
    server.evict_all_blobs().await;
    assert_eq!(
        second.retained_action_result(&key).await.unwrap(),
        Some(original.clone())
    );
    assert_eq!(
        second.establish_action_result(&key, &later).await.unwrap(),
        original
    );
    assert!(second
        .copy_blob_to_file(&original.outputs["response"], &temp.path().join("gone"))
        .await
        .unwrap_err()
        .is_not_found());
}

#[tokio::test]
async fn racing_first_writers_converge_on_what_the_service_holds() {
    let temp = tempfile::tempdir().unwrap();
    let server = FaultServer::default();
    let url = server.serve().await;
    let first = connected_cache(&temp, "first", &url).await;
    let second = connected_cache(&temp, "second", &url).await;
    let key = Digest::of_bytes(b"observation");
    let a = answer(&first, b"a").await;
    let b = answer(&second, b"b").await;

    let (won_a, won_b) = tokio::join!(
        first.establish_action_result(&key, &a),
        second.establish_action_result(&key, &b),
    );
    for winner in [won_a.unwrap(), won_b.unwrap()] {
        assert!(winner == a || winner == b);
    }
    let settled = first.retained_action_result(&key).await.unwrap().unwrap();
    assert!(settled == a || settled == b);
    assert_eq!(
        second.retained_action_result(&key).await.unwrap(),
        Some(settled.clone())
    );
    assert_eq!(
        first.establish_action_result(&key, &b).await.unwrap(),
        settled
    );
}

#[tokio::test]
async fn failures_and_read_only_access_never_fall_back_to_a_local_answer() {
    let temp = tempfile::tempdir().unwrap();
    let server = FaultServer::default();
    let url = server.serve().await;
    let mut cache = connected_cache(&temp, "cache", &url).await;
    let key = Digest::of_bytes(b"observation");
    let candidate = answer(&cache, b"candidate").await;

    server
        .fail("get_action", vec![Status::unavailable("down"); 3])
        .await;
    let error = cache.retained_action_result(&key).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unavailable);

    server
        .fail("update_action", vec![Status::permission_denied("no")])
        .await;
    let error = cache
        .establish_action_result(&key, &candidate)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Refused);

    cache.access = crate::RemoteAccess::ReadOnly;
    let error = cache
        .establish_action_result(&key, &candidate)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Refused);
    assert_eq!(cache.retained_action_result(&key).await.unwrap(), None);
    assert_eq!(cache.local.get_action_result(&key).await.unwrap(), None);
}

#[tokio::test]
async fn a_cache_without_a_credential_keeps_the_first_local_answer() {
    let temp = tempfile::tempdir().unwrap();
    let server = FaultServer::default();
    let url = server.serve().await;
    let cache = connected_cache(&temp, "cache", &url).await;
    cache.local_only.record(
        PROVIDER_NAME,
        &status::remote("authenticate", ErrorKind::Unauthenticated, "signed out"),
    );
    let key = Digest::of_bytes(b"observation");
    let first = answer(&cache, b"first").await;
    let later = answer(&cache, b"later").await;

    assert_eq!(
        cache.establish_action_result(&key, &first).await.unwrap(),
        first
    );
    assert_eq!(
        cache.establish_action_result(&key, &later).await.unwrap(),
        first
    );
    assert_eq!(
        cache.retained_action_result(&key).await.unwrap(),
        Some(first)
    );
    assert_eq!(server.calls("get_action").await, 0);
}

#[tokio::test]
async fn a_writer_overtaken_by_another_returns_what_the_service_holds() {
    let temp = tempfile::tempdir().unwrap();
    let server = FaultServer::default();
    let url = server.serve().await;
    let first = connected_cache(&temp, "first", &url).await;
    let second = connected_cache(&temp, "second", &url).await;
    let key = Digest::of_bytes(b"observation");
    let copy = Digest::of_bytes(b"copy");
    let ours = answer(&first, b"ours").await;
    let theirs = answer(&second, b"theirs").await;
    second
        .establish_action_result(&copy, &theirs)
        .await
        .unwrap();
    {
        let mut state = server.0.lock().await;
        let stored = state.actions[&action_mapping_digest(&copy).unwrap().hash].clone();
        state.overwrite_key = action_mapping_digest(&key).unwrap().hash;
        state.next_overwrite = Some(stored);
    }

    assert_eq!(
        first.establish_action_result(&key, &ours).await.unwrap(),
        theirs
    );
}

#[tokio::test]
async fn an_answer_is_stored_with_content_the_service_evicted_earlier() {
    let temp = tempfile::tempdir().unwrap();
    let server = FaultServer::default();
    let url = server.serve().await;
    let first = connected_cache(&temp, "first", &url).await;
    let second = connected_cache(&temp, "second", &url)
        .await
        .deferring_publication();
    let third = connected_cache(&temp, "third", &url).await;
    let evicted = Digest::of_bytes(b"evicted");
    let key = Digest::of_bytes(b"observation");
    let body = answer(&first, b"body").await;
    first
        .establish_action_result(&evicted, &body)
        .await
        .unwrap();
    server.evict_all_blobs().await;

    assert!(second
        .retained_action_result(&evicted)
        .await
        .unwrap()
        .is_some());
    let same = answer(&second, b"body").await;
    second.establish_action_result(&key, &same).await.unwrap();
    let restored = temp.path().join("restored");
    third.retained_action_result(&key).await.unwrap().unwrap();
    third
        .copy_blob_to_file(&same.outputs["response"], &restored)
        .await
        .unwrap();
    assert_eq!(std::fs::read(restored).unwrap(), b"body");
}

#[tokio::test]
async fn an_answer_without_native_metadata_is_read_or_reported_missing() {
    let temp = tempfile::tempdir().unwrap();
    let server = FaultServer::default();
    let url = server.serve().await;
    let first = connected_cache(&temp, "first", &url).await;
    let second = connected_cache(&temp, "second", &url).await;
    let third = connected_cache(&temp, "third", &url).await;
    let key = Digest::of_bytes(b"observation");
    let body = answer(&first, b"body").await;
    first.establish_action_result(&key, &body).await.unwrap();
    for stored in server.0.lock().await.actions.values_mut() {
        stored.execution_metadata = None;
    }

    assert_eq!(
        second.retained_action_result(&key).await.unwrap(),
        Some(body)
    );
    server.evict_all_blobs().await;
    assert!(third
        .retained_action_result(&key)
        .await
        .unwrap_err()
        .is_not_found());
}
