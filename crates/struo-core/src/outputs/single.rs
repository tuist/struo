use std::io::{Read, Seek};
use std::path::Path;
use std::sync::Arc;

use crate::directory_blob::{
    is_directory_blob, prepare_directory, Preparation, PreparedDirectory,
    ATOMIC_DIRECTORY_BLOB_MAGIC,
};
use crate::file_blob::{read_file_blob_mode, FILE_BLOB_MAGIC};
use crate::restore_file::{self, PreparedFile};
use crate::{Error, ResourcePermit, Result};

use super::{PrefetchedOutput, StagingDir};

enum Prepared<R, G> {
    Directory(PreparedDirectory<R, G>),
    File {
        file: PreparedFile,
        _input: R,
        _owner: G,
    },
    Unavailable(R),
}

async fn prepare_file<R: Read + Send + 'static, G: Send + 'static>(
    logical_path: &str,
    destination: &Path,
    mut input: R,
    encoded: bool,
    owner: G,
) -> Result<Prepared<R, G>> {
    let path = logical_path.to_string();
    let error_path = path.clone();
    let destination = destination.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mode = if encoded {
            read_file_blob_mode(&path, &mut input)?
        } else {
            0o755
        };
        let file =
            restore_file::prepare(&destination, &mut input, mode, None).map_err(|source| {
                Error::RestoreOutput {
                    path: path.clone(),
                    source,
                }
            })?;
        Ok(Prepared::File {
            file,
            _input: input,
            _owner: owner,
        })
    })
    .await
    .map_err(|source| Error::RestoreOutput {
        path: error_path,
        source: std::io::Error::other(source.to_string()),
    })?
}

pub(super) async fn restore(
    output: PrefetchedOutput,
    workspace: &Path,
    staging: Arc<StagingDir>,
    permit: Arc<ResourcePermit>,
) -> Result<()> {
    let destination = workspace.join(&output.rel);
    match output.blob {
        super::RestoredBlob::ReadyFile { file, mode } => super::commit::run(|| {
            super::with_output_lock(workspace, || {
                if super::existing_output_matches_digest(&destination, output.digest) {
                    return Ok(());
                }
                crate::restore_file::publish_prepared(&destination, file, mode).map_err(|source| {
                    Error::RestoreOutput {
                        path: output.rel.clone(),
                        source,
                    }
                })
            })
        }),
        super::RestoredBlob::Staged(blob) => {
            let mut input = blob.into_reader()?;
            let mut prefix = [0_u8; 32];
            let mut count = 0;
            while count < prefix.len() {
                let read =
                    input
                        .read(&mut prefix[count..])
                        .map_err(|source| Error::RestoreOutput {
                            path: output.rel.clone(),
                            source,
                        })?;
                if read == 0 {
                    break;
                }
                count += read;
            }
            input.rewind().map_err(|source| Error::RestoreOutput {
                path: output.rel.clone(),
                source,
            })?;
            let atomic = prefix[..count].starts_with(ATOMIC_DIRECTORY_BLOB_MAGIC)
                || prefix[..count].starts_with(crate::execute::git::snapshot::MAGIC);
            let limits = crate::RemoteIoLimits::default().for_memory(permit.request().memory_bytes);
            let prepared = if is_directory_blob(&prefix[..count]) {
                match prepare_directory(&output.rel, &destination, input, (staging, permit)).await?
                {
                    Preparation::Ready(tree) => Prepared::Directory(tree),
                    Preparation::Unavailable(input) => Prepared::Unavailable(input),
                }
            } else if !prefix[..count].starts_with(crate::execute::git::snapshot::MAGIC) {
                let encoded = prefix[..count].starts_with(FILE_BLOB_MAGIC);
                prepare_file(&output.rel, &destination, input, encoded, (staging, permit)).await?
            } else {
                Prepared::Unavailable(input)
            };
            super::commit::run(|| {
                super::with_output_lock(workspace, || {
                    if !atomic && super::existing_output_matches_digest(&destination, output.digest)
                    {
                        return Ok(());
                    }
                    match prepared {
                        Prepared::Directory(tree) => tree.publish(&output.rel, &destination),
                        Prepared::File { file, .. } => {
                            file.publish(&destination)
                                .map_err(|source| Error::RestoreOutput {
                                    path: output.rel.clone(),
                                    source,
                                })
                        }
                        Prepared::Unavailable(input) => super::restore_prefetched_output(
                            &output.rel,
                            &destination,
                            input,
                            false,
                            limits,
                        ),
                    }
                })
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Action, CopyPathMode, ResourceLimits, ResourcePool, ResourceRequest, WorkspacePath,
    };
    use struo_cas::CacheProvider;

    #[tokio::test]
    async fn scoped_existing_roots_and_multi_outputs_keep_ordered_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let cache = CacheProvider::open_local(temp.path().join("cas"));
        let source = temp.path().join("source");
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir(source.join("input")).unwrap();
        std::fs::write(source.join("input/child"), b"parent bytes").unwrap();
        std::fs::write(source.join("input/sibling"), b"sibling").unwrap();
        let action = Action::CopyPath {
            sources: vec![WorkspacePath::try_from("input").unwrap()],
            destination: WorkspacePath::try_from("tree").unwrap(),
            mode: CopyPathMode::Tree,
            input_digest: None,
        };
        let parent = crate::run_uncached(&action, &source, &cache, false)
            .await
            .unwrap();
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(
            1,
            1024 * 1024 * 1024,
        )));
        let workspace = temp.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        std::fs::create_dir(workspace.join("tree")).unwrap();
        std::fs::write(workspace.join("tree/old"), b"old").unwrap();
        let permit = pool.acquire(ResourceRequest::default()).await;
        crate::with_resource_permit(permit, super::super::restore(&parent, &workspace, &cache))
            .await
            .unwrap();
        assert!(!workspace.join("tree/old").exists());
        assert_eq!(
            std::fs::read(workspace.join("tree/child")).unwrap(),
            b"parent bytes"
        );
        std::fs::remove_dir_all(workspace.join("tree")).unwrap();
        let mut multiple = parent;
        multiple.outputs.insert(
            "tree/child".to_string(),
            cache.put_blob(b"child bytes").await.unwrap(),
        );
        let permit = pool.acquire(ResourceRequest::default()).await;
        crate::with_resource_permit(permit, super::super::restore(&multiple, &workspace, &cache))
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(workspace.join("tree/child")).unwrap(),
            b"child bytes"
        );
        assert_eq!(
            std::fs::read(workspace.join("tree/sibling")).unwrap(),
            b"sibling"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn single_file_blobs_stage_privately_without_holding_output_restore_gate() {
        use std::collections::BTreeMap;
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, Instant};

        let temp = tempfile::tempdir().unwrap();
        let cache = CacheProvider::open_local(temp.path().join("cas"));
        let source = temp.path().join("source");
        std::fs::create_dir(&source).unwrap();
        let src_file = source.join("tool");
        std::fs::write(&src_file, vec![0x5a_u8; 256 * 1024]).unwrap();
        std::fs::set_permissions(&src_file, std::fs::Permissions::from_mode(0o750)).unwrap();
        let encoded_blob = crate::file_blob::capture_file_blob(&src_file).unwrap();
        let encoded_digest = cache.put_blob(&encoded_blob).await.unwrap();
        let legacy_digest = cache.put_blob(b"legacy raw payload").await.unwrap();

        let workspace = temp.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let encoded_dir = workspace.join("out");
        std::fs::create_dir(&encoded_dir).unwrap();
        let legacy_dir = workspace.join("legacy");
        std::fs::create_dir(&legacy_dir).unwrap();

        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(
            2,
            1024 * 1024 * 1024,
        )));

        // Hold the process-global output restore gate on a dedicated thread so
        // neither restore can publish yet. Both must still stage their private
        // temp files in parallel while the gate is held.
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let gate_thread = std::thread::spawn(move || {
            let _gate = super::super::output_restore_gate();
            locked_tx.send(()).unwrap();
            let _ = release_rx.recv();
        });
        locked_rx.recv().unwrap();

        let single = |path: &str, digest| struo_cas::ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::from([(path.to_string(), digest)]),
        };
        let encoded_result = single("out/tool", encoded_digest);
        let legacy_result = single("legacy/raw", legacy_digest);

        let p1 = pool.acquire(ResourceRequest::default()).await;
        let p2 = pool.acquire(ResourceRequest::default()).await;
        let (ws1, ws2, c1, c2) = (
            workspace.clone(),
            workspace.clone(),
            cache.clone(),
            cache.clone(),
        );
        let t1 = tokio::spawn(crate::with_resource_permit(p1, async move {
            super::super::restore(&encoded_result, &ws1, &c1).await
        }));
        let t2 = tokio::spawn(crate::with_resource_permit(p2, async move {
            super::super::restore(&legacy_result, &ws2, &c2).await
        }));

        let encoded_staged = || {
            std::fs::read_dir(workspace.join(".struo/tmp"))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|dir| std::fs::read_dir(dir.path()).ok())
                .flatten()
                .flatten()
                .any(|file| {
                    file.metadata()
                        .is_ok_and(|metadata| metadata.len() == 256 * 1024)
                })
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if encoded_staged() && std::fs::read_dir(&legacy_dir).unwrap().count() > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(encoded_staged());
        assert!(std::fs::read_dir(&legacy_dir).unwrap().count() > 0);
        assert!(!workspace.join("out/tool").exists());
        assert!(!workspace.join("legacy/raw").exists());

        release_tx.send(()).unwrap();
        gate_thread.join().unwrap();
        t1.await.unwrap().unwrap();
        t2.await.unwrap().unwrap();

        assert_eq!(
            std::fs::read(workspace.join("out/tool")).unwrap(),
            vec![0x5a_u8; 256 * 1024]
        );
        assert_eq!(
            std::fs::metadata(workspace.join("out/tool"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o750
        );
        assert_eq!(
            std::fs::read(workspace.join("legacy/raw")).unwrap(),
            b"legacy raw payload"
        );
        assert_eq!(
            std::fs::metadata(workspace.join("legacy/raw"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
        // No leftover staging files remain after publish.
        assert_eq!(std::fs::read_dir(&encoded_dir).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(&legacy_dir).unwrap().count(), 1);
    }
}
