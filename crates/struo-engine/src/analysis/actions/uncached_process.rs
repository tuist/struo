//! Lifecycle of a command an uncacheable action spawns directly.
//!
//! Killing only the spawned process leaves whatever it started running, and a
//! descendant that inherited the stderr pipe keeps the capture from ever
//! seeing end of file. The command runs as an [`ActionProcessGroup`], the
//! same supervised group local actions use: its leader is observed exiting
//! without being reaped so its group id stays reserved, the group is in the
//! table a forwarded termination signal reaches, and dropping it before it
//! was reaped kills the group. A descendant holding stderr past a short grace
//! after the command exits gets its group killed so the capture can finish.
//! Stdout is only forwarded, never kept, so when a descendant holds it that
//! long the action stops listening, which also works for one outside the group.

use std::process::ExitStatus;
use std::time::Duration;

use anyhow::{Context, Result};
use struo_cas::{CacheProvider, Digest};
use struo_core::stream::{to_cache_with_observer, Destination};
use struo_core::{ActionOutputObserver, ActionOutputStream, ActionProcessGroup};
use tokio::io::AsyncReadExt as _;
use tokio::process::{ChildStderr, ChildStdout, Command};

/// How long a descendant may keep an output pipe open after the command exits.
const PIPE_GRACE: Duration = Duration::from_secs(2);

/// A spawned command leading its own supervised process group.
pub(super) struct ProcessGroup {
    group: ActionProcessGroup,
}

impl ProcessGroup {
    pub(super) fn spawn(command: &mut Command, context: &'static str) -> Result<Self> {
        let group = ActionProcessGroup::spawn(command).context(context)?;
        Ok(Self { group })
    }

    pub(super) fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.group.take_stdout()
    }

    pub(super) fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.group.take_stderr()
    }

    /// Wait for the command, forwarding what it prints to `observer` and
    /// capturing its stderr into the cache, killing the group if a descendant
    /// holds stderr open past the grace period.
    pub(super) async fn wait(
        mut self,
        stdout: Option<ChildStdout>,
        stderr: Option<ChildStderr>,
        cache: &CacheProvider,
        observer: Option<&dyn ActionOutputObserver>,
    ) -> Result<(ExitStatus, Option<Digest>)> {
        let forward = async {
            match (stdout, observer) {
                (Some(pipe), Some(observer)) => forward_stdout(pipe, observer).await,
                _ => Ok(()),
            }
        };
        let drain = async {
            match stderr {
                Some(pipe) => {
                    to_cache_with_observer(pipe, Destination::Stderr, cache, false, observer, None)
                        .await
                        .map(Some)
                }
                None => Ok(None),
            }
        };
        let mut forward = std::pin::pin!(forward);
        let mut drain = std::pin::pin!(drain);
        let mut forwarded = false;
        let mut drained = None;
        loop {
            tokio::select! {
                result = &mut forward, if !forwarded => {
                    result?;
                    forwarded = true;
                }
                result = &mut drain, if drained.is_none() => {
                    drained = Some(result?);
                }
                exited = self.group.exited() => {
                    exited.context("waiting for declared action")?;
                    break;
                }
            }
        }
        let (rest_forwarded, rest_drained) = tokio::join!(
            async {
                if forwarded {
                    return Ok(());
                }
                tokio::time::timeout(PIPE_GRACE, &mut forward)
                    .await
                    .unwrap_or(Ok(()))
            },
            async {
                match drained {
                    Some(stderr) => Ok(Some(stderr)),
                    None => tokio::time::timeout(PIPE_GRACE, &mut drain)
                        .await
                        .ok()
                        .transpose(),
                }
            },
        );
        rest_forwarded?;
        let stderr = if let Some(stderr) = rest_drained? {
            stderr
        } else {
            tracing::debug!(
                "a process the declared action started kept stderr open; killing its group"
            );
            self.group.kill_group();
            drain.await?
        };
        let status = self.group.reap().await.context("reaping declared action")?;
        Ok((status, stderr))
    }
}

async fn forward_stdout(mut pipe: ChildStdout, observer: &dyn ActionOutputObserver) -> Result<()> {
    let mut buffer = vec![0; 4 * 1024];
    loop {
        let read = pipe
            .read(&mut buffer)
            .await
            .context("reading declared action stdout")?;
        if read == 0 {
            return Ok(());
        }
        observer.observe(ActionOutputStream::Stdout, &buffer[..read]);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn command(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(script)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());
        command
    }

    #[tokio::test]
    async fn a_descendant_holding_stderr_does_not_hang_the_action() {
        let workspace = tempfile::tempdir().unwrap();
        let cache = CacheProvider::Local(struo_cas::Cas::open(workspace.path().join("cas")));
        let mut group = ProcessGroup::spawn(
            &mut command("printf started >&2; sleep 30 & exit 3"),
            "spawning test",
        )
        .unwrap();
        let stderr = group.take_stderr();
        let started = std::time::Instant::now();

        let (status, stderr) = group.wait(None, stderr, &cache, None).await.unwrap();

        assert_eq!(status.code(), Some(3));
        assert!(started.elapsed() < Duration::from_secs(20));
        let stderr = cache.get_blob(&stderr.unwrap()).await.unwrap();
        assert_eq!(stderr, b"started");
    }

    #[tokio::test]
    async fn a_descendant_holding_stdout_does_not_hang_the_action() {
        struct Printed(std::sync::Mutex<Vec<u8>>);
        impl ActionOutputObserver for Printed {
            fn observe(&self, _stream: ActionOutputStream, bytes: &[u8]) {
                self.0.lock().unwrap().extend_from_slice(bytes);
            }
        }
        let workspace = tempfile::tempdir().unwrap();
        let cache = CacheProvider::Local(struo_cas::Cas::open(workspace.path().join("cas")));
        let mut command = command("printf started; sleep 30 2>/dev/null &");
        command.stdout(std::process::Stdio::piped());
        let mut group = ProcessGroup::spawn(&mut command, "spawning test").unwrap();
        let (stdout, stderr) = (group.take_stdout(), group.take_stderr());
        let printed = Printed(std::sync::Mutex::default());
        let started = std::time::Instant::now();

        let (status, _) = group
            .wait(stdout, stderr, &cache, Some(&printed))
            .await
            .unwrap();

        assert!(status.success());
        assert!(started.elapsed() < Duration::from_secs(20));
        assert_eq!(*printed.0.lock().unwrap(), b"started");
    }

    #[tokio::test]
    async fn dropping_an_unfinished_group_kills_its_descendants() {
        let workspace = tempfile::tempdir().unwrap();
        let marker = workspace.path().join("survived");
        let mut command = command(&format!("(sleep 1; touch {}) & wait", marker.display()));
        command.stderr(std::process::Stdio::null());
        let group = ProcessGroup::spawn(&mut command, "spawning test").unwrap();

        drop(group);
        tokio::time::sleep(Duration::from_millis(1500)).await;

        assert!(!marker.exists());
    }
}
