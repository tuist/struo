//! Starts commands that end with this process from one thread that lives as long
//! as it does.
//!
//! Bubblewrap's `--die-with-parent` asks Linux for a signal when its parent
//! dies, and Linux sends it when the *thread* that started Bubblewrap exits.
//! Tokio retires idle threads, so a sandbox started from one of them would be
//! killed while Struo is still waiting for it.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, PoisonError};

use tokio::process::{Child, Command};
use tokio::runtime::Handle;

use super::sys::TerminationSignalsHeld;

struct Request {
    command: Command,
    runtime: Handle,
    reply: mpsc::Sender<(Command, io::Result<Child>)>,
}

static STARTER: Mutex<Option<mpsc::Sender<Request>>> = Mutex::new(None);

pub(super) fn needed(command: &std::process::Command) -> bool {
    dies_with_process() || command.get_args().any(|arg| arg == "--die-with-parent")
}

static DIE_WITH_PROCESS: AtomicBool = AtomicBool::new(false);

pub(super) fn dies_with_process() -> bool {
    DIE_WITH_PROCESS.load(Ordering::Relaxed)
}

pub(super) fn die_with_process() {
    DIE_WITH_PROCESS.store(true, Ordering::Relaxed);
}

/// Spawn `command` from the lasting thread and wait until it has started.
///
/// The caller holds termination signals and restores its own mask in the
/// child. The lasting thread inherits the held mask, so a handler never runs
/// there and waits for a group that only this thread can help publish.
pub(super) fn spawn(command: &mut Command, _held: &TerminationSignalsHeld) -> io::Result<Child> {
    if dies_with_process() {
        super::sys::kill_with_parent(command);
    }
    let (reply, started) = mpsc::channel();
    let request = Request {
        command: std::mem::replace(command, Command::new("")),
        runtime: Handle::current(),
        reply,
    };
    let stopped = || io::Error::other("the thread that starts sandboxes has stopped");
    starter()?.send(request).map_err(|_| stopped())?;
    let (returned, child) = started.recv().map_err(|_| stopped())?;
    *command = returned;
    child
}

fn starter() -> io::Result<mpsc::Sender<Request>> {
    let mut starter = STARTER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(requests) = &*starter {
        return Ok(requests.clone());
    }
    let (requests, incoming) = mpsc::channel::<Request>();
    std::thread::Builder::new()
        .name("sandbox-starter".into())
        .spawn(move || {
            for mut request in incoming {
                let _entered = request.runtime.enter();
                let child = request.command.spawn();
                let _ = request.reply.send((request.command, child));
            }
        })?;
    Ok(starter.insert(requests).clone())
}
