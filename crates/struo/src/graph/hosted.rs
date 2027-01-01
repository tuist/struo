use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;

use anyhow::ensure;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Deserializer};

use crate::{Cache, Digest};

/// One entry in a [`Graph::from_files`](super::Graph::from_files) snapshot.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum GraphFile {
    /// A UTF-8 file.
    Text(String),
    /// Binary contents with an optional Unix executable bit.
    Bytes {
        /// The file's exact contents.
        #[serde(rename = "base64", deserialize_with = "decode_bytes")]
        bytes: Vec<u8>,
        /// Make the file executable on Unix.
        #[serde(default)]
        executable: bool,
    },
    /// A blob already stored in the build's cache.
    Blob {
        /// BLAKE3 of the contents, not a tree digest.
        digest: Digest,
    },
    /// An empty directory. Parent directories are implicit.
    Directory {
        /// Must be true.
        directory: bool,
    },
}

fn decode_bytes<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<u8>, D::Error> {
    STANDARD
        .decode(String::deserialize(de)?)
        .map_err(serde::de::Error::custom)
}

#[derive(Debug, Deserialize)]
#[serde(try_from = "SnapshotRequest")]
pub(super) struct Snapshot {
    pub version: u32,
    pub files: BTreeMap<String, GraphFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotRequest {
    version: u32,
    starlark: Option<String>,
    #[serde(default)]
    files: BTreeMap<String, GraphFile>,
}

impl TryFrom<SnapshotRequest> for Snapshot {
    type Error = &'static str;

    fn try_from(request: SnapshotRequest) -> Result<Self, Self::Error> {
        let mut snapshot = Self {
            version: request.version,
            files: request.files,
        };
        if let Some(source) = request.starlark {
            snapshot.set_manifest(source)?;
        }
        Ok(snapshot)
    }
}

impl Snapshot {
    pub fn set_manifest(&mut self, source: String) -> Result<(), &'static str> {
        if self.files.contains_key("struo.star") {
            return Err("supply struo.star only once");
        }
        self.files
            .insert("struo.star".into(), GraphFile::Text(source));
        Ok(())
    }

    pub async fn stage(&self, cache: &Cache) -> anyhow::Result<tempfile::TempDir> {
        ensure!(
            self.version == 1,
            "unsupported graph snapshot version {}",
            self.version
        );
        let mut remaining = 64 << 20;
        for (path, entry) in &self.files {
            ensure!(
                path.len() <= 4096
                    && path.split('/').all(|part| {
                        !matches!(part, "" | "." | "..")
                            && !part.eq_ignore_ascii_case(".struo")
                            && !part.contains(['\\', ':', '\0'])
                            && !part.ends_with(['.', ' '])
                    }),
                "invalid snapshot path `{path}`"
            );
            for (slash, _) in path.match_indices('/') {
                ensure!(
                    matches!(
                        self.files.get(&path[..slash]),
                        None | Some(GraphFile::Directory { directory: true })
                    ),
                    "file is a parent of `{path}`"
                );
            }
            let size = match entry {
                GraphFile::Text(text) => text.len(),
                GraphFile::Bytes { bytes, .. } => bytes.len(),
                GraphFile::Directory { directory } => {
                    ensure!(
                        *directory && path != "struo.star",
                        "invalid directory `{path}`"
                    );
                    0
                }
                GraphFile::Blob { .. } => 0,
            };
            ensure!(
                size <= remaining,
                "snapshot exceeds 64 MiB of inline content; use blob digests"
            );
            remaining -= size;
        }
        let scratch = tempfile::tempdir()?;
        for (name, entry) in &self.files {
            let path = scratch.path().join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            if matches!(entry, GraphFile::Directory { .. }) {
                fs::create_dir(&path)?;
                continue;
            }
            let mut output = File::create_new(&path)?;
            match entry {
                GraphFile::Text(text) => output.write_all(text.as_bytes())?,
                GraphFile::Bytes { bytes, executable } => {
                    output.write_all(bytes)?;
                    if *executable {
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::PermissionsExt;
                            output.set_permissions(fs::Permissions::from_mode(0o700))?;
                        }
                        #[cfg(not(unix))]
                        anyhow::bail!("executable inputs require Unix");
                    }
                }
                GraphFile::Blob { digest } => {
                    let blob = tempfile::tempdir()?;
                    let source = blob.path().join("blob");
                    cache.get_blob_to_file(*digest, &source).await?;
                    std::io::copy(&mut File::open(source)?, &mut output)?;
                    ensure!(
                        Digest::of_reader(File::open(path)?)? == *digest,
                        "digest mismatch for `{name}`"
                    );
                }
                GraphFile::Directory { .. } => unreachable!(),
            }
        }
        Ok(scratch)
    }
}
