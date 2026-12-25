use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Spec {
    pub scratch: PathBuf,
    pub program: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Install the seccomp filter in the helper instead of through
    /// bubblewrap, with network binding allowed when true. Set for a traced
    /// command, whose tracer runs between bubblewrap and the helper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seccomp: Option<bool>,
}

pub(super) fn write(path: &Path, spec: &Spec) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    let writer = LimitedWriter {
        file,
        remaining: MAX_BYTES,
    };
    serde_json::to_writer(writer, spec)?;
    Ok(())
}

pub(super) fn read(path: &Path) -> io::Result<Spec> {
    let file = File::open(path)?;
    if file.metadata()?.len() > MAX_BYTES {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_large());
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn too_large() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "read-only helper specification exceeds 8 MiB",
    )
}

struct LimitedWriter {
    file: File,
    remaining: u64,
}

impl Write for LimitedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.remaining {
            return Err(too_large());
        }
        let written = self.file.write(bytes)?;
        self.remaining -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_oversized_sparse_input_before_reading() {
        let file = tempfile::NamedTempFile::new().unwrap();
        file.as_file().set_len(MAX_BYTES + 1).unwrap();
        assert_eq!(
            read(file.path()).err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn rejects_oversized_output_without_buffering_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("spec");
        let spec = Spec {
            scratch: directory.path().into(),
            program: "true".into(),
            args: vec!["x".repeat(usize::try_from(MAX_BYTES).unwrap())],
            env: BTreeMap::new(),
            seccomp: None,
        };
        assert!(write(&path, &spec).is_err());
        assert!(path.metadata().unwrap().len() <= MAX_BYTES);
    }
}
