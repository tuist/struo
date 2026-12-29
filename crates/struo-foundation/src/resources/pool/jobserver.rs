#![allow(unsafe_code)]

use std::fmt;

/// Upper bound on tokens written into the jobserver FIFO so the pipe buffer
/// (16 KiB on macOS, 64 KiB on Linux) never fills on synthetic high-slot pools.
#[cfg(unix)]
const MAX_JOBSERVER_TOKENS: usize = 4096;

#[derive(Default)]
pub(super) enum JobserverSlot {
    #[default]
    Uninitialized,
    Disabled,
    Active(Jobserver),
}

impl fmt::Debug for JobserverSlot {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Uninitialized => formatter.write_str("Uninitialized"),
            Self::Disabled => formatter.write_str("Disabled"),
            Self::Active(jobserver) => formatter
                .debug_tuple("Active")
                .field(&jobserver.fifo_path())
                .finish(),
        }
    }
}

/// What one child process needs to join the jobserver: the `MAKEFLAGS`
/// fragment and, where children receive the jobserver as inherited
/// descriptors, the descriptor to inherit. The descriptor is close-on-exec
/// here and must stay open until the child is spawned.
pub struct JobserverClient {
    pub makeflags: String,
    #[cfg(unix)]
    pub descriptor: std::fs::File,
}

#[cfg(unix)]
impl JobserverClient {
    pub fn raw_fd(&self) -> std::os::fd::RawFd {
        use std::os::fd::AsRawFd;
        self.descriptor.as_raw_fd()
    }

    /// Keep the descriptor open across `exec` in the forked child only.
    /// macOS always spawns through `posix_spawn`, which inherits it instead.
    #[cfg(not(target_os = "macos"))]
    pub fn inherit_on_exec(&self, command: &mut tokio::process::Command) {
        let fd = self.raw_fd();
        // SAFETY: fcntl is async-signal-safe, and the caller keeps `self`
        // alive until the spawn returns.
        unsafe {
            command.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
}

impl JobserverSlot {
    pub(super) fn client(
        &mut self,
        capacity: usize,
        used_cpu_slots: usize,
    ) -> Option<JobserverClient> {
        if matches!(self, Self::Uninitialized) {
            *self = match Jobserver::create(capacity, used_cpu_slots) {
                Some(jobserver) => Self::Active(jobserver),
                None => Self::Disabled,
            };
        }
        match self {
            Self::Active(jobserver) => {
                jobserver.sync(used_cpu_slots);
                jobserver.client()
            }
            Self::Uninitialized | Self::Disabled => None,
        }
    }

    pub(super) fn sync(&mut self, used_cpu_slots: usize) {
        if let Self::Active(jobserver) = self {
            jobserver.sync(used_cpu_slots);
        }
    }

    /// Reclaim idle tokens from the FIFO up to `target_drained` so waiting CPU
    /// requests can be admitted without oversubscribing borrowed tokens.
    /// Returns how many CPU slots are currently unavailable because children
    /// hold borrowed tokens, or `0` when all `target_drained` slots are owned
    /// by the pool (or the jobserver is not active).
    pub(super) fn reclaim_for(&mut self, target_drained: usize) -> usize {
        match self {
            Self::Active(jobserver) => jobserver.reclaim_for(target_drained),
            Self::Uninitialized | Self::Disabled => 0,
        }
    }

    pub(super) fn has_borrowed(&self) -> bool {
        match self {
            Self::Active(jobserver) => jobserver.has_borrowed(),
            Self::Uninitialized | Self::Disabled => false,
        }
    }

    #[cfg(unix)]
    pub(super) fn reclaim_fd(&self) -> Option<std::os::fd::OwnedFd> {
        match self {
            Self::Active(jobserver) => jobserver.reclaim_fd(),
            Self::Uninitialized | Self::Disabled => None,
        }
    }
}

/// POSIX named-FIFO jobserver synchronized with a [`super::ResourcePool`].
///
/// The pool maintains `capacity` total CPU tokens: each admitted action holds
/// its implicit token, and any unused capacity (`capacity - used_cpu_slots`)
/// sits in the FIFO so cooperating tools (`rustc`, `make`, `cc`, etc.) can fan
/// out across idle cores without oversubscribing when the scheduler already
/// saturates the machine.
///
/// GNU Make before 4.4 rejects the `fifo:` auth form and stops with
/// "invalid --jobserver-auth string". Apple's GNU Make 3.81 ignores
/// `--jobserver-auth` but stops on the `--jobserver-fds=fifo:PATH` that
/// Cargo's jobserver client forwards to build scripts. Children therefore
/// inherit the FIFO as a descriptor pair, which every GNU Make and the Rust
/// `jobserver` client accept.
#[cfg(unix)]
pub(super) struct Jobserver {
    _dir: tempfile::TempDir,
    fifo_path: String,
    file: std::fs::File,
    /// Blocking descriptor shared with children, separate from `file` so a
    /// child changing its flags cannot affect the pool's own reads.
    client: std::fs::File,
    capacity: usize,
    drained: usize,
}

#[cfg(unix)]
impl Jobserver {
    pub(super) fn create(capacity: usize, initial_used: usize) -> Option<Self> {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let capacity = capacity.clamp(1, MAX_JOBSERVER_TOKENS);
        let dir = tempfile::Builder::new()
            .prefix("struo-js-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .ok()?;
        let fifo_path = dir.path().join("fifo");
        let path_str = fifo_path.to_str()?;
        // POSIX MAKEFLAGS delimits flags by ASCII whitespace; skip rather than
        // emit an unparseable path when TMPDIR contains spaces.
        if path_str.chars().any(char::is_whitespace) {
            return None;
        }
        let c_path = CString::new(fifo_path.as_os_str().as_bytes()).ok()?;
        // SAFETY: `c_path` is a NUL-terminated path inside our private tempdir.
        if unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) } != 0 {
            return None;
        }
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&fifo_path)
            .ok()?;
        let client = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&fifo_path)
            .ok()?;
        let initial_drained = initial_used.min(capacity);
        let initial_tokens = capacity - initial_drained;
        let written = write_tokens(&mut file, initial_tokens);
        if written != initial_tokens {
            return None;
        }
        Some(Self {
            _dir: dir,
            fifo_path: path_str.to_owned(),
            file,
            client,
            capacity,
            drained: initial_drained,
        })
    }

    pub(super) fn fifo_path(&self) -> &str {
        &self.fifo_path
    }

    fn client(&self) -> Option<JobserverClient> {
        use std::os::fd::AsRawFd;

        let descriptor = self.client.try_clone().ok()?;
        let fd = descriptor.as_raw_fd();
        Some(JobserverClient {
            makeflags: format!("--jobserver-fds={fd},{fd} --jobserver-auth={fd},{fd}"),
            descriptor,
        })
    }

    pub(super) fn sync(&mut self, used_cpu_slots: usize) {
        let target = used_cpu_slots.min(self.capacity);
        if target == 0 {
            // No local actions remain active, so any tokens still missing from
            // the FIFO were leaked by a killed child process. Reset the pipe to
            // full capacity to recover them cleanly.
            let _ = read_tokens(&mut self.file, self.capacity);
            let written = write_tokens(&mut self.file, self.capacity);
            self.drained = self.capacity.saturating_sub(written);
            return;
        }
        if self.drained < target {
            self.drained += read_tokens(&mut self.file, target - self.drained);
        } else if self.drained > target {
            self.drained -= write_tokens(&mut self.file, self.drained - target);
        }
    }

    pub(super) fn reclaim_for(&mut self, target_drained: usize) -> usize {
        let target = target_drained.min(self.capacity);
        if self.drained < target {
            self.drained += read_tokens(&mut self.file, target - self.drained);
        }
        if self.drained < target {
            // The FIFO drained to WouldBlock before reaching `target`, so every
            // remaining token (`capacity - drained`) is currently held by
            // children.
            self.capacity.saturating_sub(self.drained)
        } else {
            0
        }
    }

    pub(super) fn has_borrowed(&self) -> bool {
        self.drained < self.capacity
    }

    pub(super) fn reclaim_fd(&self) -> Option<std::os::fd::OwnedFd> {
        self.file.try_clone().ok().map(std::os::fd::OwnedFd::from)
    }
}

#[cfg(unix)]
fn write_tokens(file: &mut std::fs::File, mut count: usize) -> usize {
    use std::io::{ErrorKind, Write};

    const CHUNK: [u8; 256] = [b'+'; 256];
    let mut written = 0;
    while count > 0 {
        let step = count.min(CHUNK.len());
        match file.write(&CHUNK[..step]) {
            Ok(0) => break,
            Ok(n) => {
                written += n;
                count -= n;
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    written
}

#[cfg(unix)]
fn read_tokens(file: &mut std::fs::File, mut count: usize) -> usize {
    use std::io::{ErrorKind, Read};

    let mut buf = [0u8; 256];
    let mut total = 0;
    while count > 0 {
        let step = count.min(buf.len());
        match file.read(&mut buf[..step]) {
            Ok(0) => break,
            Ok(n) => {
                total += n;
                count -= n;
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    total
}

#[cfg(not(unix))]
pub(super) struct Jobserver;

#[cfg(not(unix))]
impl Jobserver {
    pub(super) fn create(_capacity: usize, _initial_used: usize) -> Option<Self> {
        None
    }

    pub(super) fn fifo_path(&self) -> &str {
        ""
    }

    fn client(&self) -> Option<JobserverClient> {
        None
    }

    pub(super) fn sync(&mut self, _used_cpu_slots: usize) {}

    pub(super) fn reclaim_for(&mut self, _target_drained: usize) -> usize {
        0
    }

    pub(super) fn has_borrowed(&self) -> bool {
        false
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs::OpenOptions;
    use std::io::{Read, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::Arc;

    use super::*;
    use crate::{ResourceLimits, ResourcePool, ResourceRequest};

    fn open_client(path: &str) -> std::fs::File {
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path)
            .expect("client opens jobserver fifo")
    }

    fn drain_all(file: &mut std::fs::File) -> usize {
        let mut buf = [0u8; 64];
        let mut count = 0;
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => count += n,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) => panic!("unexpected read error: {error}"),
            }
        }
        count
    }

    #[test]
    fn tokens_track_used_slots_and_rebalance_borrowed_tokens() {
        let mut js = Jobserver::create(4, 1).expect("jobserver created");
        let mut client = open_client(js.fifo_path());

        // 1 slot used -> 3 tokens available for children to borrow.
        assert_eq!(drain_all(&mut client), 3);

        // Scheduler admits 3 more actions while the child still holds those 3 tokens.
        js.sync(4);
        assert_eq!(js.drained, 1);

        // Child finishes and returns its 3 borrowed tokens; sync reclaims all 3.
        client.write_all(b"+++").unwrap();
        js.sync(4);
        assert_eq!(js.drained, 4);
        assert_eq!(drain_all(&mut client), 0);

        // All actions finish -> all 4 tokens return to the FIFO.
        js.sync(0);
        assert_eq!(js.drained, 0);
        assert_eq!(drain_all(&mut client), 4);
    }

    #[tokio::test]
    async fn pool_keeps_fifo_tokens_aligned_with_active_cpu_permits() {
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(3, 0)));
        let p1 = pool.acquire(ResourceRequest::default()).await;
        assert!(p1.jobserver_client().is_some());
        let fifo = match &pool.lock_state().jobserver {
            JobserverSlot::Active(jobserver) => jobserver.fifo_path().to_owned(),
            _ => panic!("jobserver starts with the first cpu permit"),
        };
        let mut client = open_client(&fifo);

        // 1 of 3 slots active -> 2 tokens available.
        assert_eq!(drain_all(&mut client), 2);
        client.write_all(b"++").unwrap();

        // Admit remaining 2 slots -> 0 tokens left in FIFO.
        let p2 = pool.acquire(ResourceRequest::default()).await;
        let p3 = pool.acquire(ResourceRequest::default()).await;
        assert_eq!(drain_all(&mut client), 0);

        // Drop 2 permits -> 2 tokens return to FIFO.
        drop(p2);
        drop(p3);
        assert_eq!(drain_all(&mut client), 2);
        client.write_all(b"++").unwrap();

        drop(p1);
        assert_eq!(drain_all(&mut client), 3);
    }

    #[tokio::test]
    async fn waiters_pause_while_children_borrow_jobserver_tokens_and_resume_on_return() {
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(3, 0)));
        let p1 = pool.acquire(ResourceRequest::default()).await;
        assert!(p1.jobserver_client().is_some());
        let fifo = match &pool.lock_state().jobserver {
            JobserverSlot::Active(jobserver) => jobserver.fifo_path().to_owned(),
            _ => panic!("jobserver starts with the first cpu permit"),
        };
        let mut client = open_client(&fifo);

        // Child borrows both spare tokens (1 implicit + 2 borrowed = 3/3 CPUs busy).
        assert_eq!(drain_all(&mut client), 2);

        let pool_waiter = Arc::clone(&pool);
        let waiter =
            tokio::spawn(async move { pool_waiter.acquire(ResourceRequest::default()).await });
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(
            !waiter.is_finished(),
            "waiter must not oversubscribe while children hold borrowed jobserver tokens"
        );

        // Child finishes one sub-job and returns 1 token -> waiter wakes immediately.
        client.write_all(b"+").unwrap();
        let p2 = tokio::time::timeout(std::time::Duration::from_secs(2), waiter)
            .await
            .expect("waiter resumed once token returned")
            .expect("waiter task succeeded");
        assert_eq!(pool.used().0, 2);

        // Remaining borrowed token still blocks a 3rd permit until returned.
        let pool_waiter3 = Arc::clone(&pool);
        let waiter3 =
            tokio::spawn(async move { pool_waiter3.acquire(ResourceRequest::default()).await });
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(!waiter3.is_finished());

        client.write_all(b"+").unwrap();
        let p3 = tokio::time::timeout(std::time::Duration::from_secs(2), waiter3)
            .await
            .expect("third waiter resumed once second token returned")
            .expect("third waiter task succeeded");
        assert_eq!(pool.used().0, 3);

        drop(p3);
        drop(p2);
        drop(p1);
        assert_eq!(drain_all(&mut client), 3);
    }

    #[tokio::test]
    async fn multi_slot_permit_drains_jobserver_without_attaching_zero_token_client() {
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(4, 0)));
        let p1 = pool.acquire(ResourceRequest::default()).await;
        assert!(p1.jobserver_client().is_some());
        let fifo = match &pool.lock_state().jobserver {
            JobserverSlot::Active(jobserver) => jobserver.fifo_path().to_owned(),
            _ => panic!("jobserver active"),
        };
        let mut client = open_client(&fifo);
        drop(p1);
        assert_eq!(drain_all(&mut client), 4);
        client.write_all(b"++++").unwrap();

        let big = pool.acquire(ResourceRequest::new(4, 0)).await;
        assert!(
            big.jobserver_client().is_none(),
            "multi-slot permit already reserves dedicated CPUs and must not inherit a 0-token shared jobserver"
        );
        assert_eq!(drain_all(&mut client), 0);
        drop(big);
        assert_eq!(drain_all(&mut client), 4);
    }

    #[tokio::test]
    async fn multi_slot_waiter_holds_reclaimed_tokens_without_returning_them_to_fifo() {
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(4, 0)));
        let p1 = pool.acquire(ResourceRequest::default()).await;
        assert!(p1.jobserver_client().is_some());
        let fifo = match &pool.lock_state().jobserver {
            JobserverSlot::Active(jobserver) => jobserver.fifo_path().to_owned(),
            _ => panic!("jobserver active"),
        };
        let mut client = open_client(&fifo);

        // Child borrows 2 of 3 spare tokens (leaving 1 idle in FIFO).
        assert_eq!(drain_all(&mut client), 3);
        client.write_all(b"+").unwrap();

        // Waiter needs 2 CPU slots: the pool reclaims the 1 idle token and holds
        // it (FIFO empty, no busy loop) until the child returns one more token.
        let pool_waiter = Arc::clone(&pool);
        let waiter =
            tokio::spawn(async move { pool_waiter.acquire(ResourceRequest::new(2, 0)).await });
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(!waiter.is_finished());
        assert_eq!(
            drain_all(&mut client),
            0,
            "reclaimed token must stay reserved for the multi-slot waiter instead of bouncing back to FIFO"
        );

        client.write_all(b"+").unwrap();
        let p2 = tokio::time::timeout(std::time::Duration::from_secs(2), waiter)
            .await
            .expect("multi-slot waiter resumed once second token returned")
            .expect("waiter task succeeded");
        assert_eq!(pool.used().0, 3);

        client.write_all(b"+").unwrap();
        drop(p2);
        drop(p1);
        assert_eq!(drain_all(&mut client), 4);
    }

    #[tokio::test]
    async fn memory_blocked_waiter_does_not_arm_jobserver_reclaimer() {
        let pool = Arc::new(ResourcePool::new(ResourceLimits::new(3, 100)));
        let p1 = pool.acquire(ResourceRequest::new(1, 60)).await;
        assert!(p1.jobserver_client().is_some());
        let fifo = match &pool.lock_state().jobserver {
            JobserverSlot::Active(jobserver) => jobserver.fifo_path().to_owned(),
            _ => panic!("jobserver active"),
        };
        let mut client = open_client(&fifo);
        assert_eq!(drain_all(&mut client), 2);

        // Waiter needs 60 memory (blocked on memory, not CPU).
        let pool_waiter = Arc::clone(&pool);
        let waiter =
            tokio::spawn(async move { pool_waiter.acquire(ResourceRequest::new(1, 60)).await });
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(!waiter.is_finished());
        assert!(
            !pool.lock_state().reclaimer_armed,
            "memory-blocked waiter should not arm jobserver reclaimer"
        );

        client.write_all(b"++").unwrap();
        drop(p1);
        let p2 = tokio::time::timeout(std::time::Duration::from_secs(2), waiter)
            .await
            .expect("waiter resumed once memory freed")
            .expect("waiter task succeeded");
        drop(p2);
        assert_eq!(drain_all(&mut client), 3);
    }
}
