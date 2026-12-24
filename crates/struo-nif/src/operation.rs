use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use futures::FutureExt;
use rustler::env::SavedTerm;
use rustler::{Encoder, Env, LocalPid, Monitor, OwnedEnv, Resource, ResourceArc, Term};
use tokio::runtime::Runtime;
use tokio::task::AbortHandle;

use crate::error::Failure;

mod atoms {
    rustler::atoms! { ok, error, event, struo }
}

/// Work running for one Erlang process. It stops when it is cancelled or when
/// that process exits, and sends nothing afterwards.
#[derive(Default)]
pub(crate) struct Operation(Mutex<State>);

#[derive(Default)]
struct State {
    closed: bool,
    task: Option<AbortHandle>,
}

#[rustler::resource_impl]
impl Resource for Operation {
    const IMPLEMENTS_DOWN: bool = true;

    fn down<'a>(&'a self, _env: Env<'a>, _pid: LocalPid, _monitor: Monitor) {
        self.close();
    }
}

impl Operation {
    fn close(&self) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.closed = true;
        if let Some(task) = state.task.take() {
            task.abort();
        }
    }

    fn is_closed(&self) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).closed
    }

    /// Sends under the lock `close` takes, so no message follows a
    /// cancellation that has returned. Schedulers wait for that lock, so
    /// `send` must take the same short time for a message of any size.
    fn send(&self, send: impl FnOnce()) {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.closed {
            send();
        }
    }
}

/// Where an operation's messages go. Each is `{:struo, reference, body}`.
pub(crate) struct Reporter {
    operation: ResourceArc<Operation>,
    pid: LocalPid,
    /// The reference, with the environment that keeps it alive.
    reference: Mutex<(OwnedEnv, SavedTerm)>,
}

impl Reporter {
    /// Send `{:event, event}`.
    pub(crate) fn report(&self, event: &impl Encoder) {
        self.send(|env| (atoms::event(), event).encode(env));
    }

    fn send(&self, body: impl for<'a> FnOnce(Env<'a>) -> Term<'a>) {
        if self.operation.is_closed() {
            return;
        }
        let mut environment = OwnedEnv::new();
        let message = environment.run(|env| {
            let saved = self
                .reference
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let reference = saved.0.run(|held| saved.1.load(held).in_env(env));
            environment.save((atoms::struo(), reference, body(env)).encode(env))
        });
        self.operation.send(|| {
            // Sending fails only when the process has exited, and nobody is
            // left to tell.
            let _ = environment.send_and_clear(&self.pid, |env| message.load(env));
        });
    }
}

/// Runs `work` for the calling process, which receives
/// `{:struo, reference, {:ok, value} | {:error, error}}`.
pub(crate) fn start<'a, T, W>(env: Env<'a>, reference: Term<'a>, work: W) -> ResourceArc<Operation>
where
    T: Encoder + Send + 'static,
    W: Future<Output = Result<T, Failure>> + Send + 'static,
{
    start_reporting(env, reference, |_| work)
}

/// Like [`start`], for work that also reports events before its outcome.
pub(crate) fn start_reporting<'a, T, W>(
    env: Env<'a>,
    reference: Term<'a>,
    work: impl FnOnce(Arc<Reporter>) -> W,
) -> ResourceArc<Operation>
where
    T: Encoder + Send + 'static,
    W: Future<Output = Result<T, Failure>> + Send + 'static,
{
    let operation = ResourceArc::new(Operation::default());
    let pid = env.pid();
    if env.monitor(&operation, &pid).is_none() {
        return operation;
    }
    let environment = OwnedEnv::new();
    let reference = environment.save(reference);
    let reporter = Arc::new(Reporter {
        reference: Mutex::new((environment, reference)),
        operation: operation.clone(),
        pid,
    });
    let work = work(Arc::clone(&reporter));
    let task = runtime().spawn(async move {
        let outcome = AssertUnwindSafe(work)
            .catch_unwind()
            .await
            .unwrap_or_else(|payload| Err(Failure::panicked(payload.as_ref())));
        reporter.send(|env| match outcome {
            Ok(value) => (atoms::ok(), value).encode(env),
            Err(failure) => (atoms::error(), failure).encode(env),
        });
    });
    let mut state = operation.0.lock().unwrap_or_else(PoisonError::into_inner);
    if state.closed {
        task.abort();
    } else {
        state.task = Some(task.abort_handle());
    }
    drop(state);
    operation
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "Rustler decodes each argument into an owned value"
)]
#[rustler::nif]
fn cancel(operation: ResourceArc<Operation>) -> rustler::Atom {
    operation.close();
    atoms::ok()
}

fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .thread_name("struo")
            .enable_all()
            .build()
            .expect("the operating system can start threads");
        // Opening a shared cache can run a command that fetches a token.
        let entered = runtime.enter();
        struo_core::prepare_embedding().expect("the runtime handles signals");
        drop(entered);
        runtime
    })
}
