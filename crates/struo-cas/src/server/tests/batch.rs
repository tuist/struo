use super::*;
use crate::{
    ActionResult, CacheProvider, Digest, HttpCacheAuth, HttpCacheRemote, RemoteAccess, RemoteStore,
};

#[tokio::test]
async fn batch_availability_preserves_order_and_rechecks_eviction() {
    let root = tempfile::tempdir().unwrap();
    let server = Server::start(root.path(), 1024 * 1024).await;
    let remote = Arc::new(
        HttpCacheRemote::new(
            &format!("http://{}", server.address),
            None,
            HttpCacheAuth::Bearer("test-secret".into()),
        )
        .unwrap(),
    );
    let writer_root = tempfile::tempdir().unwrap();
    let writer = CacheProvider::remote(writer_root.path(), remote.clone(), RemoteAccess::ReadWrite);
    let short = writer.put_blob(b"short").await.unwrap();
    let long = writer.put_blob(b"longer output").await.unwrap();
    let missing = Digest::of_bytes(b"missing");
    let keys = [missing, long, short, long].map(|digest| crate::remote::blob_key(&digest));
    assert_eq!(
        remote.head_many(&keys).await.unwrap(),
        [None, Some(13), Some(5), Some(13)]
    );
    assert_eq!(
        remote
            .head_many(&keys.iter().cycle().take(80).cloned().collect::<Vec<_>>())
            .await
            .unwrap(),
        [None, Some(13), Some(5), Some(13)].repeat(20)
    );
    let action = Digest::of_bytes(b"action");
    let result = ActionResult {
        exit_code: 0,
        stdout: Some(short),
        stderr: Some(short),
        outputs: [("out".to_owned(), long)].into(),
    };
    writer.put_action_result(&action, &result).await.unwrap();
    let fresh = tempfile::tempdir().unwrap();
    let reader = CacheProvider::remote(fresh.path(), remote.clone(), RemoteAccess::ReadOnly);
    assert!(reader
        .lookup_action_result(&action)
        .await
        .unwrap()
        .is_some());
    // A successful earlier check must not become a positive existence memo.
    std::fs::remove_file(root.path().join(format!("v1.cas.{}", long.to_hex()))).unwrap();
    assert_eq!(
        remote.head_many(&keys).await.unwrap(),
        [None, None, Some(5), None]
    );
    let fresh = tempfile::tempdir().unwrap();
    let reader = CacheProvider::remote(fresh.path(), remote, RemoteAccess::ReadOnly);
    assert!(reader
        .lookup_action_result(&action)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn batch_headers_are_bounded_authenticated_and_validated() {
    let root = tempfile::tempdir().unwrap();
    let server = Server::start(root.path(), 1024 * 1024).await;
    let wire_key = &key(1)[1..];
    let client = reqwest::Client::new();
    let url = format!("http://{}{}", server.address, key(1));
    for (keys, status) in [
        (
            vec![wire_key; crate::remote::MAX_HEAD_BATCH_KEYS].join(","),
            200,
        ),
        (
            vec![wire_key; crate::remote::MAX_HEAD_BATCH_KEYS + 1].join(","),
            400,
        ),
        ("../secret".into(), 400),
        (format!("{wire_key},"), 400),
        (String::new(), 400),
    ] {
        let response = client
            .head(&url)
            .bearer_auth("test-secret")
            .header("x-struo-head-keys", keys)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), status);
        if status == 200 {
            assert_eq!(
                response.headers()["x-struo-head-sizes"]
                    .to_str()
                    .unwrap()
                    .split(',')
                    .count(),
                crate::remote::MAX_HEAD_BATCH_KEYS
            );
            assert_eq!(response.headers()["cache-control"], "no-store");
        }
    }
    for (method, auth, status) in [
        ("HEAD", "Bearer wrong", 401),
        ("GET", AUTH, 400),
        ("PUT", AUTH, 400),
    ] {
        let response = server
            .raw(
                method,
                &key(1),
                auth,
                &format!("Content-Length: 0\r\nX-Struo-Head-Keys: {wire_key}\r\n"),
                b"",
            )
            .await;
        assert_eq!(response.status, status);
    }
    let response = server
        .raw(
            "HEAD",
            &key(1),
            AUTH,
            &format!("X-Struo-Head-Keys: {wire_key}\r\nX-Struo-Head-Keys: {wire_key}\r\n"),
            b"",
        )
        .await;
    assert_eq!(response.status, 400);
}

#[tokio::test]
async fn action_bundle_roundtrips_through_http_cache_server_in_one_lookup() {
    let root = tempfile::tempdir().unwrap();
    let server = Server::start(root.path(), 4 * 1024 * 1024).await;
    let remote = Arc::new(
        HttpCacheRemote::new(
            &format!("http://{}", server.address),
            None,
            HttpCacheAuth::Bearer("test-secret".into()),
        )
        .unwrap(),
    );
    let writer_root = tempfile::tempdir().unwrap();
    let writer = CacheProvider::remote(writer_root.path(), remote.clone(), RemoteAccess::ReadWrite);
    let deferred = writer.deferring_publication();
    let mut actions = Vec::new();
    for index in 0..3u8 {
        let blob = deferred
            .put_blob(format!("bundle output {index}").as_bytes())
            .await
            .unwrap();
        let action = Digest::of_bytes(format!("bundle-action-{index}").as_bytes());
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: [("out.txt".to_owned(), blob)].into(),
        };
        deferred.put_action_result(&action, &result).await.unwrap();
        actions.push((action, result, blob));
    }
    let large = deferred.put_blob(&vec![42; 65536]).await.unwrap();
    let producer = Digest::of_bytes(b"large-output-action");
    let mut result = actions[0].1.clone();
    result.outputs.insert("out.txt".to_owned(), large);
    deferred
        .put_action_result(&producer, &result)
        .await
        .unwrap();
    deferred.flush_publications().await;
    let bundle_key = Digest::of_bytes(b"bundle-root");
    writer
        .publish_action_bundle(&bundle_key, &[large])
        .await
        .unwrap();

    // Remove the individual action objects from the server so the only way the
    // fresh reader can hit all three actions is through the single bundle GET.
    for (action, _, blob) in &actions {
        std::fs::remove_file(root.path().join(format!("v1.ac.{}", action.to_hex()))).unwrap();
        std::fs::remove_file(root.path().join(format!("v1.cas.{}", blob.to_hex()))).unwrap();
    }

    let reader_root = tempfile::tempdir().unwrap();
    let reader = CacheProvider::remote(reader_root.path(), remote, RemoteAccess::ReadOnly);
    let loaded = reader.prefetch_action_bundle(&bundle_key).await.unwrap();
    assert_eq!(loaded, 4);
    let local = reader.local_tier();
    let other = |exit_code| ActionResult {
        exit_code,
        stdout: None,
        stderr: None,
        outputs: std::collections::BTreeMap::new(),
    };
    for (action, _, _) in &actions[..2] {
        local.put_action_result(action, &other(1)).await.unwrap();
    }
    for (action, expected, blob) in &actions {
        let hit = reader
            .lookup_action_result_lazy(action)
            .await
            .unwrap()
            .expect("action should come from the prefetched bundle");
        assert!(hit.remote_unchecked);
        assert_eq!(&hit.result, expected);
        assert!(reader.has_blob(blob).await.unwrap());
        assert!(reader.get_blob(blob).await.is_ok());
    }
    let candidate = reader
        .lookup_action_result_lazy(&producer)
        .await
        .unwrap()
        .unwrap();
    assert!(reader.take_prefetched_file(&large).await.is_none());
    reader.use_validated_result(&producer, &candidate.result);
    reader.use_validated_result(&actions[0].0, &actions[0].1);
    let file = reader.take_prefetched_file(&large).await.unwrap();
    assert_eq!(std::fs::read(file.file.path()).unwrap(), vec![42; 65536]);

    // What the local cache keeps: a bundled result fills a gap, and replaces
    // the one that was there only when the build reused it and nothing newer
    // was stored since.
    let (producer, newer) = (&producer, other(2));
    local.put_action_result(producer, &newer).await.unwrap();
    reader.flush_pending_mirrors().await;
    for (action, expected) in [
        (&actions[0].0, &actions[0].1),
        (&actions[1].0, &other(1)),
        (&actions[2].0, &actions[2].1),
        (producer, &newer),
    ] {
        let kept = local.lookup_action_result(action).await.unwrap().unwrap();
        assert_eq!(&kept.result, expected);
    }
}
