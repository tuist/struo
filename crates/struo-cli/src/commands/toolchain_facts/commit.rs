//! Committing a toolchain facts record and its sidecars atomically.
//!
//! A refresh holds a lock under `.struo/locks/refresh/` for its lifetime and
//! keeps every temporary file under `.struo/tmp/`, named after that lock, so a
//! later refresh can tell an abandoned file from a live one. Each record is
//! committed under a per-path lock: sidecars first, by content name, then the
//! record by rename, then stale sidecars are removed. A killed refresh leaves
//! the committed state unchanged or fully replaced.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Map, Value};
use struo_frontend::{canonical_json, canonical_sha256, ToolchainInstance, TOOLCHAIN_FACTS_FORMAT};

use super::{InstanceResult, Produced};

/// A completed record and each sidecar's file name and bytes.
type Built = (Map<String, Value>, Vec<(String, Vec<u8>)>);

const MAX_RECORD_BYTES: usize = 16 * 1024 * 1024;
const MAX_SIDECAR_BYTES: usize = 32 * 1024 * 1024;
/// Fields Struo fills in from the instance; producers may not set them.
const RESERVED: &[&str] = &[
    "format",
    "family",
    "selector",
    "platforms",
    "components",
    "sidecars",
    "digest",
];

/// Why one instance was not committed.
#[derive(Debug)]
pub(super) struct Failure {
    code: &'static str,
    message: String,
    repairs: Vec<String>,
}

impl Failure {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            repairs: Vec::new(),
        }
    }

    fn with_repair(mut self, repair: impl Into<String>) -> Self {
        self.repairs.push(repair.into());
        self
    }

    fn conflict(message: impl Into<String>) -> Self {
        Self::new("toolchain_facts_conflict", message)
            .with_repair("rerun the refresh once the other change is settled")
    }

    pub(super) fn into_outcome(self, instance: &str) -> InstanceResult {
        InstanceResult::failed(instance, self.code, self.message, self.repairs)
    }
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        Self::new("toolchain_facts_unwritable", format!("{error:#}"))
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::new("toolchain_facts_unwritable", error.to_string())
    }
}

/// What the refresh saw before producing anything.
pub(super) struct Start {
    /// Digest of the facts file's bytes, or `None` when it did not exist.
    bytes: Option<String>,
}

pub(super) struct Committed {
    pub digest: String,
    pub changed: bool,
}

/// One running refresh and the lock that marks its temporary files as live.
pub(super) struct RefreshSession {
    workspace: PathBuf,
    id: String,
    locks: PathBuf,
    tmp: PathBuf,
    next: AtomicU64,
    _lock: File,
}

impl RefreshSession {
    pub(super) fn start(workspace: &Path) -> anyhow::Result<Self> {
        let locks = workspace.join(".struo/locks/refresh");
        let tmp = workspace.join(".struo/tmp");
        std::fs::create_dir_all(&locks)?;
        std::fs::create_dir_all(&tmp)?;
        let id = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        );
        let lock = open_lock(&locks.join(format!("{id}.lock")))?;
        lock.lock()?;
        remove_abandoned(&locks, &tmp, &id);
        Ok(Self {
            workspace: workspace.to_path_buf(),
            id,
            locks,
            tmp,
            next: AtomicU64::new(0),
            _lock: lock,
        })
    }

    /// Check that the facts file can be committed atomically and remember
    /// its contents, so a concurrent change is detected at commit.
    pub(super) fn preflight(&self, instance: &ToolchainInstance) -> Result<Start, Failure> {
        let facts = self.workspace.join(&instance.facts);
        let dir = facts.parent().unwrap_or(&self.workspace);
        std::fs::create_dir_all(dir)?;
        if !same_filesystem(&self.tmp, dir)? {
            return Err(Failure::new(
                "toolchain_facts_unwritable",
                format!(
                    "`{}` is on a different filesystem from `.struo/tmp`, so the facts file cannot be replaced atomically",
                    instance.facts
                ),
            )
            .with_repair("keep the facts file and `.struo/` on the same filesystem"));
        }
        Ok(Start {
            bytes: read_file(&facts)?.0.map(|bytes| bytes_digest(&bytes)),
        })
    }

    pub(super) fn commit(
        &self,
        instance: &ToolchainInstance,
        start: &Start,
        produced: Produced,
    ) -> Result<Committed, Failure> {
        let facts = self.workspace.join(&instance.facts);
        let dir = facts.parent().unwrap_or(&self.workspace).to_path_buf();
        let stem = sidecar_stem(&facts);
        let (record, sidecars) = build(instance, &stem, produced)?;
        let digest = record["digest"].as_str().unwrap_or_default().to_string();
        let record_bytes = pretty(&Value::Object(record));
        if record_bytes.len() > MAX_RECORD_BYTES {
            return Err(Failure::new(
                "toolchain_facts_invalid",
                "the record exceeds 16 MiB; move large data into sidecars",
            ));
        }

        let mut staged = Vec::with_capacity(sidecars.len());
        for (name, bytes) in &sidecars {
            let path = self.temporary();
            write_synced(&path, bytes)?;
            staged.push((path, dir.join(name)));
        }
        let record_tmp = self.temporary();
        write_synced(&record_tmp, &record_bytes)?;

        let _path_lock = self.path_lock(&instance.facts)?;
        let (current, identity) = read_file(&facts)?;
        let now = current_instance(&self.workspace, &instance.name)?;
        if !now
            .as_ref()
            .is_some_and(|now| same_selection(now, instance))
        {
            return Err(Failure::conflict(format!(
                "[toolchains.{}] in struo.toml changed while refreshing",
                instance.name
            )));
        }
        if current.as_deref() == Some(record_bytes.as_slice()) && sidecars_present(&dir, &sidecars)
        {
            return Ok(Committed {
                digest,
                changed: false,
            });
        }
        let current_digest = current.as_deref().map(bytes_digest);
        if current_digest != start.bytes {
            return Err(Failure::conflict(format!(
                "`{}` changed while refreshing (was {}, now {})",
                instance.facts,
                start.bytes.as_deref().unwrap_or("absent"),
                current_digest.as_deref().unwrap_or("absent")
            )));
        }

        for (temporary, destination) in staged {
            if destination.exists() {
                std::fs::remove_file(temporary)?;
            } else {
                std::fs::rename(temporary, destination)?;
            }
        }
        if read_file(&facts)?.1 != identity {
            return Err(Failure::conflict(format!(
                "`{}` changed while refreshing",
                instance.facts
            )));
        }
        std::fs::rename(&record_tmp, &facts)?;
        sync_dir(&dir)?;
        if read_file(&facts)?.0.as_deref() != Some(record_bytes.as_slice()) {
            return Err(Failure::conflict(format!(
                "`{}` was written by another process right after the refresh replaced it",
                instance.facts
            )));
        }
        let listed: Vec<&str> = sidecars.iter().map(|(name, _)| name.as_str()).collect();
        remove_unlisted(&dir, &stem, &listed)?;
        Ok(Committed {
            digest,
            changed: true,
        })
    }

    /// The digest the record built from `produced` would have, without
    /// writing anything.
    pub(super) fn digest(
        &self,
        instance: &ToolchainInstance,
        produced: Produced,
    ) -> Result<String, Failure> {
        let facts = self.workspace.join(&instance.facts);
        let (record, _) = build(instance, &sidecar_stem(&facts), produced)?;
        Ok(record["digest"].as_str().unwrap_or_default().to_string())
    }

    fn temporary(&self) -> PathBuf {
        self.tmp.join(format!(
            "refresh-{}-{}",
            self.id,
            self.next.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn path_lock(&self, facts: &str) -> anyhow::Result<File> {
        let dir = self.locks.with_file_name("toolchain-facts");
        std::fs::create_dir_all(&dir)?;
        let name = struo_cas::Digest::of_bytes(facts.as_bytes()).to_hex();
        let lock = open_lock(&dir.join(format!("{name}.lock")))?;
        lock.lock()?;
        Ok(lock)
    }
}

impl Drop for RefreshSession {
    fn drop(&mut self) {
        remove_temporaries(&self.tmp, &self.id);
        let _ = std::fs::remove_file(self.locks.join(format!("{}.lock", self.id)));
    }
}

/// Write `bytes` to `path` through a temporary file in the same directory.
pub(super) fn write_atomically(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

/// Complete the producer's record with the instance's fields, its sidecar
/// list and its digest. Returns the record and each sidecar's file name and
/// bytes, sorted by name.
fn build(instance: &ToolchainInstance, stem: &str, produced: Produced) -> Result<Built, Failure> {
    let invalid = |message: String| Failure::new("toolchain_facts_invalid", message);
    let mut record = produced.record;
    if let Some(field) = RESERVED.iter().find(|field| record.contains_key(**field)) {
        return Err(invalid(format!(
            "the producer set `{field}`, which Struo fills in"
        )));
    }
    if !record.get("schema").is_some_and(Value::is_string) {
        return Err(invalid("the producer set no `schema` string".into()));
    }
    if !record.get("variants").is_some_and(Value::is_object) {
        return Err(invalid("the producer set no `variants` object".into()));
    }
    for (platform, variant) in record
        .get_mut("variants")
        .and_then(Value::as_object_mut)
        .into_iter()
        .flatten()
    {
        let variant = variant
            .as_object_mut()
            .ok_or_else(|| invalid(format!("variant `{platform}` is not an object")))?;
        struo_frontend::seal_scope_evidence(variant)
            .map_err(|reason| invalid(format!("variant `{platform}` {reason}")))?;
        for (name, component) in variant
            .get_mut("components")
            .and_then(Value::as_object_mut)
            .into_iter()
            .flatten()
        {
            let component = component.as_object_mut().ok_or_else(|| {
                invalid(format!(
                    "component `{name}` of `{platform}` is not an object"
                ))
            })?;
            struo_frontend::seal_scope_evidence(component).map_err(|reason| {
                invalid(format!("component `{name}` of `{platform}` {reason}"))
            })?;
        }
    }
    if let Some(path) = absolute_outside_roots(&Value::Object(record.clone())) {
        return Err(invalid(format!(
            "the record names the absolute path `{path}`; only locate rules under `roots` may be absolute"
        )));
    }
    record.insert("format".into(), TOOLCHAIN_FACTS_FORMAT.into());
    record.insert("family".into(), instance.family.clone().into());
    record.insert("selector".into(), Value::Object(instance.select.clone()));
    record.insert("platforms".into(), json!(instance.platforms));
    if let Some(components) = &instance.components {
        record.insert("components".into(), json!(components));
    }

    let mut produced_sidecars = produced.sidecars;
    produced_sidecars.sort_by(|a, b| a.0.cmp(&b.0));
    let mut sidecars = Vec::with_capacity(produced_sidecars.len());
    let mut listed = Vec::with_capacity(produced_sidecars.len());
    for (name, value) in produced_sidecars {
        let valid = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        if !valid || sidecars.iter().any(|(_, n, _)| *n == name) {
            return Err(invalid(format!(
                "sidecar name `{name}` must be unique and use ASCII letters, digits, `-` or `_`"
            )));
        }
        let bytes = canonical_json(&value);
        if bytes.len() > MAX_SIDECAR_BYTES {
            return Err(invalid(format!(
                "sidecar `{name}` exceeds 32 MiB; split it into several sidecars"
            )));
        }
        let sha256 = canonical_sha256(&value);
        let file = format!(
            "{stem}.{name}.{}.json",
            sha256.trim_start_matches("sha256:")
        );
        listed.push(json!({"name": name, "path": file, "sha256": sha256}));
        sidecars.push((file, name, bytes));
    }
    if !listed.is_empty() {
        record.insert("sidecars".into(), Value::Array(listed));
    }
    let digest = canonical_sha256(&Value::Object(record.clone()));
    record.insert("digest".into(), digest.into());
    Ok((
        record,
        sidecars
            .into_iter()
            .map(|(file, _, bytes)| (file, bytes))
            .collect(),
    ))
}

/// An absolute path anywhere in `value` except below a `roots` key.
fn absolute_outside_roots(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => {
            let bytes = text.as_bytes();
            let absolute = text.starts_with('/')
                || text.starts_with("\\\\")
                || (bytes.len() >= 3
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && matches!(bytes[2], b'\\' | b'/'));
            absolute.then(|| text.clone())
        }
        Value::Array(items) => items.iter().find_map(absolute_outside_roots),
        Value::Object(map) => map
            .iter()
            .filter(|(key, _)| key.as_str() != "roots")
            .find_map(|(_, value)| absolute_outside_roots(value)),
        _ => None,
    }
}

/// Canonical JSON, indented for review, with a trailing newline.
fn pretty(value: &Value) -> Vec<u8> {
    let sorted: Value =
        serde_json::from_slice(&canonical_json(value)).expect("canonical JSON parses");
    let mut bytes = serde_json::to_vec_pretty(&sorted).expect("JSON values serialize");
    bytes.push(b'\n');
    bytes
}

/// `compiler-12` for `compiler-12.facts.json`.
fn sidecar_stem(facts: &Path) -> String {
    let name = facts
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let name = name.strip_suffix(".json").unwrap_or(&name);
    name.strip_suffix(".facts").unwrap_or(name).to_string()
}

fn sidecars_present(dir: &Path, sidecars: &[(String, Vec<u8>)]) -> bool {
    sidecars.iter().all(|(name, bytes)| {
        std::fs::read(dir.join(name)).is_ok_and(|existing| {
            serde_json::from_slice::<Value>(&existing)
                .ok()
                .zip(serde_json::from_slice::<Value>(bytes).ok())
                .is_some_and(|(a, b)| canonical_json(&a) == canonical_json(&b))
        })
    })
}

/// Delete this instance's sidecars that `listed` no longer names.
///
/// A sidecar is `<stem>.<name>.<64 hex>.json`, and names contain no `.`, so
/// another instance's files never match.
fn remove_unlisted(dir: &Path, stem: &str, listed: &[&str]) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let Some(rest) = name
            .strip_prefix(&format!("{stem}."))
            .and_then(|rest| rest.strip_suffix(".json"))
        else {
            continue;
        };
        let ours = rest.split_once('.').is_some_and(|(sidecar, hex)| {
            !sidecar.contains('.') && hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
        });
        if ours && !listed.contains(&name.as_str()) {
            std::fs::remove_file(dir.join(&name))?;
        }
    }
    Ok(())
}

fn current_instance(workspace: &Path, name: &str) -> anyhow::Result<Option<ToolchainInstance>> {
    let source = match std::fs::read_to_string(workspace.join(struo_frontend::TOML_BUILD_FILE_NAME))
    {
        Ok(source) => source,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    Ok(
        struo_frontend::load_toolchains_toml_str(struo_frontend::TOML_BUILD_FILE_NAME, &source)?
            .into_iter()
            .find(|instance| instance.name == name),
    )
}

fn same_selection(a: &ToolchainInstance, b: &ToolchainInstance) -> bool {
    a.family == b.family
        && a.select == b.select
        && a.platforms == b.platforms
        && a.components == b.components
        && a.facts == b.facts
}

fn bytes_digest(bytes: &[u8]) -> String {
    format!("blake3:{}", struo_cas::Digest::of_bytes(bytes).to_hex())
}

/// What a file's metadata says about its identity, to detect replacement.
#[derive(Debug, PartialEq, Eq)]
struct Identity(Vec<i128>);

fn identity(metadata: &std::fs::Metadata) -> Identity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Identity(vec![
            i128::from(metadata.dev()),
            i128::from(metadata.ino()),
            i128::from(metadata.size()),
            i128::from(metadata.mtime()),
            i128::from(metadata.mtime_nsec()),
            i128::from(metadata.ctime()),
            i128::from(metadata.ctime_nsec()),
        ])
    }
    #[cfg(not(unix))]
    {
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |duration| duration.as_nanos() as i128);
        Identity(vec![i128::from(metadata.len()), modified])
    }
}

/// Read a file through one descriptor and return its contents and identity.
fn read_file(path: &Path) -> std::io::Result<(Option<Vec<u8>>, Option<Identity>)> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((None, None)),
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(MAX_RECORD_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok((Some(bytes), Some(identity(&metadata))))
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn open_lock(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
}

/// Remove temporary files whose refresh is no longer running.
fn remove_abandoned(locks: &Path, tmp: &Path, own: &str) {
    let Ok(entries) = std::fs::read_dir(locks) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".lock") else {
            continue;
        };
        if id == own {
            continue;
        }
        let Ok(lock) = open_lock(&entry.path()) else {
            continue;
        };
        if lock.try_lock().is_ok() {
            remove_temporaries(tmp, id);
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn remove_temporaries(tmp: &Path, id: &str) {
    let prefix = format!("refresh-{id}-");
    for entry in std::fs::read_dir(tmp).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn same_filesystem(a: &Path, b: &Path) -> std::io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(std::fs::metadata(a)?.dev() == std::fs::metadata(b)?.dev())
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        Ok(true)
    }
}

fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        File::open(dir)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"
[toolchains.compiler-12]
family = "example-compiler"
select = { version = "12.4" }
platforms = ["linux-x86_64"]
facts = "toolchains/compiler-12.facts.json"
"#;

    fn instance(workspace: &Path) -> ToolchainInstance {
        current_instance(workspace, "compiler-12").unwrap().unwrap()
    }

    fn workspace() -> tempfile::TempDir {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("struo.toml"), MANIFEST).unwrap();
        workspace
    }

    fn produced(modules: Value) -> Produced {
        let record = json!({
            "schema": "struo.example.facts.v1",
            "variants": {"linux-x86_64": {
                "roots": {"install": {"env": "COMPILER_HOME", "candidates": ["/opt/compiler-*"]}},
                "evidence": {"format": "v1", "roots": {"install": "sha256:install"}, "entries": [
                    {"root": "install", "kind": "file", "path": "bin/cc"},
                ]},
                "record": {"version": "12.4"},
            }},
        });
        Produced {
            record: record.as_object().unwrap().clone(),
            sidecars: vec![("modules".into(), modules)],
        }
    }

    fn sidecar_files(workspace: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(workspace.join("toolchains"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("compiler-12.modules."))
            .collect();
        names.sort();
        names
    }

    fn commit(workspace: &Path, modules: Value) -> Result<Committed, Failure> {
        let session = RefreshSession::start(workspace).unwrap();
        let instance = instance(workspace);
        let start = session.preflight(&instance)?;
        session.commit(&instance, &start, produced(modules))
    }

    #[test]
    fn commits_a_loadable_record_and_reruns_without_changes() {
        let workspace = workspace();
        let first = commit(workspace.path(), json!({"core": ["base"]})).unwrap();
        assert!(first.changed);
        let status = struo_frontend::toolchain_facts_status(workspace.path(), None).unwrap();
        assert_eq!(status[0].state, "valid", "{status:?}");
        assert_eq!(status[0].digest.as_deref(), Some(first.digest.as_str()));
        assert_eq!(status[0].sidecars, ["modules"]);

        let again = commit(workspace.path(), json!({"core": ["base"]})).unwrap();
        assert!(!again.changed);
        assert_eq!(again.digest, first.digest);

        let old = sidecar_files(workspace.path());
        let changed = commit(workspace.path(), json!({"core": ["base", "extra"]})).unwrap();
        assert!(changed.changed);
        let new = sidecar_files(workspace.path());
        assert_eq!(
            new.len(),
            1,
            "the replaced sidecar must be removed: {new:?}"
        );
        assert_ne!(new, old);
        assert!(std::fs::read_dir(workspace.path().join(".struo/tmp"))
            .unwrap()
            .next()
            .is_none());
    }

    #[test]
    fn refuses_to_overwrite_concurrent_changes() {
        let workspace = workspace();
        let facts = workspace.path().join("toolchains/compiler-12.facts.json");
        let session = RefreshSession::start(workspace.path()).unwrap();
        let instance = instance(workspace.path());
        let start = session.preflight(&instance).unwrap();
        std::fs::write(&facts, "{\"hand\": \"edit\"}").unwrap();
        let failure = session
            .commit(&instance, &start, produced(json!({})))
            .err()
            .unwrap();
        assert_eq!(failure.code, "toolchain_facts_conflict");
        assert_eq!(
            std::fs::read_to_string(&facts).unwrap(),
            "{\"hand\": \"edit\"}"
        );

        let start = session.preflight(&instance).unwrap();
        std::fs::write(
            workspace.path().join("struo.toml"),
            MANIFEST.replace("12.4", "12.5"),
        )
        .unwrap();
        let failure = session
            .commit(&instance, &start, produced(json!({})))
            .err()
            .unwrap();
        assert_eq!(failure.code, "toolchain_facts_conflict");
        assert!(
            failure.message.contains("struo.toml changed"),
            "{failure:?}"
        );
    }

    #[test]
    fn rejects_records_that_claim_instance_fields_or_name_host_paths() {
        let workspace = workspace();
        let session = RefreshSession::start(workspace.path()).unwrap();
        let instance = instance(workspace.path());
        let start = session.preflight(&instance).unwrap();
        let mut reserved = produced(json!({}));
        reserved.record.insert("family".into(), "other".into());
        let mut absolute = produced(json!({}));
        absolute.record["variants"]["linux-x86_64"]["record"]["cc"] =
            "/opt/compiler-12/bin/cc".into();
        for produced in [reserved, absolute] {
            let failure = session.commit(&instance, &start, produced).err().unwrap();
            assert_eq!(failure.code, "toolchain_facts_invalid", "{failure:?}");
        }
        assert!(!workspace
            .path()
            .join("toolchains/compiler-12.facts.json")
            .exists());
    }

    #[test]
    fn removes_only_temporaries_of_refreshes_that_exited() {
        let workspace = workspace();
        let locks = workspace.path().join(".struo/locks/refresh");
        let tmp = workspace.path().join(".struo/tmp");
        std::fs::create_dir_all(&locks).unwrap();
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(locks.join("exited.lock"), "").unwrap();
        std::fs::write(tmp.join("refresh-exited-0"), "partial").unwrap();
        let live = open_lock(&locks.join("live.lock")).unwrap();
        live.lock().unwrap();
        std::fs::write(tmp.join("refresh-live-0"), "in progress").unwrap();

        let _session = RefreshSession::start(workspace.path()).unwrap();
        assert!(!tmp.join("refresh-exited-0").exists());
        assert!(!locks.join("exited.lock").exists());
        assert!(tmp.join("refresh-live-0").exists());
    }
}
