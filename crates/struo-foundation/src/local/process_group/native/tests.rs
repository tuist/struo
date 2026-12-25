#[cfg(target_os = "linux")]
mod stress;

use std::os::unix::process::ExitStatusExt;
use std::process::Command;
use std::time::Duration;

use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncReadExt;

use super::super::registered;
use super::super::GroupChild;

#[allow(unsafe_code)]
fn available() -> bool {
    #[cfg(target_os = "macos")]
    {
        true
    }
    #[cfg(target_os = "linux")]
    {
        // SAFETY: glibc returns a process-lifetime, NUL-terminated version string.
        let version = unsafe { std::ffi::CStr::from_ptr(libc::gnu_get_libc_version()) };
        let mut components = version.to_str().unwrap().split('.');
        let major: u32 = components.next().unwrap().parse().unwrap();
        let minor: u32 = components.next().unwrap().parse().unwrap();
        (major, minor) >= (2, 29)
    }
}

#[tokio::test]
async fn optional_chdir_support_selects_native_or_fallback() {
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "printf '%s:%s' \"$PWD\" \"$CHECK\"; exit 17"])
        .env_clear()
        .env("CHECK", "isolated")
        .current_dir("/tmp");
    let native = GroupChild::spawn_native(&command, None, None).unwrap();
    assert_eq!(native.is_some(), available());
    let mut child = if let Some(child) = native {
        child
    } else {
        command.stdout(std::process::Stdio::piped());
        GroupChild::spawn(&mut command.into()).unwrap()
    };
    let mut stdout = String::new();
    child
        .take_stdout()
        .unwrap()
        .read_to_string(&mut stdout)
        .await
        .unwrap();
    assert_eq!(child.reap().await.unwrap().code(), Some(17));
    assert_eq!(
        stdout,
        format!(
            "{}:isolated",
            std::fs::canonicalize("/tmp").unwrap().display()
        )
    );
}

/// `posix_spawn` would start it from the calling thread, whose exit kills it.
#[cfg(target_os = "linux")]
#[test]
fn a_command_that_dies_with_its_parent_is_left_to_the_fallback() {
    let mut command = Command::new("/usr/bin/bwrap");
    command.arg("--die-with-parent").current_dir("/");
    assert!(GroupChild::spawn_native(&command, None, None)
        .unwrap()
        .is_none());
}

fn spawn(script: &str) -> GroupChild {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]).env_clear().current_dir("/");
    GroupChild::spawn_native(&command, None, None)
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn termination_and_pipe_signals_are_not_left_blocked_or_ignored() {
    if !available() {
        return;
    }
    for (name, signal) in [
        ("TERM", libc::SIGTERM),
        ("INT", libc::SIGINT),
        ("PIPE", libc::SIGPIPE),
    ] {
        let mut child = spawn(&format!("kill -{name} $$; sleep 30"));
        let status = tokio::time::timeout(Duration::from_secs(3), child.reap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(status.signal(), Some(signal));
        assert_eq!(child.reap().await.unwrap(), status);
    }
}

#[test]
fn cancelling_reap_then_dropping_after_runtime_shutdown_reaps_the_leader() {
    if !available() {
        return;
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (child, leader, descendant) = runtime.block_on(async {
        let mut child = spawn("sleep 30 & echo $$; echo $!; wait");
        let mut lines = tokio::io::BufReader::new(child.take_stdout().unwrap()).lines();
        let leader = lines.next_line().await.unwrap().unwrap();
        let descendant = lines.next_line().await.unwrap().unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(50), child.reap())
                .await
                .is_err()
        );
        assert!(registered(leader.parse().unwrap()));
        (child, leader, descendant)
    });
    drop(runtime);
    drop(child);
    assert!(!registered(leader.parse().unwrap()));
    for _ in 0..100 {
        let reaped = super::super::sys::has_exited(leader.parse().unwrap())
            .is_err_and(|error| error.raw_os_error() == Some(libc::ECHILD));
        let stat = Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", &descendant])
            .output()
            .unwrap();
        assert!(stat.stderr.is_empty(), "ps diagnostic: {stat:?}");
        assert!(
            stat.status.success() || (stat.status.code() == Some(1) && stat.stdout.is_empty()),
            "ps failed: {stat:?}"
        );
        let stat = String::from_utf8_lossy(&stat.stdout);
        let descendant_dead = stat.trim().is_empty() || stat.trim().starts_with('Z');
        if reaped && descendant_dead {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("cancelled leader was not reaped or its descendant survived");
}

#[test]
#[allow(unsafe_code)]
fn the_child_preserves_the_original_nonempty_signal_mask() {
    if !available() {
        return;
    }
    std::thread::spawn(|| {
        // SAFETY: the mask is changed only on this disposable test thread.
        unsafe {
            let mut mask = std::mem::zeroed();
            libc::sigemptyset(&raw mut mask);
            libc::sigaddset(&raw mut mask, libc::SIGUSR1);
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_BLOCK, &raw const mask, std::ptr::null_mut()),
                0
            );
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut child = spawn("kill -USR1 $$; printf survived; kill -TERM $$; sleep 30");
            let mut stdout = String::new();
            tokio::time::timeout(
                Duration::from_secs(3),
                child.take_stdout().unwrap().read_to_string(&mut stdout),
            )
            .await
            .unwrap()
            .unwrap();
            let status = tokio::time::timeout(Duration::from_secs(3), child.reap())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(stdout, "survived");
            assert_eq!(status.signal(), Some(libc::SIGTERM));
        });
    })
    .join()
    .unwrap();
}
