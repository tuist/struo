use anyhow::{Context, Result};
use struo_cas::Digest;
use struo_core::{Action, WorkspacePath};

use super::super::source_check::Inputs;
use super::{lock, Producers};

/// Compressed rather than cloned: an action carries its flattened input closure
/// and recovery needs it only rarely.
pub(in crate::analysis) struct StoredAction {
    pub(super) digest: Digest,
    pub(super) log_paths: Vec<String>,
    pub(super) zip_paths: Option<Box<(WorkspacePath, WorkspacePath)>>,
    json: Box<[u8]>,
}

impl Producers {
    pub(in crate::analysis) fn store_action(
        &self,
        action: &Action,
        digest: Digest,
        sources: &Inputs,
    ) -> Result<StoredAction> {
        let mut context = lock(&self.inner.snapshot_compressor)
            .take()
            .unwrap_or_default();
        let stored = StoredAction::new(action, digest, sources, &mut context);
        // Keep one idle context per invocation, without serializing concurrent
        // snapshots or retaining a context for every worker's lifetime.
        let mut idle = lock(&self.inner.snapshot_compressor);
        if idle.is_none() {
            *idle = Some(context);
        }
        stored
    }
}

impl StoredAction {
    fn new(
        action: &Action,
        digest: Digest,
        sources: &Inputs,
        context: &mut zstd::zstd_safe::CCtx<'static>,
    ) -> Result<Self> {
        let mut encoder = zstd::stream::write::Encoder::with_context(Vec::new(), context);
        encoder.set_parameter(zstd::zstd_safe::CParameter::CompressionLevel(1))?;
        serde_json::to_writer(&mut encoder, &(action, sources))?;
        let log_paths = match action {
            Action::RunCommand {
                stdout_path,
                stderr_path,
                ..
            } => stdout_path
                .iter()
                .chain(stderr_path)
                .map(|path| path.as_str().to_string())
                .collect(),
            _ => Vec::new(),
        };
        let zip_paths = match action {
            Action::ExtractZip {
                source,
                destination,
                ..
            } => Some(Box::new((source.clone(), destination.clone()))),
            _ => None,
        };
        Ok(Self {
            digest,
            log_paths,
            zip_paths,
            json: encoder.finish()?.into_boxed_slice(),
        })
    }

    /// The action, and the sources its key names.
    pub(in crate::analysis::actions) fn load(&self) -> Result<(Action, Inputs)> {
        let (action, sources): (Action, Inputs) =
            serde_json::from_reader(zstd::stream::read::Decoder::new(&*self.json)?)
                .with_context(|| format!("reading back action {}", self.digest))?;
        anyhow::ensure!(
            action.digest() == self.digest,
            "action {} read back with a different digest",
            self.digest
        );
        Ok((action, sources))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_snapshots_retain_distinct_command_deadlines() {
        let producers = Producers::default();
        let mut digests = Vec::new();
        for timeout_ms in [None, Some(50), Some(500)] {
            let action: Action = serde_json::from_value(serde_json::json!({
                "kind": "run_command", "argv": ["tool"], "timeout_ms": timeout_ms,
            }))
            .unwrap();
            let digest = action.digest();
            assert!(!digests.contains(&digest));
            digests.push(digest);
            assert_eq!(
                producers
                    .store_action(&action, digest, &Inputs::default())
                    .unwrap()
                    .load()
                    .unwrap()
                    .0,
                action
            );
        }
    }

    #[test]
    fn snapshots_remain_independent_after_context_reuse_and_registry_drop() {
        let producers = Producers::default();
        let actions = [0, 1, 131_073, 17].map(|length| Action::WriteFile {
            path: struo_core::WorkspacePath::try_from(format!("out/{length}")).unwrap(),
            bytes: (0_u8..251).cycle().take(length).collect::<Vec<_>>().into(),
            input_digest: None,
        });
        let snapshots = actions.each_ref().map(|action| {
            producers
                .store_action(action, action.digest(), &Inputs::default())
                .unwrap()
        });
        drop(producers);
        for (action, snapshot) in actions.iter().zip(&snapshots).rev() {
            assert_eq!(snapshot.load().unwrap().0, *action);
        }
        let producers = Producers::default();
        std::thread::scope(|scope| {
            for action in &actions {
                let producers = &producers;
                scope.spawn(move || {
                    for _ in 0..8 {
                        let snapshot = producers
                            .store_action(action, action.digest(), &Inputs::default())
                            .unwrap();
                        assert_eq!(snapshot.load().unwrap().0, *action);
                    }
                });
            }
        });
    }
}
