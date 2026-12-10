//! Finding host spellings of roots in outputs, and rewriting them to
//! placeholders where the action allows it.
//!
//! Files stream through a bounded buffer. A window keeps the last
//! `longest spelling - 1` bytes of each chunk, so a spelling split across
//! chunks is still found, and the longest spelling wins where several start
//! at the same byte.

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use aho_corasick::{AhoCorasick, MatchKind};

const CHUNK: usize = 64 * 1024;

/// The host spellings to look for. A spelling with a replacement is a root
/// path; one without is an ancestor directory, which has no placeholder.
pub(crate) struct Spellings {
    matcher: AhoCorasick,
    replacements: Vec<Option<Vec<u8>>>,
    longest: usize,
}

impl Spellings {
    pub(crate) fn new(spellings: Vec<(Vec<u8>, Option<String>)>) -> io::Result<Option<Self>> {
        let longest = spellings.iter().map(|(text, _)| text.len()).max();
        let Some(longest) = longest.filter(|longest| *longest > 0) else {
            return Ok(None);
        };
        let matcher = AhoCorasick::builder()
            .match_kind(MatchKind::LeftmostLongest)
            .ascii_case_insensitive(cfg!(target_os = "macos"))
            .build(spellings.iter().map(|(text, _)| text))
            .map_err(io::Error::other)?;
        Ok(Some(Self {
            matcher,
            replacements: spellings
                .into_iter()
                .map(|(_, replacement)| replacement.map(String::into_bytes))
                .collect(),
            longest,
        }))
    }

    /// Files and symlinks below `output` that still hold a spelling after
    /// rewriting, when `rewrite` is set, every rewritable one.
    pub(crate) fn leaks(&self, output: &Path, rewrite: bool) -> io::Result<Vec<PathBuf>> {
        let mut leaked = Vec::new();
        self.visit(output, rewrite, &mut leaked)?;
        Ok(leaked)
    }

    fn visit(&self, path: &Path, rewrite: bool, leaked: &mut Vec<PathBuf>) -> io::Result<()> {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        if meta.file_type().is_symlink() {
            let target = fs::read_link(path)?;
            if self.matcher.is_match(target.as_os_str().as_encoded_bytes()) {
                leaked.push(path.to_path_buf());
            }
        } else if meta.is_dir() {
            let mut children = fs::read_dir(path)?
                .map(|child| child.map(|child| child.path()))
                .collect::<io::Result<Vec<_>>>()?;
            children.sort();
            for child in children {
                self.visit(&child, rewrite, leaked)?;
            }
        } else if meta.is_file() && self.file(path, rewrite)? {
            leaked.push(path.to_path_buf());
        }
        Ok(())
    }

    /// Whether `path` holds a spelling that remains after rewriting.
    fn file(&self, path: &Path, rewrite: bool) -> io::Result<bool> {
        let mut input = File::open(path)?;
        let staged = path.with_file_name(format!(
            ".{}.struo-normalize",
            path.file_name().unwrap_or_default().to_string_lossy()
        ));
        let mut output = if rewrite {
            Some(BufWriter::new(File::create(&staged)?))
        } else {
            None
        };
        let mut buffer = Vec::with_capacity(CHUNK + self.longest);
        let mut chunk = vec![0; CHUNK];
        let mut leaked = false;
        let mut replaced = false;
        loop {
            let count = input.read(&mut chunk)?;
            let end = count == 0;
            buffer.extend_from_slice(&chunk[..count]);
            let safe = if end {
                buffer.len()
            } else {
                buffer.len().saturating_sub(self.longest - 1)
            };
            let mut position = 0;
            for found in self.matcher.find_iter(&buffer) {
                if found.start() >= safe {
                    break;
                }
                let replacement = &self.replacements[found.pattern().as_usize()];
                match (replacement, output.as_mut()) {
                    (Some(replacement), Some(output)) => {
                        output.write_all(&buffer[position..found.start()])?;
                        output.write_all(replacement)?;
                        position = found.end();
                        replaced = true;
                    }
                    _ => leaked = true,
                }
            }
            let kept = safe.max(position);
            if let Some(output) = output.as_mut() {
                output.write_all(&buffer[position..kept])?;
            }
            buffer.drain(..kept);
            if end {
                break;
            }
        }
        match output {
            Some(output) if replaced && !leaked => {
                output.into_inner().map_err(io::Error::other)?.sync_all()?;
                fs::set_permissions(&staged, fs::metadata(path)?.permissions())?;
                fs::rename(&staged, path)?;
            }
            Some(_) => fs::remove_file(&staged)?,
            None => {}
        }
        Ok(leaked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spellings(chunk_offset: usize) -> (tempfile::TempDir, Spellings, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let spellings = Spellings::new(vec![
            (b"/opt/compiler".to_vec(), Some("{{root}}".into())),
            (b"/opt/compiler-12.4".to_vec(), Some("{{real}}".into())),
            (b"/opt".to_vec(), None),
        ])
        .unwrap()
        .unwrap();
        let file = dir.path().join("out.txt");
        let mut contents = vec![b'.'; CHUNK - chunk_offset];
        contents.extend_from_slice(b"/opt/compiler-12.4/include and /opt/compiler/lib");
        fs::write(&file, contents).unwrap();
        (dir, spellings, file)
    }

    #[test]
    fn rewrites_the_longest_spelling_even_across_chunks() {
        for offset in [0, 1, 5, 10, 17] {
            let (_dir, spellings, file) = spellings(offset);
            assert!(spellings.leaks(&file, true).unwrap().is_empty());
            let rewritten = fs::read(&file).unwrap();
            assert!(
                rewritten.ends_with(b"{{real}}/include and {{root}}/lib"),
                "offset {offset}: {}",
                String::from_utf8_lossy(&rewritten[CHUNK - offset..])
            );
        }
    }

    #[test]
    fn reports_leaks_without_rewriting_and_ancestors_always() {
        let (dir, spellings, file) = spellings(3);
        let before = fs::read(&file).unwrap();
        assert_eq!(
            spellings.leaks(dir.path(), false).unwrap(),
            std::slice::from_ref(&file)
        );
        assert_eq!(fs::read(&file).unwrap(), before);

        fs::write(&file, "cd /opt/compiler && ls /opt/other").unwrap();
        assert_eq!(
            spellings.leaks(&file, true).unwrap(),
            std::slice::from_ref(&file)
        );
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "cd /opt/compiler && ls /opt/other"
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
