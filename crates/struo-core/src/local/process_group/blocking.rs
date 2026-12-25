use std::io;
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

/// Run a synchronous command with an execution deadline. Standard streams must
/// already be redirected to files or inherited, not undrained pipes.
/// Remaining members of its Unix process group are killed before returning.
/// Processes that leave that group are not contained; outside Unix only the
/// direct child is supervised.
pub fn wait_bounded_command(command: &mut Command, timeout: Duration) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    let mut child = BlockingChild::spawn(command)?;
    #[cfg(target_os = "linux")]
    let mut pidfd = rustix::process::pidfd_open(
        rustix::process::Pid::from_child(&child.child),
        rustix::process::PidfdFlags::empty(),
    )
    .ok();
    #[cfg(target_os = "macos")]
    let mut notifications = super::sys::ChildExitNotifications::new().ok();
    loop {
        if let Some(status) = child.exited()? {
            return Ok(status);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "host command timed out",
            ));
        }
        #[cfg(target_os = "linux")]
        if let (Some(fd), Ok(timeout)) = (&pidfd, rustix::event::Timespec::try_from(remaining)) {
            use rustix::event::{poll, PollFd, PollFlags};

            // Readiness does not reap the leader. `exited` still kills and
            // unregisters its group before giving up the reserved PID.
            // A tracer can delay `waitid` after the fd becomes readable.
            if !matches!(
                poll(&mut [PollFd::new(fd, PollFlags::IN)], Some(&timeout)),
                Ok(0) | Err(rustix::io::Errno::INTR)
            ) {
                pidfd = None;
            }
            continue;
        }
        #[cfg(target_os = "macos")]
        if let Some(queue) = &notifications {
            // SIGCHLD may be for another child. Recheck our leader and the
            // original deadline after every wakeup.
            match queue.wait(remaining) {
                Ok(()) | Err(rustix::io::Errno::INTR) => {}
                Err(_) => notifications = None,
            }
            continue;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}

pub(crate) struct BlockingChild {
    child: Child,
    #[cfg(unix)]
    group: Option<super::registry::Registration>,
    #[cfg(unix)]
    reaped: bool,
}

impl BlockingChild {
    pub(crate) fn spawn(command: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;

            let held = super::sys::TerminationSignalsHeld::new()?;
            let mut group = super::registry::Registration::reserve()?;
            command.process_group(0);
            held.restore_in_std_child(command);
            let child = command.spawn()?;
            group.assign(Some(child.id()))?;
            drop(held);
            Ok(Self {
                child,
                group: Some(group),
                reaped: false,
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {
                child: command.spawn()?,
            })
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn take_pipes(&mut self) -> (std::process::ChildStdout, std::process::ChildStdin) {
        (
            self.child.stdout.take().expect("worker stdout is piped"),
            self.child.stdin.take().expect("worker stdin is piped"),
        )
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn stop_and_wait(&mut self) -> io::Result<()> {
        self.reap().map(|_| ())
    }

    #[cfg(unix)]
    fn reap(&mut self) -> io::Result<ExitStatus> {
        if self.group.is_some() {
            self.kill();
            self.group = None;
        }
        let status = self.child.wait()?;
        self.reaped = true;
        Ok(status)
    }

    fn exited(&mut self) -> io::Result<Option<ExitStatus>> {
        #[cfg(unix)]
        {
            let pid = libc::pid_t::try_from(self.child.id()).expect("child pids fit pid_t");
            if super::sys::has_exited(pid)? {
                return self.reap().map(Some);
            }
            Ok(None)
        }
        #[cfg(not(unix))]
        {
            self.child.try_wait()
        }
    }

    fn kill(&mut self) {
        #[cfg(unix)]
        if let Some(group) = &self.group {
            group.kill();
        }
        let _ = self.child.kill();
    }
}

impl Drop for BlockingChild {
    fn drop(&mut self) {
        #[cfg(unix)]
        if !self.reaped {
            let _ = self.reap();
        }
        #[cfg(not(unix))]
        {
            self.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt as _;

    #[test]
    fn preserves_nonzero_exit_status_and_reaps_the_leader() {
        let output = tempfile::NamedTempFile::new().unwrap();
        let stderr = tempfile::NamedTempFile::new().unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "echo $$; printf diagnostic >&2; exit 7"])
            .stdout(output.reopen().unwrap())
            .stderr(stderr.reopen().unwrap());
        let status = wait_bounded_command(&mut command, Duration::from_secs(2)).unwrap();
        assert_eq!(status.code(), Some(7));
        assert_eq!(std::fs::read(stderr.path()).unwrap(), b"diagnostic");
        let pid = std::fs::read_to_string(output.path()).unwrap();
        let pid = pid.trim().parse().unwrap();
        let error = super::super::sys::has_exited(pid).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
    }

    #[test]
    fn preserves_the_childs_termination_signal() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "kill -TERM $$"]);
        let status = wait_bounded_command(&mut command, Duration::from_secs(2)).unwrap();
        assert_eq!(status.signal(), Some(libc::SIGTERM));
    }

    #[test]
    fn a_live_command_cannot_outlast_its_deadline() {
        let output = tempfile::NamedTempFile::new().unwrap();
        let mut command = command_with_background(&output);
        let started = Instant::now();
        let error = wait_bounded_command(&mut command, Duration::from_secs(1)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        // Well before the 30 s sleep ends, with room for a busy machine.
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_group_stopped(&output);
    }

    #[test]
    fn cancellation_stops_a_blocking_command_and_its_group() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "local::process_group::blocking::tests::blocking_cancellation_helper",
                "--ignored",
                "--nocapture",
            ])
            .env("STRUO_TEST_CANCEL_BLOCKING_GROUP", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    #[ignore = "run in a subprocess so process-wide cancellation cannot affect other tests"]
    fn blocking_cancellation_helper() {
        if std::env::var_os("STRUO_TEST_CANCEL_BLOCKING_GROUP").is_none() {
            return;
        }
        let output = tempfile::NamedTempFile::new().unwrap();
        let path = output.path().to_path_buf();
        let cancel = std::thread::spawn(move || {
            for _ in 0..100 {
                if std::fs::metadata(&path).unwrap().len() > 0 {
                    super::super::registry::terminate_all(libc::SIGKILL);
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the command never started");
        });
        let mut command = command_with_background(&output);
        let started = Instant::now();
        let status = wait_bounded_command(&mut command, Duration::from_secs(30)).unwrap();
        cancel.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        assert_group_stopped(&output);
    }

    fn command_with_background(output: &tempfile::NamedTempFile) -> Command {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "sleep 30 & echo $$ $!; wait"])
            .stdout(output.reopen().unwrap());
        command
    }

    fn assert_group_stopped(output: &tempfile::NamedTempFile) {
        let pids = std::fs::read_to_string(output.path()).unwrap();
        let (leader, background) = pids.trim().split_once(' ').unwrap();
        let error = super::super::sys::has_exited(leader.parse().unwrap()).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
        for _ in 0..100 {
            let output = Command::new("ps")
                .args(["-o", "stat=", "-p", background])
                .output()
                .unwrap();
            let status = String::from_utf8_lossy(&output.stdout);
            if status.trim().is_empty() || status.trim().starts_with('Z') {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = Command::new("kill").args(["-9", background]).status();
        panic!("the descendant outlived its process group");
    }

    #[test]
    fn a_direct_child_that_changes_group_is_still_killed() {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args([
            "--exact",
            "local::process_group::blocking::tests::escaped_group_helper",
            "--nocapture",
        ]);
        command.env("STRUO_TEST_ESCAPE_GROUP", "1");
        let started = Instant::now();
        let error = wait_bounded_command(&mut command, Duration::from_millis(150)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    #[allow(unsafe_code)]
    fn escaped_group_helper() {
        if std::env::var_os("STRUO_TEST_ESCAPE_GROUP").is_none() {
            return;
        }
        // SAFETY: move only this test helper to its parent's existing group.
        assert_eq!(
            unsafe { libc::setpgid(0, libc::getpgid(libc::getppid())) },
            0
        );
        std::thread::sleep(Duration::from_secs(2));
    }
}
