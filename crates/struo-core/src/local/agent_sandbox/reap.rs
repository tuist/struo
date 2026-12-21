//! Ends every process a macOS step started. Seatbelt has no process
//! namespace, so a child that daemonizes outlives its step and is reparented
//! to launchd. Parentage can't find it, but its sandbox stays: each step's
//! profile allows one Mach service name no other sandbox allows, and a
//! process is the step's when it is sandboxed and allowed that name. A
//! sandbox that allows every name, such as `(allow default)`, would pass
//! that check too, so the process must also be denied a control name next
//! to the tag, which only the step's exact rule tells apart.

use std::ffi::{c_char, c_int, CString};
use std::io;
use std::time::{Duration, Instant};

const SANDBOX_FILTER_NONE: c_int = 0;
const SANDBOX_FILTER_GLOBAL_NAME: c_int = 2;
const SANDBOX_CHECK_NO_REPORT: c_int = 0x4000_0000;
const ZOMBIE: u32 = 5;
const GIVE_UP_AFTER: Duration = Duration::from_secs(5);

extern "C" {
    fn sandbox_check(pid: libc::pid_t, operation: *const c_char, filter: c_int, ...) -> c_int;
}

/// Stops, then kills, every live process in the step's sandbox, and repeats
/// until none is left. Fails naming the processes that outlive the wait.
pub(super) fn reap(tag: &str) -> io::Result<()> {
    let name = CString::new(tag)?;
    let control = CString::new(format!("{tag}.control"))?;
    let started = Instant::now();
    loop {
        let found = members(&name, &control)?;
        if found.is_empty() {
            return Ok(());
        }
        if started.elapsed() > GIVE_UP_AFTER {
            return Err(io::Error::other(format!(
                "processes {found:?} from the sandboxed step survived being killed"
            )));
        }
        // Stopping first keeps a member from forking between the scan and
        // the kill; a child forked before the stop is found next round.
        for &pid in &found {
            // SAFETY: kill has no memory preconditions.
            unsafe { libc::kill(pid, libc::SIGSTOP) };
        }
        for &pid in &found {
            // SAFETY: as above.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn members(name: &CString, control: &CString) -> io::Result<Vec<libc::pid_t>> {
    let own = std::process::id();
    let mut pids = vec![0 as libc::pid_t; 4096];
    loop {
        let bytes = c_int::try_from(pids.len() * std::mem::size_of::<libc::pid_t>())
            .map_err(|_| io::Error::other("too many processes to scan"))?;
        // SAFETY: the buffer holds `bytes` bytes of pid_t.
        let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        let count = usize::try_from(count).map_err(|_| io::Error::last_os_error())?;
        if count < pids.len() {
            pids.truncate(count);
            break;
        }
        pids.resize(pids.len() * 2, 0);
    }
    let lookup = CString::new("mach-lookup")?;
    let allows = |pid, service: &CString| {
        // SAFETY: both C strings outlive the call.
        unsafe {
            sandbox_check(
                pid,
                lookup.as_ptr(),
                SANDBOX_FILTER_GLOBAL_NAME | SANDBOX_CHECK_NO_REPORT,
                service.as_ptr(),
            ) == 0
        }
    };
    Ok(pids
        .into_iter()
        .filter(|&pid| pid > 0 && u32::try_from(pid).ok() != Some(own))
        .filter(|&pid| live(pid))
        // SAFETY: a null operation with no filter asks only whether `pid`
        // is sandboxed.
        .filter(|&pid| unsafe { sandbox_check(pid, std::ptr::null(), SANDBOX_FILTER_NONE) } == 1)
        .filter(|&pid| allows(pid, name) && !allows(pid, control))
        .collect())
}

/// Whether `pid` exists and isn't a zombie, which can't be killed again and
/// leaves once its parent reaps it.
fn live(pid: libc::pid_t) -> bool {
    // SAFETY: proc_bsdinfo is plain data, and the call writes at most its size.
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).unwrap_or(0);
        libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) == size
            && info.pbi_status != ZOMBIE
    }
}
