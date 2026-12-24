use std::sync::Mutex;

use anyhow::Result;
use struo_cas::ActionResult;
use struo_core::{
    Action, ActionOutputObserver, ActionOutputStream, ExecutionPermit, OutputSymlinkMode,
};
use struo_frontend::analysis::{DeclaredAction, DeclaredReadyOutput};
use tokio::sync::mpsc;
use tracing::Instrument;

use super::{completed_outputs, provider, DeclaredActionContext};

const LINE_LIMIT: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
struct EarlyFileStamp {
    len: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    ctime: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    mode: u32,
}

impl EarlyFileStamp {
    fn of(meta: &std::fs::Metadata) -> Option<Self> {
        if !meta.is_file() {
            return None;
        }
        let modified = meta.modified().ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some(Self {
                len: meta.len(),
                modified,
                ctime: meta.ctime(),
                ctime_nsec: meta.ctime_nsec(),
                dev: meta.dev(),
                ino: meta.ino(),
                mode: meta.mode(),
            })
        }
        #[cfg(not(unix))]
        {
            Some(Self {
                len: meta.len(),
                modified,
            })
        }
    }
}

struct Stream {
    line: Vec<u8>,
    oversized: bool,
}

pub(super) struct Observer<'a> {
    rules: &'a [DeclaredReadyOutput],
    streams: Mutex<[Stream; 2]>,
    sent: Mutex<Vec<bool>>,
    events: mpsc::Sender<usize>,
    forward: Option<&'a dyn ActionOutputObserver>,
}

pub(super) fn rendered_field<'a>(
    rules: &'a [DeclaredReadyOutput],
    stream: &str,
) -> Option<&'a str> {
    rules
        .iter()
        .filter(|rule| rule.stream == stream)
        .find_map(|rule| rule.rendered_field.as_deref())
}

pub(super) fn render(bytes: &[u8], field: &str) -> Vec<u8> {
    let mut rendered = Vec::new();
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        match serde_json::from_slice::<serde_json::Value>(line) {
            Ok(event) if event.is_object() => {
                if let Some(text) = event.get(field).and_then(serde_json::Value::as_str) {
                    rendered.extend_from_slice(text.as_bytes());
                }
            }
            _ => rendered.extend_from_slice(line),
        }
    }
    rendered
}

impl<'a> Observer<'a> {
    pub(super) fn new(
        rules: &'a [DeclaredReadyOutput],
        forward: Option<&'a dyn ActionOutputObserver>,
    ) -> (Self, mpsc::Receiver<usize>) {
        let (events, receiver) = mpsc::channel(rules.len().max(1));
        (
            Self {
                rules,
                streams: Mutex::new(std::array::from_fn(|_| Stream {
                    line: Vec::new(),
                    oversized: false,
                })),
                sent: Mutex::new(vec![false; rules.len()]),
                events,
                forward,
            },
            receiver,
        )
    }

    fn forward_line(&self, stream: ActionOutputStream, bytes: &[u8], field: Option<&str>) {
        if let (Some(forward), Some(field)) = (self.forward, field) {
            forward.observe(stream, &render(bytes, field));
        }
    }

    pub(super) fn finish(&self) {
        let streams = self.streams.lock().unwrap();
        for (index, (stream, name)) in [
            (ActionOutputStream::Stdout, "stdout"),
            (ActionOutputStream::Stderr, "stderr"),
        ]
        .into_iter()
        .enumerate()
        {
            self.forward_line(
                stream,
                &streams[index].line,
                rendered_field(self.rules, name),
            );
        }
    }
}

impl ActionOutputObserver for Observer<'_> {
    fn observe(&self, stream: ActionOutputStream, bytes: &[u8]) {
        if self.rules.is_empty() {
            if let Some(forward) = self.forward {
                forward.observe(stream, bytes);
            }
            return;
        }
        let (index, name) = match stream {
            ActionOutputStream::Stdout => (0, "stdout"),
            ActionOutputStream::Stderr => (1, "stderr"),
        };
        let field = rendered_field(self.rules, name);
        if field.is_none() {
            if let Some(forward) = self.forward {
                forward.observe(stream, bytes);
            }
        }
        let mut streams = self.streams.lock().unwrap();
        let state = &mut streams[index];
        for byte in bytes {
            if *byte == b'\n' {
                if !state.oversized {
                    if let Ok(event) = serde_json::from_slice::<serde_json::Value>(&state.line) {
                        let mut sent = self.sent.lock().unwrap();
                        for (index, rule) in self.rules.iter().enumerate() {
                            if !sent[index]
                                && rule.stream == name
                                && rule.event.iter().all(|(key, value)| {
                                    event.get(key).and_then(serde_json::Value::as_str)
                                        == Some(value.as_str())
                                })
                            {
                                sent[index] = true;
                                let _ = self.events.try_send(index);
                            }
                        }
                    }
                }
                if !state.oversized {
                    state.line.push(b'\n');
                    self.forward_line(stream, &state.line, field);
                } else if field.is_some() {
                    if let Some(forward) = self.forward {
                        forward.observe(stream, b"\n");
                    }
                }
                state.line.clear();
                state.oversized = false;
            } else if state.line.len() < LINE_LIMIT && !state.oversized {
                state.line.push(*byte);
            } else {
                if field.is_some() {
                    if let Some(forward) = self.forward {
                        if !state.oversized {
                            forward.observe(stream, &state.line);
                        }
                        forward.observe(stream, std::slice::from_ref(byte));
                    }
                }
                state.line.clear();
                state.oversized = true;
            }
        }
    }
}

#[allow(clippy::too_many_lines)]
pub(super) async fn execute(
    context: &DeclaredActionContext<'_>,
    action: &Action,
    declared: &DeclaredAction,
    lease: ExecutionPermit,
) -> Result<ActionResult> {
    let local = struo_core::Executor::resolve(action)? == struo_core::Executor::Local;
    let enabled = context.pipeline.is_some()
        && !declared.ready_outputs.is_empty()
        && local
        && matches!(
            action,
            Action::RunCommand {
                sandbox: struo_core::SandboxMode::Off,
                ..
            }
        );
    let uncompressed_capture = super::local_reuse::uncompressed_capture(context, action, declared)?;
    let local_uncompressed = local
        && !context.cache.has_remote()
        && matches!(
            action,
            Action::RunCommand {
                sandbox: struo_core::SandboxMode::Off,
                ..
            }
        )
        && declared
            .local_state
            .as_ref()
            .is_none_or(|state| state.outputs.is_empty())
        && !completed_outputs::enabled(context, action, declared);
    let use_raw_capture = uncompressed_capture || local_uncompressed;
    let defer_capture = local
        && (completed_outputs::enabled(context, action, declared)
            || declared
                .local_state
                .as_ref()
                .is_some_and(|state| !state.outputs.is_empty())
            || use_raw_capture);
    let (observer, mut receiver) = Observer::new(&declared.ready_outputs, context.output_observer);
    let forward = if local && !declared.ready_outputs.is_empty() {
        Some(&observer as &dyn ActionOutputObserver)
    } else if local {
        context.output_observer
    } else {
        None
    };
    // A cached action that uses secrets asks this observer for them when
    // its process starts; a cache hit never gets here.
    let secrets = if declared.secrets.is_empty() {
        None
    } else {
        Some(super::secret_grants::SecretObserver::new(
            context
                .producers
                .secret_broker(context.workspace)
                .map_err(|reason| {
                    anyhow::anyhow!("secrets are unavailable in this run: {reason}")
                })?,
            &declared.secrets.by_variable,
            struo_core::AccessSubject::Action {
                target_id: context.target_id.to_owned(),
                verb: context.verb.to_owned(),
                action_index: u32::try_from(context.index).unwrap_or(u32::MAX),
                attempt: 1,
            },
            forward,
        ))
    };
    let execution = provider::execute(
        action,
        context.workspace,
        context.cache,
        match &secrets {
            Some(secrets) => Some(secrets as &dyn ActionOutputObserver),
            None => forward,
        },
        lease.clone(),
        &declared.clean_paths,
        &declared.create_dirs,
        &declared.arg_files,
        struo_core::OutputCapture::Store,
        defer_capture,
        declared.cacheable,
    )
    .instrument(tracing::debug_span!(
        "graph_action",
        target = context.target_id,
        action_index = context.index,
        identifier = context.identifier
    ));
    tokio::pin!(execution);
    let mut early_captured: std::collections::BTreeMap<
        String,
        (EarlyFileStamp, struo_cas::Digest),
    > = std::collections::BTreeMap::new();
    let mut result = loop {
        tokio::select! {
            biased;
            Some(index) = receiver.recv(), if enabled => {
                let path = super::workspace_path(&declared.ready_outputs[index].path, "ready output")?;
                let resolved = path.resolve(context.workspace);
                let pipeline = context.pipeline.unwrap();
                // Local consumers can read the file directly. Completion captures
                // the bytes once and checks them against the published digest.
                let defer_storage = uncompressed_capture
                    && pipeline.can_publish_completed(context.target_id, path.as_str());
                let before_stamp = if defer_storage {
                    None
                } else {
                    let meta = tokio::fs::symlink_metadata(&resolved).await?;
                    anyhow::ensure!(meta.is_file(), "ready output must be a regular file");
                    EarlyFileStamp::of(&meta)
                };
                let digest = if defer_storage {
                    lease.run_blocking(move || struo_core::digest_output_file(&resolved))
                        .await??
                        .ok_or_else(|| anyhow::anyhow!("ready output must be a regular file"))?
                } else if use_raw_capture {
                    match struo_core::capture_output_file_uncompressed_with_workers(
                        &path,
                        context.workspace,
                        context.cache,
                        &lease,
                        2,
                    )
                    .await?
                    {
                        Some(digest) => digest,
                        None => {
                            struo_core::capture_outputs_admitted(
                                std::slice::from_ref(&path),
                                context.workspace,
                                &context.cache.local_tier(),
                                OutputSymlinkMode::default(),
                                Some(&lease),
                            )
                            .await?[path.as_str()]
                        }
                    }
                } else {
                    struo_core::capture_outputs_admitted(
                        std::slice::from_ref(&path),
                        context.workspace,
                        &context.cache.local_tier(),
                        OutputSymlinkMode::default(),
                        Some(&lease),
                    )
                    .await?[path.as_str()]
                };
                if let Some(before) = before_stamp {
                    let after = tokio::fs::symlink_metadata(path.resolve(context.workspace)).await;
                    if after.is_ok_and(|meta| EarlyFileStamp::of(&meta) == Some(before)) {
                        early_captured.insert(path.as_str().to_owned(), (before, digest));
                    }
                }
                pipeline.ready(context.target_id, path.as_str(), digest).await?;
                tracing::debug!(target = context.target_id, path = path.as_str(), "published early action output");
            }
            result = &mut execution => {
                observer.finish();
                break result?;
            }
        }
    };
    if result.exit_code == 0 && uncompressed_capture && !early_captured.is_empty() {
        for (path, (stamp, digest)) in &early_captured {
            if let Ok(meta) =
                tokio::fs::symlink_metadata(context.workspace.join(path.as_str())).await
            {
                if EarlyFileStamp::of(&meta) == Some(*stamp) {
                    result.outputs.insert(path.clone(), *digest);
                }
            }
        }
    }
    if result.exit_code == 0 && local_uncompressed && !uncompressed_capture {
        let outputs = declared
            .outputs
            .iter()
            .map(|path| super::workspace_path(path, "local command output"))
            .collect::<Result<Vec<_>>>()?;
        for path in &outputs {
            if let Some((stamp, digest)) = early_captured.get(path.as_str()) {
                if let Ok(meta) = tokio::fs::symlink_metadata(path.resolve(context.workspace)).await
                {
                    if EarlyFileStamp::of(&meta) == Some(*stamp) {
                        result.outputs.insert(path.as_str().to_owned(), *digest);
                        continue;
                    }
                }
            }
            let capture = async {
                if let Some(digest) = struo_core::capture_output_file_uncompressed_with_workers(
                    path,
                    context.workspace,
                    context.cache,
                    &lease,
                    2,
                )
                .await?
                {
                    return Ok(digest);
                }
                let captured = struo_core::capture_outputs_admitted(
                    std::slice::from_ref(path),
                    context.workspace,
                    &context.cache.local_tier(),
                    OutputSymlinkMode::default(),
                    Some(&lease),
                )
                .await?;
                Ok::<_, struo_core::Error>(captured[path.as_str()])
            };
            let digest = match capture.await {
                Ok(digest) => digest,
                Err(error) => {
                    let error =
                        super::explain_missing_output(error.into(), result.stderr, context.cache);
                    return Err(error.await);
                }
            };
            result.outputs.insert(path.as_str().to_owned(), digest);
        }
    }
    if let Some(pipeline) = context.pipeline {
        pipeline.validate(context.target_id, &result.outputs)?;
    }
    Ok(result)
}
