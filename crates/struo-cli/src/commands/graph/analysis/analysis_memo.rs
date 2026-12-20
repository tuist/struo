//! Remember what analysing a target produced, so an unchanged target is not
//! analysed again.
//!
//! A target kind's implementation is Starlark, and running it is the largest
//! single cost of an invocation with nothing to build: a graph derived from a
//! package manifest can hold thousands of targets, each one assembling command
//! lines, walking its dependencies' providers, and declaring its outputs, all
//! to arrive at exactly what it arrived at last time.
//!
//! What makes skipping it sound is that the implementation is a function. Its
//! arguments are the target definition and its dependencies' providers; its
//! other inputs are the answers it got from the host, and those are recorded as
//! it runs. A record is reused only when the arguments hash to the same name
//! and every recorded answer is still the answer the host gives. This is the
//! verifying-trace rebuilder from Mokhov, Mitchell and Peyton Jones, "Build
//! Systems à la Carte", applied one level up from actions: the trace is over
//! analysis rather than over execution.
//!
//! Records are one file per name so a build reads only the targets it needs,
//! rather than parsing every target's record to use one.

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value as JsonValue;
use struo_frontend::analysis::{
    AnalysisObservations, AnalysisResult, DeclaredAction, DeclaredActionOperation, TransitiveSets,
};
use tempfile::NamedTempFile;

mod executable_identity;
pub(super) use executable_identity::current as current_executable_identity;

const SCHEMA: &str = "struo.analysis-memo.v1";
/// Framing prefix for memos that detach large `WriteFile` payloads out of JSON
/// so multi-megabyte byte vectors are stored and read as raw bytes rather than
/// JSON integer arrays.
const BINARY_MAGIC: &[u8] = b"STRUO_MEMO_BIN1\0";

/// Analysis of one target, held against the name of the call that produced it.
#[derive(Deserialize, Serialize)]
struct Record {
    schema: String,
    actions: Vec<DeclaredAction>,
    provider: JsonValue,
    declared_outputs: Vec<String>,
    observations: AnalysisObservations,
}

#[derive(Serialize)]
struct RecordRef<'a, P: Serialize> {
    schema: &'static str,
    actions: &'a [DeclaredAction],
    provider: &'a P,
    declared_outputs: &'a [String],
    observations: &'a AnalysisObservations,
}

#[derive(Clone)]
pub struct AnalysisMemo {
    workspace: PathBuf,
    sets: TransitiveSets,
    root: PathBuf,
    /// Identity of the running executable, part of every name because the
    /// globals an implementation calls are compiled into it.
    executable_identity: Option<String>,
    enabled: bool,
}

impl AnalysisMemo {
    pub fn open(workspace: &Path, sets: TransitiveSets, cache_root: &Path) -> Self {
        let executable_identity = current_executable_identity();
        Self {
            workspace: workspace.to_path_buf(),
            sets,
            root: cache_root.join("analysis"),
            // With no identity for the executable there is no way to notice
            // that the code behind the globals changed, so remember nothing.
            enabled: enabled() && executable_identity.is_some(),
            executable_identity,
        }
    }

    #[must_use]
    pub fn executable_identity(&self) -> Option<&str> {
        self.executable_identity.as_deref()
    }

    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// The stored analysis under `key`, if there is one and it parses.
    pub fn read(&self, key: &str) -> Option<AnalysisResult> {
        if !self.enabled {
            return None;
        }
        let raw = std::fs::read(self.path(key)).ok()?;
        let mut record = decode_record(&raw)?;
        if record.schema != SCHEMA {
            return None;
        }
        // A provider naming a set that is no longer stored could not be handed
        // to a dependent, so the target is analysed again.
        if !self
            .sets
            .provider_available(&self.workspace, &record.provider)
        {
            return None;
        }
        for action in &mut record.actions {
            self.sets.resolve_action(&self.workspace, action).ok()?;
        }
        Some(AnalysisResult {
            actions: record.actions,
            provider: record.provider,
            declared_outputs: record.declared_outputs,
            observations: record.observations,
        })
    }

    /// Read a provider-only memo written by [`Self::write_provider`], parsing
    /// `P` directly from bytes without constructing an intermediate
    /// `serde_json::Value` tree.
    pub fn read_provider<P: DeserializeOwned>(
        &self,
        key: &str,
    ) -> Option<(P, AnalysisObservations)> {
        #[derive(Deserialize)]
        struct ProviderRecord<P> {
            schema: String,
            provider: P,
            observations: AnalysisObservations,
        }

        if !self.enabled {
            return None;
        }
        let raw = std::fs::read(self.path(key)).ok()?;
        let record = serde_json::from_slice::<ProviderRecord<P>>(&raw).ok()?;
        (record.schema == SCHEMA).then_some((record.provider, record.observations))
    }

    /// Remember `analysis` under `key`.
    ///
    /// An analysis that read something the ledger cannot describe is not
    /// stored: there would be no way to find out later whether it still holds,
    /// and a record that cannot be checked is worse than no record.
    pub fn write(&self, key: &str, analysis: &mut AnalysisResult) {
        if !self.enabled || !analysis.observations.is_complete() {
            return;
        }
        let has_write_bytes = analysis.actions.iter().any(|action| {
            matches!(
                &action.operation,
                Some(DeclaredActionOperation::WriteFile { bytes, .. }) if !bytes.is_empty()
            )
        });
        if !has_write_bytes {
            let record = RecordRef {
                schema: SCHEMA,
                actions: &analysis.actions,
                provider: &analysis.provider,
                declared_outputs: &analysis.declared_outputs,
                observations: &analysis.observations,
            };
            self.stage_record(key, &record);
            return;
        }
        let mut detached = Vec::new();
        for (index, action) in analysis.actions.iter_mut().enumerate() {
            if let Some(DeclaredActionOperation::WriteFile { bytes, .. }) = &mut action.operation {
                if !bytes.is_empty() {
                    let Ok(index) = u32::try_from(index) else {
                        for (restore_index, restore_bytes) in detached {
                            if let Some(DeclaredActionOperation::WriteFile { bytes, .. }) =
                                &mut analysis.actions[restore_index as usize].operation
                            {
                                *bytes = restore_bytes;
                            }
                        }
                        return;
                    };
                    detached.push((index, std::mem::take(bytes)));
                }
            }
        }
        let encoded_json = serde_json::to_vec(&RecordRef {
            schema: SCHEMA,
            actions: &analysis.actions,
            provider: &analysis.provider,
            declared_outputs: &analysis.declared_outputs,
            observations: &analysis.observations,
        });
        for (index, restored) in &mut detached {
            if let Some(DeclaredActionOperation::WriteFile { bytes, .. }) =
                &mut analysis.actions[*index as usize].operation
            {
                std::mem::swap(bytes, restored);
            }
        }
        let Ok(json) = encoded_json else {
            return;
        };
        let chunks = detached
            .iter()
            .filter_map(|(index, _)| {
                let Some(DeclaredActionOperation::WriteFile { bytes, .. }) =
                    &analysis.actions[*index as usize].operation
                else {
                    return None;
                };
                Some((*index, bytes.as_slice()))
            })
            .collect::<Vec<_>>();
        self.stage_binary_record(key, &json, &chunks);
    }

    pub fn write_provider<P: Serialize>(
        &self,
        key: &str,
        provider: &P,
        observations: &AnalysisObservations,
    ) {
        if !self.enabled || !observations.is_complete() {
            return;
        }
        let record = RecordRef {
            schema: SCHEMA,
            actions: &[],
            provider,
            declared_outputs: &[],
            observations,
        };
        self.stage_record(key, &record);
    }

    fn stage_record<P: Serialize>(&self, key: &str, record: &RecordRef<'_, P>) {
        let path = self.path(key);
        let Some(parent) = path.parent() else {
            return;
        };
        if let Ok(temporary) = super::cache_record::stage_json(parent, record) {
            let _ = temporary.persist(path);
        }
    }

    fn stage_binary_record(&self, key: &str, json: &[u8], chunks: &[(u32, &[u8])]) {
        let path = self.path(key);
        let Some(parent) = path.parent() else {
            return;
        };
        let (Ok(json_len), Ok(chunk_count)) =
            (u32::try_from(json.len()), u32::try_from(chunks.len()))
        else {
            return;
        };
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
        let Ok(mut temporary) = NamedTempFile::new_in(parent) else {
            return;
        };
        let write_result = (|| -> std::io::Result<()> {
            let mut writer = BufWriter::new(temporary.as_file_mut());
            writer.write_all(BINARY_MAGIC)?;
            writer.write_all(&json_len.to_le_bytes())?;
            writer.write_all(json)?;
            writer.write_all(&chunk_count.to_le_bytes())?;
            for &(action_index, bytes) in chunks {
                let len = u32::try_from(bytes.len()).map_err(|_| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "write_path payload exceeds 4 GiB",
                    )
                })?;
                writer.write_all(&action_index.to_le_bytes())?;
                writer.write_all(&len.to_le_bytes())?;
                writer.write_all(bytes)?;
            }
            writer.flush()
        })();
        if write_result.is_ok() {
            let _ = temporary.persist(path);
        }
    }

    fn path(&self, key: &str) -> PathBuf {
        // One directory per leading byte of the name: a workspace with
        // thousands of targets would otherwise put every record in one
        // directory, which some filesystems handle poorly.
        let (shard, rest) = key.split_at(2.min(key.len()));
        self.root.join(shard).join(format!("{rest}.json"))
    }
}

fn decode_record(raw: &[u8]) -> Option<Record> {
    let Some(mut rest) = raw.strip_prefix(BINARY_MAGIC) else {
        return serde_json::from_slice::<Record>(raw).ok();
    };
    let json_len = read_u32(&mut rest)? as usize;
    let (json_bytes, tail) = rest.split_at_checked(json_len)?;
    rest = tail;
    let mut record = serde_json::from_slice::<Record>(json_bytes).ok()?;
    let chunk_count = read_u32(&mut rest)? as usize;
    for _ in 0..chunk_count {
        let action_index = read_u32(&mut rest)? as usize;
        let byte_len = read_u32(&mut rest)? as usize;
        let (payload, tail) = rest.split_at_checked(byte_len)?;
        rest = tail;
        let Some(DeclaredActionOperation::WriteFile { bytes, .. }) =
            record.actions.get_mut(action_index)?.operation.as_mut()
        else {
            return None;
        };
        *bytes = payload.to_vec();
    }
    rest.is_empty().then_some(record)
}

fn read_u32(bytes: &mut &[u8]) -> Option<u32> {
    let (head, tail) = bytes.split_at_checked(4)?;
    *bytes = tail;
    Some(u32::from_le_bytes(head.try_into().ok()?))
}

/// Turn off remembering analyses. Useful to confirm that a result came from
/// running the implementation rather than from a record of it.
fn enabled() -> bool {
    !matches!(
        std::env::var("STRUO_ANALYSIS_MEMO").ok().as_deref(),
        Some("0" | "false")
    )
}

#[cfg(test)]
mod tests;
