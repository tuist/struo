use std::collections::BTreeMap;
use std::sync::Mutex;

use anyhow::Result;
use struo_cas::{ActionResult, Digest};
use struo_core::{
    Action, ActionOutputObserver, ActionOutputStream, ExecutionPermit, OutputSymlinkMode,
    SandboxMode,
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

/// Per-stream line framing state for JSON readiness scanning.
enum LineState {
    Buffering(Vec<u8>),
    Oversized,
}

pub(super) struct Observer<'a> {
    rules: &'a [DeclaredReadyOutput],
    streams: Mutex<[LineState; 2]>,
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
                streams: Mutex::new(std::array::from_fn(|_| LineState::Buffering(Vec::new()))),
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

    fn match_rules(&self, stream_name: &str, line: &[u8]) {
        let Ok(event) = serde_json::from_slice::<serde_json::Value>(line) else {
            return;
        };
        let mut sent = self.sent.lock().unwrap();
        for (index, rule) in self.rules.iter().enumerate() {
            if !sent[index]
                && rule.stream == stream_name
                && rule.event.iter().all(|(key, value)| {
                    event.get(key).and_then(serde_json::Value::as_str) == Some(value.as_str())
                })
            {
                sent[index] = true;
                let _ = self.events.try_send(index);
            }
        }
    }

    pub(super) fn finish(&self) {
        let mut streams = self.streams.lock().unwrap();
        for (index, (stream, name)) in [
            (ActionOutputStream::Stdout, "stdout"),
            (ActionOutputStream::Stderr, "stderr"),
        ]
        .into_iter()
        .enumerate()
        {
            if let LineState::Buffering(line) = &mut streams[index] {
                if !line.is_empty() {
                    self.forward_line(stream, line, rendered_field(self.rules, name));
                    line.clear();
                }
            }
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
        for &byte in bytes {
            if byte == b'\n' {
                match state {
                    LineState::Buffering(line) => {
                        self.match_rules(name, line);
                        line.push(b'\n');
                        self.forward_line(stream, line, field);
                        line.clear();
                    }
                    LineState::Oversized => {
                        if let (Some(forward), Some(_)) = (self.forward, field) {
                            forward.observe(stream, b"\n");
                        }
                        *state = LineState::Buffering(Vec::new());
                    }
                }
            } else {
                match state {
                    LineState::Buffering(line) if line.len() < LINE_LIMIT => {
                        line.push(byte);
                    }
                    LineState::Buffering(line) => {
                        if let (Some(forward), Some(_)) = (self.forward, field) {
                            forward.observe(stream, line);
                            forward.observe(stream, std::slice::from_ref(&byte));
                        }
                        *state = LineState::Oversized;
                    }
                    LineState::Oversized => {
                        if let (Some(forward), Some(_)) = (self.forward, field) {
                            forward.observe(stream, std::slice::from_ref(&byte));
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActionLocality {
    Remote,
    LocalSandboxed,
    LocalUnsandboxed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CacheTier {
    LocalOnly,
    WithRemote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeferredCapture {
    None,
    Standard,
    StatefulUncompressed,
}

#[derive(Clone, Copy, Debug)]
struct ExecutionInputs {
    locality: ActionLocality,
    cache_tier: CacheTier,
    deferred: DeferredCapture,
    has_pipeline: bool,
    has_ready_outputs: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputForwarding {
    None,
    Direct,
    ThroughReadinessObserver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureMode {
    Immediate,
    DeferredStandard,
    DeferredStatefulUncompressed,
    LocalUncompressed,
}

impl CaptureMode {
    const fn defer_capture(self) -> bool {
        !matches!(self, Self::Immediate)
    }

    const fn uses_raw_capture(self) -> bool {
        matches!(
            self,
            Self::DeferredStatefulUncompressed | Self::LocalUncompressed
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ExecutionPlan {
    watch_ready_outputs: bool,
    forwarding: OutputForwarding,
    capture: CaptureMode,
}

impl ExecutionPlan {
    const fn decide(inputs: ExecutionInputs) -> Self {
        let watch_ready_outputs = matches!(inputs.locality, ActionLocality::LocalUnsandboxed)
            && inputs.has_pipeline
            && inputs.has_ready_outputs;
        let forwarding = match (inputs.locality, inputs.has_ready_outputs) {
            (ActionLocality::Remote, _) => OutputForwarding::None,
            (_, true) => OutputForwarding::ThroughReadinessObserver,
            (_, false) => OutputForwarding::Direct,
        };
        let capture = match (inputs.locality, inputs.deferred, inputs.cache_tier) {
            (ActionLocality::Remote, _, _) => CaptureMode::Immediate,
            (_, DeferredCapture::StatefulUncompressed, _) => {
                CaptureMode::DeferredStatefulUncompressed
            }
            (ActionLocality::LocalUnsandboxed, DeferredCapture::None, CacheTier::LocalOnly) => {
                CaptureMode::LocalUncompressed
            }
            (_, DeferredCapture::Standard, _) => CaptureMode::DeferredStandard,
            (_, DeferredCapture::None, _) => CaptureMode::Immediate,
        };
        Self {
            watch_ready_outputs,
            forwarding,
            capture,
        }
    }
}

fn secret_observer<'a>(
    context: &DeclaredActionContext<'a>,
    declared: &'a DeclaredAction,
    forward: Option<&'a dyn ActionOutputObserver>,
) -> Result<Option<super::secret_grants::SecretObserver<'a>>> {
    if declared.secrets.is_empty() {
        return Ok(None);
    }
    let broker = context
        .producers
        .secret_broker(context.workspace)
        .map_err(|reason| anyhow::anyhow!("secrets are unavailable in this run: {reason}"))?;
    Ok(Some(super::secret_grants::SecretObserver::new(
        broker,
        &declared.secrets.by_variable,
        struo_core::AccessSubject::Action {
            target_id: context.target_id.to_owned(),
            verb: context.verb.to_owned(),
            action_index: u32::try_from(context.index).unwrap_or(u32::MAX),
            attempt: 1,
        },
        forward,
    )))
}

async fn reuse_early_captured(
    workspace: &std::path::Path,
    early_captured: &BTreeMap<String, (EarlyFileStamp, Digest)>,
    result: &mut ActionResult,
) {
    for (path, (stamp, digest)) in early_captured {
        if let Ok(meta) = tokio::fs::symlink_metadata(workspace.join(path.as_str())).await {
            if EarlyFileStamp::of(&meta) == Some(*stamp) {
                result.outputs.insert(path.clone(), *digest);
            }
        }
    }
}

async fn publish_early_output(
    context: &DeclaredActionContext<'_>,
    declared: &DeclaredAction,
    lease: &ExecutionPermit,
    capture: CaptureMode,
    index: usize,
    early_captured: &mut BTreeMap<String, (EarlyFileStamp, Digest)>,
) -> Result<()> {
    let path = super::workspace_path(&declared.ready_outputs[index].path, "ready output")?;
    let resolved = path.resolve(context.workspace);
    let pipeline = context.pipeline.expect("ready-output pipeline");
    // Local consumers can read the file directly. Completion captures
    // the bytes once and checks them against the published digest.
    let defer_storage = capture == CaptureMode::DeferredStatefulUncompressed
        && pipeline.can_publish_completed(context.target_id, path.as_str());
    let before_stamp = if defer_storage {
        None
    } else {
        let meta = tokio::fs::symlink_metadata(&resolved).await?;
        anyhow::ensure!(meta.is_file(), "ready output must be a regular file");
        EarlyFileStamp::of(&meta)
    };
    let digest = if defer_storage {
        lease
            .run_blocking(move || struo_core::digest_output_file(&resolved))
            .await??
            .ok_or_else(|| anyhow::anyhow!("ready output must be a regular file"))?
    } else if capture.uses_raw_capture() {
        completed_outputs::capture_raw_or_local(&path, context.workspace, context.cache, lease)
            .await?
    } else {
        struo_core::capture_outputs_admitted(
            std::slice::from_ref(&path),
            context.workspace,
            &context.cache.local_tier(),
            OutputSymlinkMode::default(),
            Some(lease),
        )
        .await?[path.as_str()]
    };
    if let Some(before) = before_stamp {
        let after = tokio::fs::symlink_metadata(path.resolve(context.workspace)).await;
        if after.is_ok_and(|meta| EarlyFileStamp::of(&meta) == Some(before)) {
            early_captured.insert(path.as_str().to_owned(), (before, digest));
        }
    }
    pipeline
        .ready(context.target_id, path.as_str(), digest)
        .await?;
    tracing::debug!(
        target = context.target_id,
        path = path.as_str(),
        "published early action output"
    );
    Ok(())
}

async fn capture_local_uncompressed(
    context: &DeclaredActionContext<'_>,
    declared: &DeclaredAction,
    lease: &ExecutionPermit,
    early_captured: &BTreeMap<String, (EarlyFileStamp, Digest)>,
    result: &mut ActionResult,
) -> Result<()> {
    let outputs = declared
        .outputs
        .iter()
        .map(|path| super::workspace_path(path, "local command output"))
        .collect::<Result<Vec<_>>>()?;
    for path in &outputs {
        if let Some((stamp, digest)) = early_captured.get(path.as_str()) {
            if let Ok(meta) = tokio::fs::symlink_metadata(path.resolve(context.workspace)).await {
                if EarlyFileStamp::of(&meta) == Some(*stamp) {
                    result.outputs.insert(path.as_str().to_owned(), *digest);
                    continue;
                }
            }
        }
        let digest = match completed_outputs::capture_raw_or_local(
            path,
            context.workspace,
            context.cache,
            lease,
        )
        .await
        {
            Ok(digest) => digest,
            Err(error) => {
                let error =
                    super::explain_missing_output(error.into(), result.stderr, context.cache);
                return Err(error.await);
            }
        };
        result.outputs.insert(path.as_str().to_owned(), digest);
    }
    Ok(())
}

impl ExecutionInputs {
    fn from_context(
        context: &DeclaredActionContext<'_>,
        action: &Action,
        declared: &DeclaredAction,
    ) -> Result<Self> {
        let locality = if struo_core::resolve_executor(action)? != struo_core::Executor::Local {
            ActionLocality::Remote
        } else if matches!(
            action,
            Action::RunCommand {
                sandbox: SandboxMode::Off,
                ..
            }
        ) {
            ActionLocality::LocalUnsandboxed
        } else {
            ActionLocality::LocalSandboxed
        };
        let deferred = if super::local_reuse::uncompressed_capture(context, action, declared)? {
            DeferredCapture::StatefulUncompressed
        } else if completed_outputs::enabled(context, action, declared)
            || declared
                .local_state
                .as_ref()
                .is_some_and(|state| !state.outputs.is_empty())
        {
            DeferredCapture::Standard
        } else {
            DeferredCapture::None
        };
        Ok(Self {
            locality,
            cache_tier: if context.cache.has_remote() {
                CacheTier::WithRemote
            } else {
                CacheTier::LocalOnly
            },
            deferred,
            has_pipeline: context.pipeline.is_some(),
            has_ready_outputs: !declared.ready_outputs.is_empty(),
        })
    }
}

pub(super) async fn execute(
    context: &DeclaredActionContext<'_>,
    action: &Action,
    declared: &DeclaredAction,
    lease: ExecutionPermit,
) -> Result<ActionResult> {
    let plan = ExecutionPlan::decide(ExecutionInputs::from_context(context, action, declared)?);
    let (observer, mut receiver) = Observer::new(&declared.ready_outputs, context.output_observer);
    let forward = match plan.forwarding {
        OutputForwarding::None => None,
        OutputForwarding::Direct => context.output_observer,
        OutputForwarding::ThroughReadinessObserver => Some(&observer as &dyn ActionOutputObserver),
    };
    // A cached action that uses secrets asks this observer for them when
    // its process starts; a cache hit never gets here.
    let secrets = secret_observer(context, declared, forward)?;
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
        plan.capture.defer_capture(),
        declared.cacheable,
    )
    .instrument(tracing::debug_span!(
        "graph_action",
        target = context.target_id,
        action_index = context.index,
        identifier = context.identifier
    ));
    tokio::pin!(execution);
    let mut early_captured: BTreeMap<String, (EarlyFileStamp, Digest)> = BTreeMap::new();
    let mut result = loop {
        tokio::select! {
            biased;
            Some(index) = receiver.recv(), if plan.watch_ready_outputs => {
                publish_early_output(
                    context,
                    declared,
                    &lease,
                    plan.capture,
                    index,
                    &mut early_captured,
                )
                .await?;
            }
            result = &mut execution => {
                observer.finish();
                break result?;
            }
        }
    };
    if result.exit_code == 0 {
        // Storing what a compiler made takes tens of milliseconds, and the next
        // compiler need not wait for that.
        if plan.capture != CaptureMode::Immediate {
            lease.release_cpu_slots();
            super::super::window::yield_place();
        }
        match plan.capture {
            CaptureMode::DeferredStatefulUncompressed => {
                reuse_early_captured(context.workspace, &early_captured, &mut result).await;
            }
            CaptureMode::LocalUncompressed => {
                capture_local_uncompressed(context, declared, &lease, &early_captured, &mut result)
                    .await?;
            }
            CaptureMode::Immediate | CaptureMode::DeferredStandard => {}
        }
    }
    if let Some(pipeline) = context.pipeline {
        pipeline.validate(context.target_id, &result.outputs)?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use struo_core::{ActionOutputObserver, ActionOutputStream};
    use struo_frontend::analysis::DeclaredReadyOutput;

    use super::{
        ActionLocality, CacheTier, CaptureMode, DeferredCapture, ExecutionInputs, ExecutionPlan,
        Observer, OutputForwarding, LINE_LIMIT,
    };

    #[derive(Default)]
    struct RecordingObserver {
        chunks: Mutex<Vec<(ActionOutputStream, Vec<u8>)>>,
    }

    impl RecordingObserver {
        fn combined(&self, stream: ActionOutputStream) -> String {
            let bytes: Vec<u8> = self
                .chunks
                .lock()
                .unwrap()
                .iter()
                .filter(|(recorded, _)| *recorded == stream)
                .flat_map(|(_, bytes)| bytes.iter().copied())
                .collect();
            String::from_utf8(bytes).unwrap()
        }
    }

    impl ActionOutputObserver for RecordingObserver {
        fn observe(&self, stream: ActionOutputStream, bytes: &[u8]) {
            self.chunks.lock().unwrap().push((stream, bytes.to_vec()));
        }
    }

    fn rule(
        path: &str,
        stream: &str,
        event: &[(&str, &str)],
        rendered_field: Option<&str>,
    ) -> DeclaredReadyOutput {
        DeclaredReadyOutput {
            path: path.to_owned(),
            stream: stream.to_owned(),
            event: event
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect::<BTreeMap<_, _>>(),
            rendered_field: rendered_field.map(str::to_owned),
        }
    }

    #[test]
    fn observer_matches_chunked_json_once_and_respects_stream_scope() {
        let rules = [
            rule(
                "out/artifact.meta",
                "stdout",
                &[("reason", "build-artifact"), ("kind", "meta")],
                Some("rendered"),
            ),
            rule("out/err.log", "stderr", &[("status", "ready")], None),
        ];
        let recorded = RecordingObserver::default();
        let (observer, mut receiver) = Observer::new(&rules, Some(&recorded));

        // Split one JSON event across chunks; stderr with the same payload must not trigger rule 0.
        observer.observe(
            ActionOutputStream::Stderr,
            br#"{"reason":"build-artifact","kind":"meta"}"#,
        );
        observer.observe(ActionOutputStream::Stderr, b"\n");
        assert!(receiver.try_recv().is_err());

        observer.observe(ActionOutputStream::Stdout, br#"{"reason":"build-"#);
        observer.observe(
            ActionOutputStream::Stdout,
            br#"artifact","kind":"meta","rendered":"ok\n"}"#,
        );
        observer.observe(ActionOutputStream::Stdout, b"\n");
        assert_eq!(receiver.try_recv().ok(), Some(0));

        // Duplicate matching event does not fire a second time.
        observer.observe(
            ActionOutputStream::Stdout,
            br#"{"reason":"build-artifact","kind":"meta","rendered":"again\n"}"#,
        );
        observer.observe(ActionOutputStream::Stdout, b"\n");
        assert!(receiver.try_recv().is_err());

        // Trailing unterminated rendered JSON flushes on finish().
        observer.observe(ActionOutputStream::Stdout, br#"{"rendered":"tail"}"#);
        assert_eq!(recorded.combined(ActionOutputStream::Stdout), "ok\nagain\n");
        observer.finish();
        assert_eq!(
            recorded.combined(ActionOutputStream::Stdout),
            "ok\nagain\ntail"
        );
        // Calling finish() twice does not duplicate the flushed tail.
        observer.finish();
        assert_eq!(
            recorded.combined(ActionOutputStream::Stdout),
            "ok\nagain\ntail"
        );
    }

    #[test]
    fn observer_flushes_oversized_lines_raw_and_resumes_parsing_after_newline() {
        let rules = [rule(
            "out/artifact.meta",
            "stdout",
            &[("reason", "ready")],
            Some("rendered"),
        )];
        let recorded = RecordingObserver::default();
        let (observer, mut receiver) = Observer::new(&rules, Some(&recorded));

        let mut oversized = vec![b'x'; LINE_LIMIT + 5];
        oversized.push(b'\n');
        observer.observe(ActionOutputStream::Stdout, &oversized);
        assert!(receiver.try_recv().is_err());
        assert_eq!(
            recorded.combined(ActionOutputStream::Stdout).len(),
            LINE_LIMIT + 6
        );

        // Next line after the oversized line parses normally again.
        observer.observe(
            ActionOutputStream::Stdout,
            br#"{"reason":"ready","rendered":"done\n"}"#,
        );
        observer.observe(ActionOutputStream::Stdout, b"\n");
        assert_eq!(receiver.try_recv().ok(), Some(0));
        assert!(recorded
            .combined(ActionOutputStream::Stdout)
            .ends_with("done\n"));
    }

    #[test]
    fn execution_plan_selects_expected_capture_and_forwarding_modes() {
        let base = ExecutionInputs {
            locality: ActionLocality::LocalUnsandboxed,
            cache_tier: CacheTier::LocalOnly,
            deferred: DeferredCapture::None,
            has_pipeline: true,
            has_ready_outputs: true,
        };

        // Local-only unsandboxed command without remote cache uses LocalUncompressed.
        let plan = ExecutionPlan::decide(base);
        assert_eq!(
            plan,
            ExecutionPlan {
                watch_ready_outputs: true,
                forwarding: OutputForwarding::ThroughReadinessObserver,
                capture: CaptureMode::LocalUncompressed,
            }
        );
        assert!(plan.capture.defer_capture());
        assert!(plan.capture.uses_raw_capture());

        // Stateful uncompressed takes precedence over local_uncompressed and remote cache.
        let stateful = ExecutionPlan::decide(ExecutionInputs {
            cache_tier: CacheTier::WithRemote,
            deferred: DeferredCapture::StatefulUncompressed,
            ..base
        });
        assert_eq!(stateful.capture, CaptureMode::DeferredStatefulUncompressed);
        assert!(stateful.capture.defer_capture());
        assert!(stateful.capture.uses_raw_capture());

        // Completed or local-state outputs without stateful_uncompressed defer standard capture.
        let completed = ExecutionPlan::decide(ExecutionInputs {
            deferred: DeferredCapture::Standard,
            ..base
        });
        assert_eq!(completed.capture, CaptureMode::DeferredStandard);
        assert!(completed.capture.defer_capture());
        assert!(!completed.capture.uses_raw_capture());

        // Remote cache with no deferred outputs uses immediate capture.
        let remote_cache = ExecutionPlan::decide(ExecutionInputs {
            cache_tier: CacheTier::WithRemote,
            has_ready_outputs: false,
            ..base
        });
        assert_eq!(
            remote_cache,
            ExecutionPlan {
                watch_ready_outputs: false,
                forwarding: OutputForwarding::Direct,
                capture: CaptureMode::Immediate,
            }
        );
        assert!(!remote_cache.capture.defer_capture());

        // Sandboxed local command keeps observer forwarding for rendering, but disables early watch.
        let sandboxed = ExecutionPlan::decide(ExecutionInputs {
            locality: ActionLocality::LocalSandboxed,
            ..base
        });
        assert!(!sandboxed.watch_ready_outputs);
        assert_eq!(
            sandboxed.forwarding,
            OutputForwarding::ThroughReadinessObserver
        );
        assert_eq!(sandboxed.capture, CaptureMode::Immediate);

        // Remote execution disables forwarding, readiness watching, and deferred capture.
        let remote = ExecutionPlan::decide(ExecutionInputs {
            locality: ActionLocality::Remote,
            deferred: DeferredCapture::StatefulUncompressed,
            ..base
        });
        assert_eq!(
            remote,
            ExecutionPlan {
                watch_ready_outputs: false,
                forwarding: OutputForwarding::None,
                capture: CaptureMode::Immediate,
            }
        );
    }
}
