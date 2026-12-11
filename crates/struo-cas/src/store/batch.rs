#[cfg(target_vendor = "apple")]
use std::collections::BTreeMap;
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::{blob, filesystem, Cas, Digest, Error, Result};

struct Batch<'a> {
    cas: &'a Cas,
    shards: BTreeSet<PathBuf>,
    pending: HashMap<Digest, (tempfile::TempPath, PathBuf)>,
    #[cfg(target_vendor = "apple")]
    devices: BTreeMap<u64, (File, PathBuf)>,
}

impl Cas {
    pub(crate) fn put_blob_batch<T, E>(
        &self,
        write: impl FnOnce(&mut dyn FnMut(&[u8]) -> Result<Digest>) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E>
    where
        E: From<Error>,
    {
        let mut batch = Batch {
            cas: self,
            shards: BTreeSet::new(),
            pending: HashMap::new(),
            #[cfg(target_vendor = "apple")]
            devices: BTreeMap::new(),
        };
        let result = write(&mut |bytes| batch.put(bytes))?;
        batch.publish()?;
        Ok(result)
    }
}

impl Batch<'_> {
    fn put(&mut self, bytes: &[u8]) -> Result<Digest> {
        let digest = Digest::of_bytes(bytes);
        if self.pending.contains_key(&digest) {
            return Ok(digest);
        }
        let destination = self.cas.blob_path(&digest);
        let parent = destination.parent().expect("blob shard has a parent");
        let io_result = (|| {
            if destination.try_exists()? {
                filesystem::mark_used_blocking(&destination);
                return Ok(None);
            }
            if !self.shards.contains(parent) {
                fs::create_dir_all(parent)?;
                self.shards.insert(parent.to_path_buf());
            }
            let mut temporary = tempfile::Builder::new()
                .prefix(".tmp-")
                .tempfile_in(parent)?;
            temporary.write_all(blob::encode_bytes(bytes)?.as_ref())?;
            sync(temporary.as_file())?;
            #[cfg(target_vendor = "apple")]
            self.add_device(&temporary)?;
            Ok(Some(temporary.into_temp_path()))
        })();
        if let Some(temporary) = io_result.map_err(|source| Error::Io {
            path: destination.clone(),
            source,
        })? {
            self.pending.insert(digest, (temporary, destination));
        }
        Ok(digest)
    }

    fn publish(self) -> Result<()> {
        // On Apple systems, fsync submits this descriptor's writes to the
        // device. F_FULLFSYNC drains the whole device, so flush once per
        // device before exposing names and again after syncing the renames.
        #[cfg(target_vendor = "apple")]
        flush_devices(&self.devices)?;
        for (_, (temporary, destination)) in self.pending {
            if let Err(error) = temporary.persist(&destination) {
                if !filesystem::already_placed(&destination) {
                    return Err(Error::Io {
                        path: destination.clone(),
                        source: error.error,
                    });
                }
            }
            let parent = destination.parent().expect("blob shard has a parent");
            sync_directory(parent).map_err(|source| Error::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        #[cfg(target_vendor = "apple")]
        flush_devices(&self.devices)?;
        Ok(())
    }

    #[cfg(target_vendor = "apple")]
    fn add_device(&mut self, temporary: &tempfile::NamedTempFile) -> io::Result<()> {
        use std::collections::btree_map::Entry;
        use std::os::unix::fs::MetadataExt;

        let file = temporary.as_file();
        if let Entry::Vacant(slot) = self.devices.entry(file.metadata()?.dev()) {
            slot.insert((file.try_clone()?, temporary.path().to_path_buf()));
        }
        Ok(())
    }
}

#[cfg(target_vendor = "apple")]
fn flush_devices(devices: &BTreeMap<u64, (File, PathBuf)>) -> Result<()> {
    for (file, path) in devices.values() {
        file.sync_all().map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?;
    }
    Ok(())
}

#[cfg(target_vendor = "apple")]
#[allow(unsafe_code)]
fn sync(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    loop {
        // SAFETY: the borrowed descriptor remains open for the call.
        if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

#[cfg(not(target_vendor = "apple"))]
fn sync(file: &File) -> io::Result<()> {
    file.sync_all()
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    sync(&File::open(path)?)
}

#[cfg(not(unix))]
fn sync_directory(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn garbage_collection_cannot_unlink_a_staged_batch_blob() {
        let root = tempfile::tempdir().unwrap();
        let cas = Cas::open(root.path());
        let publisher = cas.clone();
        let runtime = tokio::runtime::Handle::current();
        let digest = tokio::task::spawn_blocking(move || {
            publisher.put_blob_batch(|put| {
                let digest = put(b"pending output")?;
                let report = runtime.block_on(publisher.gc(0, std::time::Duration::ZERO, false))?;
                assert_eq!(report.bytes_before, 0, "GC counted an unpublished blob");
                Ok::<_, Error>(digest)
            })
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(cas.get_blob(&digest).await.unwrap(), b"pending output");
    }

    #[tokio::test]
    async fn batch_failure_leaves_new_blobs_unpublished() {
        let root = tempfile::tempdir().unwrap();
        let cas = Cas::open(root.path());
        let digest = cas.put_blob(b"existing").await.unwrap();
        let error = cas.put_blob_batch(|put| {
            assert_eq!(put(b"existing")?, digest);
            put(b"new output")?;
            assert!(!cas.blob_path(&Digest::of_bytes(b"new output")).exists());
            Err::<(), _>(Error::Io {
                path: root.path().join("vanished"),
                source: io::ErrorKind::NotFound.into(),
            })
        });
        assert!(error.is_err());
        assert!(cas.has_blob(&digest).await.unwrap());
        assert!(!cas
            .has_blob(&Digest::of_bytes(b"new output"))
            .await
            .unwrap());
    }
}
