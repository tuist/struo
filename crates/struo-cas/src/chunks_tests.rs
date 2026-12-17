use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use tempfile::TempDir;

use crate::{ActionResult, Cas, Digest};

fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect()
}

async fn put_chunked(cas: &Cas, bytes: &[u8]) -> Digest {
    let owned = bytes.to_vec();
    cas.put_produced_chunked((), Some(owned.len() as u64), move |writer| {
        writer.write_all(&owned)
    })
    .await
    .unwrap()
}

fn stored_bytes(cas: &Cas) -> u64 {
    walkdir(&cas.blobs_dir())
}

fn walkdir(dir: &std::path::Path) -> u64 {
    std::fs::read_dir(dir).map_or(0, |entries| {
        entries
            .map(|entry| {
                let entry = entry.unwrap();
                let metadata = entry.metadata().unwrap();
                if metadata.is_dir() {
                    walkdir(&entry.path())
                } else {
                    metadata.len()
                }
            })
            .sum()
    })
}

#[tokio::test]
async fn every_reader_returns_the_bytes_of_a_chunked_blob() {
    let tmp = TempDir::new().unwrap();
    let cas = Cas::open(tmp.path().join("cas"));
    let bytes = noise(12 << 20, 1);
    let digest = put_chunked(&cas, &bytes).await;

    assert_eq!(digest, Digest::of_bytes(&bytes));
    let list = std::fs::read(cas.blob_path(&digest)).unwrap();
    assert!(super::is_list(&list), "a 12 MiB blob is stored as chunks");
    assert!(list.len() < 4096);
    assert_eq!(cas.blob_size(&digest).await.unwrap(), bytes.len() as u64);

    assert_eq!(cas.get_blob(&digest).await.unwrap(), bytes);
    assert_eq!(
        cas.get_blob_bounded(&digest, bytes.len(), ())
            .await
            .unwrap()
            .unwrap(),
        bytes
    );
    assert!(cas
        .get_blob_bounded(&digest, bytes.len() - 1, ())
        .await
        .unwrap()
        .is_none());
    let copied = tmp.path().join("copied");
    cas.copy_blob_to_file(&digest, &copied).await.unwrap();
    assert_eq!(std::fs::read(&copied).unwrap(), bytes);
    let staged = cas.stage_blob(&digest, tmp.path()).await.unwrap();
    let mut read = Vec::new();
    std::io::Read::read_to_end(&mut staged.into_reader().unwrap(), &mut read).unwrap();
    assert_eq!(read, bytes);
    let sink = cas
        .stream_blob_to_sink_guarded(&digest, Vec::new(), ())
        .await
        .unwrap();
    assert_eq!(sink, bytes);
}

#[tokio::test]
async fn an_insertion_stores_only_the_chunks_around_it() {
    let tmp = TempDir::new().unwrap();
    let cas = Cas::open(tmp.path());
    let first = noise(16 << 20, 2);
    put_chunked(&cas, &first).await;
    let before = stored_bytes(&cas);

    // An insertion shifts every later byte. Fixed-size chunks would all
    // change; content-defined ones resynchronize after the edit.
    let mut second = first[..5 << 20].to_vec();
    second.extend_from_slice(b"a few inserted bytes");
    second.extend_from_slice(&first[5 << 20..]);
    let digest = put_chunked(&cas, &second).await;

    let added = stored_bytes(&cas) - before;
    assert!(
        added < 9 << 20,
        "stored {added} more bytes for a 20-byte insertion"
    );
    assert_eq!(cas.get_blob(&digest).await.unwrap(), second);
}

#[tokio::test]
async fn a_corrupt_chunk_is_removed_rather_than_reused() {
    let tmp = TempDir::new().unwrap();
    let cas = Cas::open(tmp.path());
    let bytes = noise(12 << 20, 3);
    let digest = put_chunked(&cas, &bytes).await;
    let list = super::ChunkList::parse(&std::fs::read(cas.blob_path(&digest)).unwrap()).unwrap();
    let (victim, _) = list.chunks[1];
    let path = cas.blob_path(&victim);
    let mut stored = std::fs::read(&path).unwrap();
    let middle = stored.len() / 2;
    stored[middle] ^= 0xff;
    std::fs::write(&path, stored).unwrap();

    let error = cas.get_blob(&digest).await.unwrap_err();
    assert!(error.is_corrupt(), "{error}");
    assert!(!path.exists(), "the corrupt chunk was removed");
    assert!(
        !cas.has_blob(&digest).await.unwrap(),
        "the list was quarantined"
    );

    // Storing the same bytes again writes the missing chunk instead of
    // trusting a damaged one.
    put_chunked(&cas, &bytes).await;
    assert_eq!(cas.get_blob(&digest).await.unwrap(), bytes);
}

#[tokio::test]
async fn collection_keeps_the_chunks_of_a_referenced_blob_and_frees_them_with_it() {
    let tmp = TempDir::new().unwrap();
    let cas = Cas::open(tmp.path());
    let bytes = noise(12 << 20, 4);
    let digest = put_chunked(&cas, &bytes).await;
    let action = Digest::of_bytes(b"action");
    cas.put_action_result(
        &action,
        &ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::from([("out".to_string(), digest)]),
        },
    )
    .await
    .unwrap();
    let orphan = cas.put_blob(&noise(1 << 20, 5)).await.unwrap();
    // Make the chunks the oldest blobs, so a collector that missed their
    // reference would take one of them before the orphan.
    let list = super::ChunkList::parse(&std::fs::read(cas.blob_path(&digest)).unwrap()).unwrap();
    let age = |path: std::path::PathBuf, seconds: u64| {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    };
    for (chunk, _) in &list.chunks {
        age(cas.blob_path(chunk), 1000);
    }
    age(cas.blob_path(&orphan), 2000);

    let total = cas
        .gc(u64::MAX, Duration::ZERO, true)
        .await
        .unwrap()
        .bytes_before;
    cas.gc(total - 1, Duration::ZERO, false).await.unwrap();
    assert!(!cas.has_blob(&orphan).await.unwrap());
    assert_eq!(cas.get_blob(&digest).await.unwrap(), bytes);

    cas.forget_action(&action).await.unwrap();
    cas.gc(1, Duration::ZERO, false).await.unwrap();
    assert_eq!(
        stored_bytes(&cas),
        0,
        "no chunk outlives its last reference"
    );
}
