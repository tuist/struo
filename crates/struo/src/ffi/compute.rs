//! Remote execution across the C boundary.
//!
//! A submitted action or build runs on the shared runtime and is named by an
//! operation number, so a host never owns a pointer whose lifetime it must
//! track. Waiting takes a timeout, so a host can poll without blocking its
//! event loop for the length of a build. An operation is forgotten once a
//! wait returns its outcome or it is cancelled.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use struo_cas::ActionResult;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::protocol::CacheSelection;
use crate::{
    digest_from_hex, BuildEvent, BuildFailure, BuildRequest, BuiltTarget, CachePolicy, Compute,
    Error, Platform, RemoteAction, RemoteExecution, Run,
};

struct Operation {
    task: JoinHandle<crate::Result<OperationState>>,
    events: Arc<Events>,
}

/// Events a host that never waits can leave behind before the oldest are
/// dropped.
const MAX_EVENTS: usize = 4096;

/// What a build reported since the last wait.
#[derive(Default)]
struct Events {
    queue: Mutex<(VecDeque<BuildEvent>, u64)>,
    ready: Notify,
}

impl Events {
    fn push(&self, event: BuildEvent) {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if queue.0.len() == MAX_EVENTS {
            queue.0.pop_front();
            queue.1 += 1;
        }
        queue.0.push_back(event);
        self.ready.notify_one();
    }

    fn take(&self) -> Vec<BuildEvent> {
        let (events, count) =
            std::mem::take(&mut *self.queue.lock().unwrap_or_else(PoisonError::into_inner));
        let dropped = (count > 0).then_some(BuildEvent::Dropped { count });
        dropped.into_iter().chain(events).collect()
    }
}

fn operations() -> &'static Mutex<HashMap<u64, Operation>> {
    static OPERATIONS: std::sync::OnceLock<Mutex<HashMap<u64, Operation>>> =
        std::sync::OnceLock::new();
    OPERATIONS.get_or_init(Mutex::default)
}

static NEXT_OPERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Deserialize)]
pub(super) struct SubmitRequest {
    #[serde(flatten)]
    cache: CacheSelection,
    /// Providers in order of preference. When empty, the workspace's
    /// execution provider, or the one named by `provider`, is used.
    #[serde(default)]
    pool: Vec<RemoteExecution>,
    provider: Option<String>,
    state_root: Option<PathBuf>,
    action: ActionRequest,
}

#[derive(Debug, Deserialize)]
pub(super) struct SubmitBuildRequest {
    #[serde(flatten)]
    cache: CacheSelection,
    build: BuildRequest,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionRequest {
    argv: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    cwd: Option<String>,
    #[serde(default)]
    inputs: BTreeMap<String, String>,
    #[serde(default)]
    outputs: Vec<String>,
    cpus: Option<usize>,
    memory_bytes: Option<u64>,
    timeout_ms: Option<u64>,
    platform: Option<String>,
    #[serde(default)]
    cache_policy: CachePolicyRequest,
    #[serde(default)]
    accept_undeclared_size: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CachePolicyRequest {
    #[default]
    ReadWrite,
    WriteOnly,
    Off,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OperationRequest {
    operation: u64,
    #[serde(default)]
    timeout_ms: u64,
}

#[derive(Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(super) enum OperationState {
    Running {
        #[serde(skip_serializing_if = "Vec::is_empty")]
        events: Vec<BuildEvent>,
    },
    Done {
        action_digest: String,
        placement: String,
        cached: bool,
        result: ActionResult,
    },
    Built {
        targets: Vec<BuiltTarget>,
        events: Vec<BuildEvent>,
    },
    Failed {
        failure: Box<BuildFailure>,
        events: Vec<BuildEvent>,
    },
    Cancelled,
}

impl From<Run> for OperationState {
    fn from(run: Run) -> Self {
        Self::Done {
            action_digest: run.action_digest.to_hex(),
            placement: run.placement,
            cached: run.cached,
            result: run.result,
        }
    }
}

#[derive(Debug, Serialize)]
pub(super) struct Submitted {
    operation: u64,
}

pub(super) fn submit(request: SubmitRequest) -> crate::Result<Submitted> {
    let action = remote_action(request.action)?;
    let cache = super::cache_from_selection(CacheSelection {
        local_cache_root: request.cache.local_cache_root.clone(),
        workspace_root: request.cache.workspace_root.clone(),
    })?;
    let compute = if request.pool.is_empty() {
        let workspace = request.cache.workspace_root.ok_or_else(|| {
            Error::InvalidArgument(
                "nothing chooses an execution provider; open the cache of a workspace that \
                 configures one, or pass a pool of providers"
                    .into(),
            )
        })?;
        Compute::from_workspace(workspace, request.provider.as_deref())?
    } else {
        Compute::new(request.pool)
    };
    let compute = match request.state_root {
        Some(root) => compute.with_state_root(root),
        None => compute,
    };
    start(Arc::default(), async move {
        Ok(compute.run(&cache, action).await?.into())
    })
}

pub(super) fn submit_build(request: SubmitBuildRequest) -> crate::Result<Submitted> {
    let cache =
        if request.cache.local_cache_root.is_some() || request.cache.workspace_root.is_some() {
            Some(super::cache_from_selection(request.cache)?)
        } else {
            None
        };
    let build = request.build.build(cache);
    let events = Arc::<Events>::default();
    let sink = Arc::clone(&events);
    start(Arc::clone(&events), async move {
        match build.run(|event| sink.push(event)).await {
            Ok(report) => Ok(OperationState::Built {
                targets: report.targets,
                events: sink.take(),
            }),
            Err(Error::Build(failure)) => Ok(OperationState::Failed {
                failure,
                events: sink.take(),
            }),
            Err(error) => Err(error),
        }
    })
}

fn start(
    events: Arc<Events>,
    work: impl Future<Output = crate::Result<OperationState>> + Send + 'static,
) -> crate::Result<Submitted> {
    let task = super::runtime()?.spawn(work);
    let operation = NEXT_OPERATION.fetch_add(1, Ordering::Relaxed);
    operations()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(operation, Operation { task, events });
    Ok(Submitted { operation })
}

pub(super) fn wait(request: &OperationRequest) -> crate::Result<OperationState> {
    let mut operation = take(request.operation)?;
    let finished = super::runtime()?.block_on(async {
        let events = Arc::clone(&operation.events);
        tokio::select! {
            biased;
            finished = &mut operation.task => Some(finished),
            () = events.ready.notified() => None,
            () = tokio::time::sleep(Duration::from_millis(request.timeout_ms)) => None,
        }
    });
    match finished {
        None => {
            let events = operation.events.take();
            operations()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(request.operation, operation);
            Ok(OperationState::Running { events })
        }
        Some(Err(error)) if error.is_cancelled() => Ok(OperationState::Cancelled),
        Some(Err(error)) => Err(struo_cas::Error::Remote {
            provider: "sdk",
            operation: "compute",
            message: error.to_string(),
        }
        .into()),
        Some(Ok(state)) => state,
    }
}

pub(super) fn cancel(request: &OperationRequest) -> crate::Result<OperationState> {
    take(request.operation)?.task.abort();
    Ok(OperationState::Cancelled)
}

fn take(operation: u64) -> crate::Result<Operation> {
    operations()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&operation)
        .ok_or_else(|| {
            Error::InvalidArgument(format!(
                "operation {operation} is unknown, finished, or being waited on by another call"
            ))
        })
}

fn remote_action(request: ActionRequest) -> crate::Result<RemoteAction> {
    let mut action = RemoteAction::new(request.argv);
    for (name, value) in request.env {
        action = action.env(name, value);
    }
    if let Some(cwd) = request.cwd {
        action = action.cwd(cwd);
    }
    for (path, digest) in request.inputs {
        action = action.input(path, digest_from_hex(&digest)?);
    }
    for path in request.outputs {
        action = action.output(path);
    }
    if let Some(cpus) = request.cpus {
        action = action.cpus(cpus);
    }
    if request.accept_undeclared_size {
        action = action.accept_undeclared_size();
    }
    if let Some(bytes) = request.memory_bytes {
        action = action.memory_bytes(bytes);
    }
    if let Some(timeout) = request.timeout_ms {
        action = action.timeout(Duration::from_millis(timeout));
    }
    if let Some(platform) = request.platform {
        let parsed = Platform::parse(&platform).ok_or_else(|| {
            Error::InvalidArgument(format!(
                "platform `{platform}` must have the form os/arch, such as linux/aarch64"
            ))
        })?;
        action = action.platform(parsed);
    }
    Ok(action.cache_policy(match request.cache_policy {
        CachePolicyRequest::ReadWrite => CachePolicy::ReadWrite,
        CachePolicyRequest::WriteOnly => CachePolicy::WriteOnly,
        CachePolicyRequest::Off => CachePolicy::Off,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_that_falls_behind_learns_how_many_events_it_missed() {
        let events = Arc::<Events>::default();
        for count in 0..MAX_EVENTS + 3 {
            let count = u32::try_from(count).unwrap();
            events.push(BuildEvent::Planned { count });
        }
        let operation = start(events, std::future::pending()).unwrap().operation;
        let poll = || {
            let request = OperationRequest {
                operation,
                timeout_ms: 0,
            };
            match wait(&request).unwrap() {
                OperationState::Running { events } => events,
                other => panic!("expected a running operation, got {other:?}"),
            }
        };
        let late = poll();
        assert_eq!(late.len(), MAX_EVENTS + 1);
        assert!(matches!(late[0], BuildEvent::Dropped { count: 3 }));
        assert!(matches!(late[1], BuildEvent::Planned { count: 3 }));
        assert!(poll().is_empty());
        cancel(&OperationRequest {
            operation,
            timeout_ms: 0,
        })
        .unwrap();
    }
}
