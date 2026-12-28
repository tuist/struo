use super::*;
use crate::CacheProvider;
use object_store::ObjectStoreExt;
use std::collections::BTreeMap;

fn store(root: &Path) -> Arc<ObjectStoreRemote> {
    Arc::new(
        ObjectStoreRemote::from_url(
            reqwest::Url::from_directory_path(root).unwrap().as_str(),
            &BTreeMap::new(),
        )
        .unwrap(),
    )
}

fn result(digest: Digest) -> ActionResult {
    ActionResult {
        exit_code: 0,
        stdout: None,
        stderr: None,
        outputs: [("response".into(), digest)].into(),
    }
}

#[tokio::test]
async fn real_object_store_conditional_creation_never_overwrites() {
    let root = tempfile::tempdir().unwrap();
    let left = store(root.path());
    let right = store(root.path());
    let (a, b) = tokio::join!(
        left.create_bytes("ac/key", Bytes::from_static(b"first")),
        right.create_bytes("ac/key", Bytes::from_static(b"other")),
    );
    let a = a.unwrap();
    let b = b.unwrap();
    assert_ne!(a, b);
    assert!(!left
        .create_bytes("ac/key", Bytes::from_static(b"replacement"))
        .await
        .unwrap());
    let mut body = Vec::new();
    right
        .get("ac/key")
        .await
        .unwrap()
        .unwrap()
        .reader
        .read_to_end(&mut body)
        .await
        .unwrap();
    assert_eq!(body, if a { b"first" } else { b"other" });
}

#[tokio::test]
async fn independent_local_stores_restore_the_authoritative_remote_winner() {
    let remote = tempfile::tempdir().unwrap();
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    let a = CacheProvider::remote(left.path(), store(remote.path()), RemoteAccess::ReadWrite);
    let b = CacheProvider::remote(right.path(), store(remote.path()), RemoteAccess::ReadWrite);
    let first = result(a.put_blob(b"found").await.unwrap());
    let other = result(b.put_blob(b"not_found").await.unwrap());
    let key = Digest::of_bytes(b"observation");
    assert_eq!(a.retained_action_result(&key).await.unwrap(), None);
    let (winner_a, winner_b) = tokio::join!(
        a.establish_action_result(&key, &first),
        b.establish_action_result(&key, &other),
    );
    let winner = winner_a.unwrap();
    assert_eq!(winner, winner_b.unwrap());
    assert!(winner == first || winner == other);
    let digest = winner.outputs["response"];
    let restored_left = left.path().join("restored");
    let restored_right = right.path().join("restored");
    a.copy_blob_to_file(&digest, &restored_left).await.unwrap();
    b.copy_blob_to_file(&digest, &restored_right).await.unwrap();
    assert_eq!(
        std::fs::read(restored_left).unwrap(),
        std::fs::read(restored_right).unwrap()
    );

    let stale = if winner == first { other } else { first };
    a.local_tier()
        .put_action_result(&key, &stale)
        .await
        .unwrap();
    assert_eq!(
        a.retained_action_result(&key).await.unwrap(),
        Some(winner.clone())
    );
    let cold = tempfile::tempdir().unwrap();
    let c = CacheProvider::remote(cold.path(), store(remote.path()), RemoteAccess::ReadWrite);
    let backend = store(remote.path());
    backend
        .store
        .delete(&backend.location(&blob_key(&digest)))
        .await
        .unwrap();
    assert_eq!(
        c.retained_action_result(&key).await.unwrap(),
        Some(winner.clone())
    );
    assert!(c.lookup_action_result(&key).await.unwrap().is_none());
    assert_eq!(
        c.establish_action_result(&key, &stale).await.unwrap(),
        winner
    );
}

#[tokio::test]
async fn remote_absence_never_falls_back_to_local_metadata_and_read_only_never_publishes() {
    let remote = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let provider =
        CacheProvider::remote(local.path(), store(remote.path()), RemoteAccess::ReadOnly);
    let key = Digest::of_bytes(b"observation");
    let candidate = result(Digest::of_bytes(b"unavailable"));
    provider
        .local_tier()
        .put_action_result(&key, &candidate)
        .await
        .unwrap();
    assert_eq!(provider.retained_action_result(&key).await.unwrap(), None);
    assert_eq!(
        provider
            .establish_action_result(&key, &candidate)
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::Refused
    );
    assert_eq!(provider.retained_action_result(&key).await.unwrap(), None);
    store(remote.path())
        .create_bytes(
            &action_key(&key),
            Bytes::from(serde_json::to_vec(&candidate).unwrap()),
        )
        .await
        .unwrap();
    assert_eq!(
        provider
            .establish_action_result(&key, &candidate)
            .await
            .unwrap(),
        candidate
    );
}

#[tokio::test]
async fn malformed_remote_record_is_retained_not_replaced() {
    let remote = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let backend = store(remote.path());
    let key = Digest::of_bytes(b"observation");
    backend
        .put_bytes(&action_key(&key), Bytes::from_static(b"broken"))
        .await
        .unwrap();
    let provider = CacheProvider::remote(local.path(), backend.clone(), RemoteAccess::ReadWrite);
    assert!(provider.retained_action_result(&key).await.is_err());
    assert!(provider
        .establish_action_result(&key, &result(Digest::of_bytes(b"new")))
        .await
        .is_err());
    let mut bytes = Vec::new();
    backend
        .get(&action_key(&key))
        .await
        .unwrap()
        .unwrap()
        .reader
        .read_to_end(&mut bytes)
        .await
        .unwrap();
    assert_eq!(bytes, b"broken");
}

#[tokio::test]
async fn failed_blob_publication_never_establishes_a_record_or_falls_back_locally() {
    let remote = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let provider =
        CacheProvider::remote(local.path(), store(remote.path()), RemoteAccess::ReadWrite);
    let key = Digest::of_bytes(b"observation");
    let candidate = result(Digest::of_bytes(b"missing blob"));
    assert!(provider
        .establish_action_result(&key, &candidate)
        .await
        .is_err());
    assert_eq!(provider.retained_action_result(&key).await.unwrap(), None);
    assert_eq!(
        provider.local_tier().get_action_result(&key).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn http_without_conditional_services_fails_closed() {
    let local = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, axum::Router::new()).await.unwrap();
    });
    let http = Arc::new(HttpCacheRemote::new(&url, None, HttpCacheAuth::None).unwrap());
    assert!(!http.supports_conditional_create());
    assert_eq!(
        http.create_bytes("ac/key", Bytes::new())
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::Misconfigured
    );
    let provider = CacheProvider::remote(local.path(), http, RemoteAccess::ReadWrite);
    let key = Digest::of_bytes(b"observation");
    provider
        .local_tier()
        .put_action_result(&key, &result(key))
        .await
        .unwrap();
    for error in [
        provider.retained_action_result(&key).await.unwrap_err(),
        provider
            .establish_action_result(&key, &result(key))
            .await
            .unwrap_err(),
    ] {
        assert_eq!(error.kind(), ErrorKind::Misconfigured);
    }
}
