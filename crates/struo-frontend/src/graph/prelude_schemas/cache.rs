use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{evaluate_prelude_exports, PreludeExports, TargetKindSchema};

mod format;
use format::{Record, RecordRef};
mod identity;

const MAX_RECORD_BYTES: u64 = 8 * 1024 * 1024;
#[allow(unexpected_cfgs)]
const EMBEDDED_SCHEMAS: &[u8] = {
    #[cfg(struo_embedded_prelude_exports)]
    {
        include_bytes!(concat!(env!("OUT_DIR"), "/prelude-schemas.bin"))
    }
    #[cfg(not(struo_embedded_prelude_exports))]
    {
        &[]
    }
};

pub(super) fn load_built_in() -> PreludeExports {
    if !EMBEDDED_SCHEMAS.is_empty() {
        let source = crate::modules::built_in_module_source();
        if let Some(exports) = embedded_exports(source, EMBEDDED_SCHEMAS) {
            tracing::debug!("loaded embedded built-in prelude schemas");
            return exports;
        }
    }
    let digest = crate::modules::built_in_module_source_digest();
    let cache_path = path_for_digest(&digest);
    if let Some(exports) = cache_path.as_deref().and_then(read) {
        tracing::debug!("reused cached built-in prelude schemas");
        return exports;
    }
    tracing::debug!("evaluating built-in prelude schemas");
    let exports = evaluate_prelude_exports(crate::modules::built_in_module_source());
    if let Some(path) = cache_path.as_deref() {
        if write(path, &exports).is_none() {
            tracing::debug!("built-in prelude schemas were not persisted");
        }
    }
    exports
}

pub(super) fn load(source: &str) -> PreludeExports {
    if let Some(exports) = embedded_exports(source, EMBEDDED_SCHEMAS) {
        tracing::debug!("loaded embedded built-in prelude schemas");
        return exports;
    }
    load_at(source, path(source).as_deref())
}

fn embedded_exports(source: &str, snapshot: &[u8]) -> Option<PreludeExports> {
    let (digest, record) = snapshot.split_first_chunk::<32>()?;
    if record.len() as u64 > MAX_RECORD_BYTES
        || !crate::modules::is_built_in_module_source(source)
        || *digest != <[u8; 32]>::from(Sha256::digest(source.as_bytes()))
    {
        return None;
    }
    let exports = serde_json::from_slice::<Record>(record)
        .ok()?
        .into_exports()?;
    (exports.built_in_target_kinds.is_none()
        && exports
            .target_kinds
            .as_ref()
            .is_ok_and(|kinds| !kinds.is_empty()))
    .then_some(exports)
}

pub(crate) fn remember_compiled_prelude_schemas(
    source: &str,
    target_kinds: &[TargetKindSchema],
    module: &starlark::environment::Module<'_>,
) {
    // A full prelude with workspace modules also needs the intermediate built-in exports.
    if target_kinds.is_empty() || crate::modules::starts_with_built_in_module_source(source) {
        return;
    }
    if let Some(path) = path(source).filter(|path| !path.is_file()) {
        let exports = PreludeExports {
            built_in_target_kinds: None,
            target_kinds: Ok(target_kinds.to_vec()),
            native_projects: crate::native_project::native_project_schemas_from_module(module),
        };
        if write(&path, &exports).is_some() {
            tracing::debug!("persisted schemas from the compiled prelude");
        }
    }
}

fn executable_identity() -> Option<&'static str> {
    static EXECUTABLE: OnceLock<Option<String>> = OnceLock::new();
    EXECUTABLE.get_or_init(identity::current).as_deref()
}

fn path(source: &str) -> Option<PathBuf> {
    executable_identity().map(|identity| {
        struo_foundation::Xdg::from_env()
            .cache_home
            .join("struo/schemas")
            .join(key(source, identity))
    })
}

fn path_for_digest(source_digest: &[u8; 32]) -> Option<PathBuf> {
    executable_identity().map(|identity| {
        struo_foundation::Xdg::from_env()
            .cache_home
            .join("struo/schemas")
            .join(key_for_digest(source_digest, identity))
    })
}

fn key_for_digest(source_digest: &[u8; 32], executable: &str) -> String {
    let mut hash = blake3::Hasher::new();
    hash.update(b"struo.schemas.digest.v1\0");
    hash.update(&(executable.len() as u64).to_le_bytes());
    hash.update(executable.as_bytes());
    hash.update(source_digest);
    hash.finalize().to_hex().to_string()
}

fn key(source: &str, executable: &str) -> String {
    let mut hash = blake3::Hasher::new();
    hash.update(b"struo.schemas.v6\0");
    hash.update(&(executable.len() as u64).to_le_bytes());
    hash.update(executable.as_bytes());
    hash.update(source.as_bytes());
    hash.finalize().to_hex().to_string()
}

fn load_at(source: &str, path: Option<&Path>) -> PreludeExports {
    if let Some(exports) = path.and_then(read) {
        tracing::debug!("reused cached prelude schemas");
        return exports;
    }
    tracing::debug!("evaluating prelude schemas");
    let exports = evaluate_prelude_exports(source);
    if let Some(path) = path {
        if write(path, &exports).is_none() {
            tracing::debug!("prelude schemas were not persisted");
        }
    }
    exports
}

fn read(path: &Path) -> Option<PreludeExports> {
    let file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len > MAX_RECORD_BYTES {
        return None;
    }
    read_exact_record(file, usize::try_from(len).ok()?)
}

fn read_exact_record(mut reader: impl Read, len: usize) -> Option<PreludeExports> {
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes).ok()?;
    if reader.read(&mut [0]).ok()? != 0 {
        return None;
    }
    serde_json::from_slice::<Record>(&bytes)
        .ok()?
        .into_exports()
}

fn write(path: &Path, exports: &PreludeExports) -> Option<()> {
    let record = RecordRef::new(exports)?;
    let parent = path.parent()?;
    std::fs::create_dir_all(parent).ok()?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).ok()?;
    {
        let mut writer = BufWriter::new(temp.as_file_mut());
        record
            .serialize(&mut serde_json::Serializer::new(&mut writer))
            .ok()?;
        writer.flush().ok()?;
    }
    if temp.as_file().metadata().ok()?.len() > MAX_RECORD_BYTES {
        return None;
    }
    temp.persist(path).ok()?;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_schemas_match_full_evaluation_and_reject_other_sources() {
        let source = crate::modules::built_in_module_source();
        let extended = format!("{source}\ncustom = target_kind(docs = \"Workspace kind\")\n");
        let full = evaluate_prelude_exports(&format!("\n{source}"));
        let mut snapshot = Sha256::digest(source.as_bytes()).to_vec();
        serde_json::to_writer(&mut snapshot, &RecordRef::new(&full).unwrap()).unwrap();
        assert!(embedded_exports(&extended, &snapshot).is_none());
        snapshot[0] ^= 1;
        assert!(embedded_exports(source, &snapshot).is_none());
        snapshot[0] ^= 1;
        for input in [&snapshot[..], EMBEDDED_SCHEMAS] {
            if !input.is_empty() {
                let embedded = embedded_exports(source, input).unwrap();
                assert_eq!(embedded.target_kinds, full.target_kinds);
                assert_eq!(embedded.native_projects, full.native_projects);
            }
        }
    }

    #[test]
    fn cache_key_uses_versioned_and_framed_content() {
        let framed = b"struo.schemas.v6\0\x02\0\0\0\0\0\0\0abc";
        assert_eq!(key("c", "ab"), blake3::hash(framed).to_hex().as_str());
        assert_ne!(key("c", "ab"), key("bc", "a"));
    }

    #[test]
    fn cached_exports_preserve_resolvers_examples_and_native_projects() {
        let temp = tempfile::tempdir().unwrap();
        let combined = format!(
            "{}\nfixture = target_kind(docs = \"Workspace kind\")\nzig_binary = target_kind(docs = \"Overridden kind\")\n",
            crate::modules::built_in_module_source()
        );
        let source = combined.as_str();
        let path = temp.path().join(key(source, "binary-a"));
        let evaluated = load_at(source, Some(&path));
        let bytes = std::fs::read(&path).unwrap();
        let record: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let merged = record["target_kinds"].as_array().unwrap();
        assert_eq!(
            merged
                .iter()
                .filter(|kind| kind.get("Inline").is_some())
                .count(),
            2
        );
        let cached = read(&path).expect("persisted schemas");
        assert_eq!(
            cached.built_in_target_kinds,
            evaluated.built_in_target_kinds
        );
        let built_in = cached
            .built_in_target_kinds
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap();
        assert!(!built_in.iter().any(|kind| kind.kind == "fixture"));
        assert!(cached
            .target_kinds
            .as_ref()
            .unwrap()
            .iter()
            .any(|kind| kind.kind == "fixture"));
        assert_eq!(cached.target_kinds, evaluated.target_kinds);
        assert!(cached
            .target_kinds
            .as_ref()
            .unwrap()
            .iter()
            .any(|schema| { schema.kind == "zig_binary" && schema.docs == "Overridden kind" }));
        assert_eq!(cached.native_projects, evaluated.native_projects);
        assert!(cached
            .target_kinds
            .as_ref()
            .unwrap()
            .iter()
            .any(|kind| kind.has_resolver));
        assert!(cached
            .target_kinds
            .as_ref()
            .unwrap()
            .iter()
            .any(|kind| !kind.examples.is_empty()));
        assert_ne!(key(source, "binary-a"), key(source, "binary-b"));
        assert_ne!(
            key(source, "binary-a"),
            key(&format!("{source}\n"), "binary-a")
        );
        for indexes in [&[usize::MAX][..], &[0, 0][..]] {
            let mut corrupt = record.clone();
            corrupt["target_kinds"] = serde_json::Value::Array(
                indexes
                    .iter()
                    .map(|index| serde_json::json!({"BuiltIn": index}))
                    .collect(),
            );
            std::fs::write(&path, serde_json::to_vec(&corrupt).unwrap()).unwrap();
            assert!(read(&path).is_none());
        }
        std::fs::write(&path, b"{truncated").unwrap();
        assert_eq!(
            load_at(source, Some(&path)).target_kinds,
            evaluated.target_kinds
        );
        assert_eq!(
            load_at(source, Some(temp.path())).native_projects,
            evaluated.native_projects
        );
    }

    #[test]
    fn evaluation_errors_are_not_persisted() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("invalid");
        let source = "bad = target_kind(";
        let evaluated = evaluate_prelude_exports(source);
        let cached = load_at(source, Some(&path));
        assert_eq!(cached.target_kinds, evaluated.target_kinds);
        assert_eq!(cached.native_projects, evaluated.native_projects);
        assert!(!path.exists());
    }

    #[test]
    fn cached_schema_reader_rejects_size_changes_and_invalid_records() {
        let valid = br#"{"built_in_target_kinds":null,"target_kinds":[],"native_projects":[]}"#;
        assert!(read_exact_record(&valid[..], valid.len()).is_some());
        assert!(read_exact_record(&valid[..], valid.len() + 1).is_none());
        let mut grown = valid.to_vec();
        grown.push(b' ');
        assert!(read_exact_record(&grown[..], valid.len()).is_none());
        assert!(read_exact_record(&b"{truncated"[..], 10).is_none());
    }
}
