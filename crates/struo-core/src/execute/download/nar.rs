use std::fs::{self, File};
use std::io::{self, BufReader, Read as _};
use std::path::Path;

use crate::{RemoteIoLimits, Result};

use super::{extract_zip_symlink, file_error, invalid, set_mode};

pub(super) fn extract(
    archive: &Path,
    destination: &Path,
    limits: RemoteIoLimits,
    expansion: u64,
) -> Result<()> {
    unpack(archive, destination, limits, expansion, None)
}

/// Unpack one member of a private archive forest. Absolute links must name
/// another member under the mount point and become relative inside the forest.
pub fn unpack_nar_member(
    archive: &Path,
    destination: &Path,
    mount: &Path,
    memory: u64,
) -> Result<()> {
    let limits = RemoteIoLimits::default().for_memory(memory);
    let len = archive
        .metadata()
        .map_err(|error| file_error(archive, error))?
        .len();
    if len > limits.max_archive_bytes || !mount.is_absolute() {
        return Err(invalid("invalid archive size or mount point"));
    }
    unpack(
        archive,
        destination,
        limits,
        super::expansion_bound(Some(len), limits),
        Some(mount),
    )
}

fn unpack(
    archive: &Path,
    destination: &Path,
    limits: RemoteIoLimits,
    expansion: u64,
    mount: Option<&Path>,
) -> Result<()> {
    if !cfg!(unix) {
        return Err(invalid("portable NAR extraction requires a Unix host"));
    }
    let file = File::open(archive).map_err(|error| file_error(archive, error))?;
    let decoder = liblzma::stream::Stream::new_stream_decoder(
        limits.max_metadata_bytes,
        liblzma::stream::CONCATENATED,
    )
    .map_err(|error| invalid(format!("opening NAR XZ stream: {error}")))?;
    let mut reader = NarReader {
        input: liblzma::bufread::XzDecoder::new_stream(BufReader::new(file), decoder),
        metadata: limits.max_metadata_bytes,
        entries: limits.max_archive_entries,
        contents: expansion,
    };
    reader.expect("nix-archive-1")?;
    reader.node(destination, Path::new(""), 0, mount)?;
    if reader
        .input
        .read(&mut [0; 1])
        .map_err(|error| read_error(&error))?
        != 0
    {
        return Err(invalid("trailing bytes in NAR"));
    }
    Ok(())
}

struct NarReader<R> {
    input: R,
    metadata: u64,
    entries: usize,
    contents: u64,
}

fn read_error(error: &io::Error) -> crate::Error {
    invalid(format!("reading NAR: {error}"))
}

impl<R: io::Read> NarReader<R> {
    fn consume_metadata(&mut self, len: u64) -> Result<()> {
        self.metadata = self
            .metadata
            .checked_sub(len)
            .ok_or_else(|| invalid("NAR exceeds metadata limit"))?;
        Ok(())
    }

    fn length(&mut self) -> Result<u64> {
        self.consume_metadata(8)?;
        let mut length = [0; 8];
        self.input
            .read_exact(&mut length)
            .map_err(|error| read_error(&error))?;
        Ok(u64::from_le_bytes(length))
    }

    fn padding(&mut self, len: u64) -> Result<()> {
        let pad_len = ((8 - len % 8) % 8) as usize;
        self.consume_metadata(pad_len as u64)?;
        let mut pad = [0; 7];
        self.input
            .read_exact(&mut pad[..pad_len])
            .map_err(|error| read_error(&error))?;
        if pad != [0; 7] {
            return Err(invalid("nonzero NAR padding"));
        }
        Ok(())
    }

    fn field(&mut self) -> Result<String> {
        let len = self.length()?;
        if len > 4096 {
            return Err(invalid("NAR field exceeds size limit"));
        }
        self.consume_metadata(len)?;
        let mut bytes =
            vec![0; usize::try_from(len).map_err(|_| invalid("NAR field exceeds size limit"))?];
        self.input
            .read_exact(&mut bytes)
            .map_err(|error| read_error(&error))?;
        self.padding(len)?;
        String::from_utf8(bytes).map_err(|_| invalid("NAR field is not UTF-8"))
    }

    fn expect(&mut self, token: &str) -> Result<()> {
        if self.field()? != token {
            return Err(invalid(format!("expected NAR token `{token}`")));
        }
        Ok(())
    }

    fn node(
        &mut self,
        root: &Path,
        relative: &Path,
        depth: usize,
        mount: Option<&Path>,
    ) -> Result<()> {
        self.entries = self
            .entries
            .checked_sub(1)
            .ok_or_else(|| invalid("NAR exceeds entry limit"))?;
        if depth > 64 {
            return Err(invalid("NAR exceeds directory depth limit"));
        }
        self.expect("(")?;
        self.expect("type")?;
        let kind = self.field()?;
        if depth == 0 && kind != "directory" {
            return Err(invalid("NAR root must be a directory"));
        }
        let output = root.join(relative);
        match kind.as_str() {
            "directory" => {
                fs::create_dir(&output).map_err(|error| file_error(&output, error))?;
                let mut previous = String::new();
                loop {
                    match self.field()?.as_str() {
                        ")" => return Ok(()),
                        "entry" => {}
                        _ => return Err(invalid("expected NAR directory entry")),
                    }
                    self.expect("(")?;
                    self.expect("name")?;
                    let name = self.field()?;
                    if name <= previous
                        || name == "."
                        || name == ".."
                        || name.contains(['/', '\\', ':', '\0'])
                    {
                        return Err(invalid("unsafe, duplicate, or unsorted NAR entry name"));
                    }
                    self.expect("node")?;
                    self.node(root, &relative.join(&name), depth + 1, mount)?;
                    self.expect(")")?;
                    previous = name;
                }
            }
            "regular" => {
                let token = self.field()?;
                let mode = if token == "executable" {
                    self.expect("")?;
                    self.expect("contents")?;
                    0o755
                } else if token == "contents" {
                    0o644
                } else {
                    return Err(invalid("expected NAR file contents"));
                };
                let len = self.length()?;
                self.contents = self
                    .contents
                    .checked_sub(len)
                    .ok_or_else(|| invalid("NAR exceeds extraction limit"))?;
                let mut file =
                    File::create_new(&output).map_err(|error| file_error(&output, error))?;
                if io::copy(&mut (&mut self.input).take(len), &mut file)
                    .map_err(|error| read_error(&error))?
                    != len
                {
                    return Err(invalid("truncated NAR file contents"));
                }
                self.padding(len)?;
                set_mode(&output, mode)?;
            }
            "symlink" => {
                self.expect("target")?;
                let target = self.field()?;
                if target.is_empty() || target.contains(['\\', ':', '\0']) {
                    return Err(invalid("invalid NAR symlink target"));
                }
                let target = Path::new(&target);
                let result = if let Some(prefix) = mount.filter(|_| target.is_absolute()) {
                    let suffix = target
                        .strip_prefix(prefix)
                        .map_err(|_| invalid("link outside archive forest"))?;
                    let link = Path::new(&"../".repeat(depth)).join(suffix);
                    extract_zip_symlink(&Path::new("member").join(relative), &link, &output)
                } else if mount.is_some() {
                    extract_zip_symlink(&Path::new("member").join(relative), target, &output)
                } else {
                    extract_zip_symlink(relative, target, &output)
                };
                result.map_err(|error| invalid(format!("NAR symlink: {error}")))?;
            }
            _ => return Err(invalid("unsupported NAR node type")),
        }
        self.expect(")")
    }
}
