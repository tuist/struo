//! Machines that stay up across several commands of one run.
//!
//! The command that starts a machine reserves resources for the machine's
//! whole life, and later commands run under that reservation instead of
//! queueing for their own.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use struo_cas::{ActionResult, CacheProvider};

use super::{PreparedCommand, Sandboxes};
use crate::{Action, ActionOutputObserver, Error, ExecutionPermit, Executor, Result};

/// How a command uses a machine that outlives it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MachineUse {
    /// Names the machine within one run.
    pub name: String,
    /// Start the machine from this image before the command. Without it, the
    /// machine must already be running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Size of the writable disk of a machine this command starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_mib: Option<u32>,
    /// The guest user that runs the command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Stop and remove the machine after the command.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stop: bool,
}

/// A running machine. Dropping it without [`stop`](Self::stop) must still
/// remove the machine in the end.
pub trait Guest: Send + Sync {
    /// Run `command` as `user`, or as the image's own user.
    fn run<'a>(
        &'a self,
        command: &'a PreparedCommand<'a>,
        user: Option<&'a str>,
        workspace_root: &'a Path,
        cache: &'a CacheProvider,
        observer: Option<&'a dyn ActionOutputObserver>,
    ) -> BoxFuture<'a, Result<ActionResult>>;

    /// Stop and remove the machine, then release its lease.
    fn stop(self: Box<Self>) -> BoxFuture<'static, Result<()>>;
}

struct Slot {
    /// Empty while the machine starts and once it is stopped. Held for the
    /// length of a command, so commands on one machine never overlap.
    guest: Arc<tokio::sync::Mutex<Option<Box<dyn Guest>>>>,
    permit: ExecutionPermit,
}

/// The machines one run has open.
#[derive(Default)]
pub struct Machines {
    slots: Mutex<HashMap<String, Slot>>,
}

impl Machines {
    fn slots(&self) -> MutexGuard<'_, HashMap<String, Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The reservation a command on the running machine `name` uses, or `None`
    /// when the command has to be admitted because it starts the machine.
    pub fn permit(&self, name: &str) -> Option<ExecutionPermit> {
        self.slots().get(name).map(|slot| slot.permit.clone())
    }

    /// Run `action` on the machine `machine` names. A command that fails
    /// stops the machine, because nothing that depends on it will run.
    /// `observer` sees the command's output as it is written.
    pub async fn run(
        &self,
        machine: &MachineUse,
        action: &Action,
        workspace_root: &Path,
        cache: &CacheProvider,
        observer: Option<&dyn ActionOutputObserver>,
        lease: ExecutionPermit,
    ) -> Result<ActionResult> {
        let sandboxes = super::sandboxes(Executor::Microsandbox)?;
        self.run_with(
            sandboxes,
            machine,
            action,
            workspace_root,
            cache,
            observer,
            lease,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_with(
        &self,
        sandboxes: &dyn Sandboxes,
        machine: &MachineUse,
        action: &Action,
        workspace_root: &Path,
        cache: &CacheProvider,
        observer: Option<&dyn ActionOutputObserver>,
        lease: ExecutionPermit,
    ) -> Result<ActionResult> {
        let Action::RunCommand {
            argv,
            env,
            cwd,
            inputs,
            outputs,
            resources,
            timeout_ms,
            success_exit_codes,
            ..
        } = action
        else {
            return Err(error(machine, "only commands can run on a machine"));
        };
        let command = PreparedCommand {
            lease: Some(lease.clone()),
            argv,
            env,
            cwd: cwd.as_ref(),
            inputs,
            outputs,
            resources,
            redirect: crate::local::Redirect {
                stdout: None,
                stderr: None,
            },
            timeout_ms: *timeout_ms,
            success_exit_codes,
            state_root: None,
        };

        let guest = match &machine.image {
            Some(_) => {
                let guest = Arc::new(tokio::sync::Mutex::new(None));
                match self.slots().entry(machine.name.clone()) {
                    Entry::Occupied(_) => return Err(error(machine, "is already running")),
                    Entry::Vacant(entry) => entry.insert(Slot {
                        guest: Arc::clone(&guest),
                        permit: lease.clone(),
                    }),
                };
                guest
            }
            None => self
                .slots()
                .get(&machine.name)
                .map(|slot| Arc::clone(&slot.guest))
                .ok_or_else(|| error(machine, "is not running"))?,
        };
        let mut guest = guest.lock().await;
        if let Some(image) = &machine.image {
            match sandboxes
                .start_machine(image, machine.disk_mib, resources, cache, lease)
                .await
            {
                Ok(started) => *guest = Some(started),
                Err(error) => {
                    self.slots().remove(&machine.name);
                    return Err(error);
                }
            }
        }
        let running = guest
            .as_ref()
            .ok_or_else(|| error(machine, "is not running"))?;
        let result = running
            .run(
                &command,
                machine.user.as_deref(),
                workspace_root,
                cache,
                observer,
            )
            .await;

        let succeeded = result
            .as_ref()
            .is_ok_and(|result| command.accepts_exit_code(result.exit_code));
        if succeeded && !machine.stop {
            return result;
        }
        let stopped = match guest.take() {
            Some(guest) => guest.stop().await,
            None => Ok(()),
        };
        self.slots().remove(&machine.name);
        match (result, stopped) {
            (Ok(_), Err(error)) if succeeded => Err(error),
            (result, Err(error)) => {
                tracing::warn!(machine = %machine.name, %error, "failed to stop a machine after its command failed");
                result
            }
            (result, Ok(())) => result,
        }
    }

    /// Stop every machine that is still open.
    pub async fn stop_all(&self) {
        let open = std::mem::take(&mut *self.slots());
        futures::future::join_all(open.into_iter().map(|(name, slot)| async move {
            let guest = slot.guest.lock().await.take();
            if let Some(guest) = guest {
                if let Err(error) = guest.stop().await {
                    tracing::warn!(machine = %name, %error, "failed to stop a machine at the end of the run");
                }
            }
        }))
        .await;
    }
}

fn error(machine: &MachineUse, message: &str) -> Error {
    Error::Machine {
        name: machine.name.clone(),
        message: message.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use futures::FutureExt;
    use struo_cas::Cas;

    use super::*;
    use crate::remote::CommandFilesystemSetup;
    use crate::{
        ExecutorResources, NetworkPolicy, OutputSymlinkMode, Platform, RemoteExecution,
        ResourceLimits, ResourcePool, ResourceRequest, SandboxMode,
    };

    const MIB: u64 = 1024 * 1024;

    struct FakeSandboxes;

    /// Runs a command by exiting with the code it names.
    struct Fake {
        _lease: ExecutionPermit,
    }

    impl Sandboxes for FakeSandboxes {
        fn execute<'a>(
            &'a self,
            _executor: Executor,
            _remote: &'a RemoteExecution,
            _command: PreparedCommand<'a>,
            _workspace_root: &'a Path,
            _cache: &'a CacheProvider,
            _stream_to_parent: bool,
            _setup: CommandFilesystemSetup<'a>,
        ) -> BoxFuture<'a, Result<ActionResult>> {
            unreachable!("commands run on a machine")
        }

        fn start_machine<'a>(
            &'a self,
            image: &'a str,
            _disk_mib: Option<u32>,
            _resources: &'a ResourceRequest,
            _cache: &'a CacheProvider,
            lease: ExecutionPermit,
        ) -> BoxFuture<'a, Result<Box<dyn Guest>>> {
            let started: Result<Box<dyn Guest>> = if image == "missing" {
                Err(Error::RemoteProviderConfig {
                    provider: "fake".to_string(),
                    message: "no such image".to_string(),
                })
            } else {
                Ok(Box::new(Fake { _lease: lease }))
            };
            std::future::ready(started).boxed()
        }

        fn docker_limits(&self) -> BoxFuture<'_, Result<(ResourceLimits, Option<Platform>)>> {
            unreachable!("no command runs in Docker")
        }
    }

    impl Guest for Fake {
        fn run<'a>(
            &'a self,
            command: &'a PreparedCommand<'a>,
            _user: Option<&'a str>,
            _workspace_root: &'a Path,
            _cache: &'a CacheProvider,
            _observer: Option<&'a dyn ActionOutputObserver>,
        ) -> BoxFuture<'a, Result<ActionResult>> {
            std::future::ready(Ok(ActionResult {
                exit_code: command.argv[0].parse().unwrap(),
                stdout: None,
                stderr: None,
                outputs: BTreeMap::new(),
            }))
            .boxed()
        }

        fn stop(self: Box<Self>) -> BoxFuture<'static, Result<()>> {
            std::future::ready(Ok(())).boxed()
        }
    }

    struct Run {
        machines: Machines,
        resources: ExecutorResources,
        cache: CacheProvider,
        workspace: tempfile::TempDir,
    }

    impl Run {
        /// A host with room for one machine and one ordinary action.
        fn new() -> Self {
            let workspace = tempfile::tempdir().unwrap();
            let limits =
                ResourceLimits::new(4, 1000 * MIB).with_default_action_memory_bytes(100 * MIB);
            Self {
                machines: Machines::default(),
                resources: ExecutorResources::new(Arc::new(ResourcePool::new(limits))),
                cache: CacheProvider::Local(Cas::open(workspace.path().join("cas"))),
                workspace,
            }
        }

        async fn command(
            &self,
            name: &str,
            image: Option<&str>,
            exit: i32,
            stop: bool,
        ) -> Result<ActionResult> {
            let request = ResourceRequest::new(4, 1000 * MIB);
            let lease = match self.machines.permit(name) {
                Some(permit) => permit,
                None => self.resources.acquire_machine(&request, 0).await?,
            };
            let machine = MachineUse {
                name: name.to_string(),
                image: image.map(str::to_string),
                disk_mib: None,
                user: None,
                stop,
            };
            let action = Action::RunCommand {
                argv: vec![exit.to_string()],
                env: BTreeMap::new(),
                cwd: None,
                input_digest: None,
                inputs: Vec::new(),
                outputs: Vec::new(),
                stdout_path: None,
                stderr_path: None,
                output_symlink_mode: OutputSymlinkMode::default(),
                resources: request,
                sandbox: SandboxMode::Off,
                network: NetworkPolicy::default(),
                timeout_ms: None,
                success_exit_codes: vec![0],
                remote: None,
                toolchain_guard: None,
            };
            self.machines
                .run_with(
                    &FakeSandboxes,
                    &machine,
                    &action,
                    self.workspace.path(),
                    &self.cache,
                    None,
                    lease,
                )
                .await
        }

        async fn ordinary_action(&self) {
            let action = self.resources.acquire_materialization();
            tokio::time::timeout(Duration::from_secs(5), action)
                .await
                .expect("an ordinary action is admitted");
        }
    }

    #[tokio::test]
    async fn a_machine_finishes_its_commands_while_another_waits_to_start() {
        let run = Run::new();
        run.command("a", Some("image"), 0, false).await.unwrap();
        let mut second = Box::pin(run.command("b", Some("image"), 0, true));
        assert!(futures::poll!(&mut second).is_pending());

        run.ordinary_action().await;
        run.command("a", None, 0, false).await.unwrap();
        assert!(futures::poll!(&mut second).is_pending());
        run.command("a", None, 0, true).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), second)
            .await
            .expect("the second machine starts once the first one stopped")
            .unwrap();
    }

    #[tokio::test]
    async fn a_failed_command_or_start_gives_the_machine_up() {
        let run = Run::new();
        run.command("a", Some("image"), 0, false).await.unwrap();
        let failed = run.command("a", None, 3, false).await.unwrap();
        assert_eq!(failed.exit_code, 3);
        assert!(run.machines.permit("a").is_none());

        assert!(run.command("b", Some("missing"), 0, false).await.is_err());
        assert!(run.machines.permit("b").is_none());

        run.command("c", Some("image"), 0, true)
            .now_or_never()
            .expect("the failed machines returned their capacity")
            .unwrap();
    }

    #[tokio::test]
    async fn a_machine_is_started_once_and_only_used_while_it_runs() {
        let run = Run::new();
        let error = run.command("a", None, 0, false).await.unwrap_err();
        assert_eq!(error.to_string(), "machine `a` is not running");
        run.command("a", Some("image"), 0, false).await.unwrap();
        let error = run.command("a", Some("image"), 0, false).await.unwrap_err();
        assert_eq!(error.to_string(), "machine `a` is already running");
        run.command("a", None, 0, false).await.unwrap();

        run.machines.stop_all().await;
        assert!(run.machines.permit("a").is_none());
        run.command("b", Some("image"), 0, true)
            .now_or_never()
            .expect("stopping every machine returned its capacity")
            .unwrap();
    }
}
