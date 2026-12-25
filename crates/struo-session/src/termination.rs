//! Termination signals while a run streams to an event service.
//!
//! A supervisor such as a CI runner stops a job with SIGINT or SIGTERM and
//! escalates to SIGKILL after a grace period. Without a handler the process
//! dies on the first signal and the event service never learns the run
//! ended. [`SignalWatcher`] catches the first signal so the live reporter can
//! publish a cancelled completion, then [`terminate`] ends the process the
//! way the default disposition would have.
//!
//! The handler is installed once per process, and only for signals whose
//! inherited disposition is the default, so a signal the parent asked Struo to
//! ignore stays ignored. Outside a streaming run, and for any signal after the
//! first, the handler performs the default action itself, so those signals
//! behave exactly as if no handler were installed. A process that streams
//! several runs in sequence catches the first signal of each. The same signal
//! repeated within a quarter of a second counts as the same request, so a
//! terminal interrupt that reaches a whole process group and is also forwarded
//! by a parent `struo` does not cut the drain short.

/// A termination signal Struo reacts to while streaming.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Termination {
    Interrupt,
    Terminate,
}

impl Termination {
    pub fn name(self) -> &'static str {
        match self {
            Self::Interrupt => "SIGINT",
            Self::Terminate => "SIGTERM",
        }
    }

    pub fn exit_code(self) -> i32 {
        match self {
            Self::Interrupt => 130,
            Self::Terminate => 143,
        }
    }

    #[cfg(unix)]
    fn raw(self) -> libc::c_int {
        match self {
            Self::Interrupt => libc::SIGINT,
            Self::Terminate => libc::SIGTERM,
        }
    }
}

#[cfg(unix)]
pub use unix::{forward, Forwarding, SignalWatcher};

#[cfg(target_os = "linux")]
pub use unix::terminate_with_parent;

#[cfg(not(unix))]
pub use fallback::{forward, SignalWatcher};

/// End the process as `signal` would have: restore its default disposition and
/// deliver it to the process, so the parent observes a death by signal. Falls
/// back to the conventional `128 + n` exit status.
pub fn install_forwarding() {
    #[cfg(unix)]
    unix::installed();
}

pub fn terminate(signal: Termination) -> ! {
    #[cfg(unix)]
    {
        struo_core::signal_action_process_groups(libc::SIGKILL);
        unix::reraise(signal);
    }
    std::process::exit(signal.exit_code())
}

// Installing the signal handler and reading a signal's inherited disposition
// go through `sigaction`, which has no safe wrapper. Scoped here so the rest of the crate stays under the
// workspace-wide `unsafe_code = "deny"`.
#[cfg(unix)]
#[allow(unsafe_code)]
mod unix {
    use std::sync::atomic::{AtomicI32, AtomicU64, AtomicU8, Ordering};
    use std::sync::OnceLock;
    use std::time::Duration;

    use super::Termination;

    /// How often a watcher looks at the state the handler sets.
    const POLL_INTERVAL: Duration = Duration::from_millis(25);

    /// A repeat of the first signal this soon after it is the same request
    /// arriving twice, for example a terminal interrupt that reached the whole
    /// process group and was also forwarded by a parent `struo`. A different
    /// signal is never treated as a repeat.
    const REPEAT_WINDOW_NS: u64 = 250_000_000;

    /// Explicit mode of the process-wide termination signal handler.
    #[repr(u8)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum SignalState {
        /// No streaming run is watching: signals take their default action.
        Idle = 0,
        /// A streaming run is watching and has not been signalled yet.
        Watching = 1,
        /// The run caught its first SIGINT; later signals take the default action.
        CaughtInterrupt = 2,
        /// The run caught its first SIGTERM; later signals take the default action.
        CaughtTerminate = 3,
        /// A child runs this command on the process's behalf: every signal goes
        /// to it, and this process ends the way the child does.
        Forwarding = 4,
    }

    impl SignalState {
        const fn from_raw(raw: u8) -> Self {
            match raw {
                1 => Self::Watching,
                2 => Self::CaughtInterrupt,
                3 => Self::CaughtTerminate,
                4 => Self::Forwarding,
                _ => Self::Idle,
            }
        }

        const fn caught(self) -> Option<Termination> {
            match self {
                Self::CaughtInterrupt => Some(Termination::Interrupt),
                Self::CaughtTerminate => Some(Termination::Terminate),
                Self::Idle | Self::Watching | Self::Forwarding => None,
            }
        }

        const fn caught_for(raw: libc::c_int) -> Self {
            match raw {
                libc::SIGINT => Self::CaughtInterrupt,
                _ => Self::CaughtTerminate,
            }
        }
    }

    /// Action the signal handler or forwarding controller must perform after a
    /// state transition.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum SignalDecision {
        Ignore,
        DefaultAction,
        ForwardToChild {
            pid: libc::pid_t,
            signal: libc::c_int,
        },
        KillLauncherGroup {
            pid: libc::pid_t,
        },
    }

    /// Async-signal-safe state machine shared between the signal handler and
    /// [`SignalWatcher`] / [`Forwarding`].
    struct SignalMachine {
        /// Owns every delivery decision: either transitions `Watching` to a
        /// caught state, routes through `Forwarding`, or takes the default action.
        state: AtomicU8,
        /// When the run caught its first signal, in monotonic nanoseconds; zero
        /// until then.
        first_caught_ns: AtomicU64,
        /// Process to signal while forwarding: zero until the child reports it,
        /// then that PID, then negative once the child has exited.
        forward_pid: AtomicI32,
        /// Launcher that starts the child, killed by a second signal arriving
        /// before the child reports its PID.
        launcher_pid: AtomicI32,
        /// The first signal forwarded, or zero.
        forwarded: AtomicI32,
    }

    impl SignalMachine {
        const fn new() -> Self {
            Self {
                state: AtomicU8::new(SignalState::Idle as u8),
                first_caught_ns: AtomicU64::new(0),
                forward_pid: AtomicI32::new(0),
                launcher_pid: AtomicI32::new(0),
                forwarded: AtomicI32::new(0),
            }
        }

        fn begin_watching(&self) {
            self.first_caught_ns.store(0, Ordering::SeqCst);
            self.state
                .store(SignalState::Watching as u8, Ordering::SeqCst);
        }

        fn caught(&self) -> Option<Termination> {
            SignalState::from_raw(self.state.load(Ordering::SeqCst)).caught()
        }

        fn stop_watching(&self) -> Option<Termination> {
            SignalState::from_raw(self.state.swap(SignalState::Idle as u8, Ordering::SeqCst))
                .caught()
        }

        fn begin_forwarding(&self, launcher: libc::pid_t) {
            self.launcher_pid.store(launcher, Ordering::SeqCst);
            self.forward_pid.store(0, Ordering::SeqCst);
            self.forwarded.store(0, Ordering::SeqCst);
            self.first_caught_ns.store(0, Ordering::SeqCst);
            self.state
                .store(SignalState::Forwarding as u8, Ordering::SeqCst);
        }

        fn retarget_forwarding(&self, pid: libc::pid_t) -> Option<SignalDecision> {
            if pid <= 0 {
                return None;
            }
            self.forward_pid.store(pid, Ordering::SeqCst);
            // A signal that also reaches the handler after the store arrives
            // twice, which the child counts as one request.
            let pending = self.forwarded.load(Ordering::SeqCst);
            (pending != 0).then(|| SignalDecision::ForwardToChild {
                pid,
                signal: map_forwarded_signal(pending),
            })
        }

        fn finish_forwarding(&self) -> Option<libc::c_int> {
            self.forward_pid.store(-1, Ordering::SeqCst);
            let raw = self.forwarded.load(Ordering::SeqCst);
            (raw != 0).then_some(raw)
        }

        fn on_signal(&self, raw: libc::c_int, now_ns: u64) -> SignalDecision {
            if SignalState::from_raw(self.state.load(Ordering::SeqCst)) == SignalState::Forwarding {
                let first = self
                    .forwarded
                    .compare_exchange(0, raw, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok();
                if first {
                    self.first_caught_ns.store(now_ns.max(1), Ordering::SeqCst);
                }
                let pid = self.forward_pid.load(Ordering::SeqCst);
                let launcher = self.launcher_pid.load(Ordering::SeqCst);
                if pid > 0 {
                    return SignalDecision::ForwardToChild {
                        pid,
                        signal: map_forwarded_signal(raw),
                    };
                }
                if pid == 0
                    && !first
                    && !(raw == self.forwarded.load(Ordering::SeqCst) && self.is_repeat(now_ns))
                    && launcher > 0
                {
                    return SignalDecision::KillLauncherGroup { pid: launcher };
                }
                return SignalDecision::Ignore;
            }

            let caught = SignalState::caught_for(raw);
            match self.state.compare_exchange(
                SignalState::Watching as u8,
                caught as u8,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => {
                    self.first_caught_ns.store(now_ns.max(1), Ordering::SeqCst);
                    SignalDecision::Ignore
                }
                Err(state) if SignalState::from_raw(state) == caught && self.is_repeat(now_ns) => {
                    SignalDecision::Ignore
                }
                Err(_) => SignalDecision::DefaultAction,
            }
        }

        fn is_repeat(&self, now_ns: u64) -> bool {
            // Zero means the first delivery is still inside the handler.
            let first = self.first_caught_ns.load(Ordering::SeqCst);
            first == 0 || now_ns.saturating_sub(first) < REPEAT_WINDOW_NS
        }
    }

    /// The child only handles SIGINT and SIGTERM; any other signal would kill
    /// it before it stops its actions.
    const fn map_forwarded_signal(raw: libc::c_int) -> libc::c_int {
        if raw == libc::SIGINT {
            raw
        } else {
            libc::SIGTERM
        }
    }

    static MACHINE: SignalMachine = SignalMachine::new();

    /// Whether the handler is installed for at least one signal.
    static INSTALLED: OnceLock<bool> = OnceLock::new();

    pub(super) fn installed() -> bool {
        *INSTALLED.get_or_init(|| {
            let interrupt = install_handler(libc::SIGINT);
            let terminate = install_handler(libc::SIGTERM);
            interrupt || terminate
        })
    }

    fn install_handler(raw: libc::c_int) -> bool {
        let Some(previous) = current_action(raw) else {
            return false;
        };
        if previous.sa_sigaction != libc::SIG_DFL {
            tracing::debug!(
                signal = raw,
                "signal disposition is not the default; leaving it alone"
            );
            return false;
        }
        // One `sigaction` call, so the handler is complete from the moment it
        // is installed and no delivery can fall between partial registrations.
        // SAFETY: `sigaction` is plain old data; all-zero is a valid value.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = handler as extern "C" fn(libc::c_int) as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        // SAFETY: `action` is fully initialised with an empty mask and a
        // handler that only uses async-signal-safe operations.
        let status = unsafe {
            libc::sigemptyset(&raw mut action.sa_mask);
            libc::sigaction(raw, &raw const action, std::ptr::null_mut())
        };
        if status != 0 {
            tracing::debug!(
                signal = raw,
                error = %std::io::Error::last_os_error(),
                "could not watch termination signal"
            );
            return false;
        }
        true
    }

    /// Claims the first signal for the watching run, ignores a repeat of it
    /// inside the repeat window, and otherwise takes the default action. Uses only
    /// atomics, `clock_gettime`, `kill`, and `emulate_default_handler`, which
    /// `signal-hook` itself runs from signal handlers; all are
    /// async-signal-safe.
    extern "C" fn handler(raw: libc::c_int) {
        let errno = nix::errno::Errno::last_raw();
        let now = monotonic_ns();
        match MACHINE.on_signal(raw, now) {
            SignalDecision::Ignore => {}
            SignalDecision::ForwardToChild { pid, signal } => {
                // SAFETY: `kill` is async-signal-safe; a positive pid only
                // signals that process.
                unsafe {
                    libc::kill(pid, signal);
                }
            }
            SignalDecision::KillLauncherGroup { pid } => {
                // The child has not reported yet; a second request stops the
                // launcher's whole process group, including anything the child
                // started while loading.
                // SAFETY: `kill` is async-signal-safe; a negative pid only
                // signals the launcher's own process group.
                unsafe {
                    libc::kill(-pid, libc::SIGKILL);
                }
            }
            SignalDecision::DefaultAction => {
                struo_core::signal_action_process_groups(libc::SIGKILL);
                let _ = signal_hook::low_level::emulate_default_handler(raw);
            }
        }
        nix::errno::Errno::set_raw(errno);
    }

    fn monotonic_ns() -> u64 {
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `now` is a valid, writable `timespec`.
        unsafe {
            libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut now);
        }
        u64::try_from(now.tv_sec)
            .unwrap_or_default()
            .saturating_mul(1_000_000_000)
            .saturating_add(u64::try_from(now.tv_nsec).unwrap_or_default())
    }

    /// Deliver `termination` to process `pid`, a child this process started.
    pub fn forward(pid: u32, termination: Termination) {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return;
        };
        // SAFETY: `kill` with a positive pid only signals that process.
        unsafe {
            libc::kill(pid, termination.raw());
        }
    }

    /// Hands every SIGINT, SIGTERM, SIGHUP, and SIGQUIT this process receives
    /// to a child that runs the command on its behalf, for the rest of the
    /// process's life. SIGHUP and SIGQUIT arrive as SIGTERM so the child stops
    /// its actions. Signals the parent asked this process to ignore stay
    /// ignored.
    pub struct Forwarding(());

    impl Forwarding {
        /// Start forwarding. Signals are held until [`Self::retarget`] names
        /// the process to receive them; `launcher` is the process that starts
        /// it.
        pub fn install(launcher: u32) -> Self {
            MACHINE.begin_forwarding(libc::pid_t::try_from(launcher).unwrap_or_default());
            installed();
            install_handler(libc::SIGHUP);
            install_handler(libc::SIGQUIT);
            Self(())
        }

        /// Send signals to `pid`, including one that arrived before.
        pub fn retarget(&self, pid: u32) {
            let Self(()) = self;
            let Ok(pid) = libc::pid_t::try_from(pid) else {
                return;
            };
            if let Some(SignalDecision::ForwardToChild { pid, signal }) =
                MACHINE.retarget_forwarding(pid)
            {
                // SAFETY: `kill` with a positive pid only signals that process.
                unsafe {
                    libc::kill(pid, signal);
                }
            }
        }

        /// End this process by the first signal it forwarded, if any. Call it
        /// once the child has exited, so no later signal reaches a reused PID.
        pub fn finish(self) {
            let Self(()) = self;
            if let Some(raw) = MACHINE.finish_forwarding() {
                if let Err(error) = signal_hook::low_level::emulate_default_handler(raw) {
                    tracing::debug!(%error, signal = raw, "could not re-raise signal");
                }
            }
        }
    }

    /// Ask for SIGTERM instead of SIGKILL when this process's parent exits,
    /// so a parent killed outright still lets this process stop its actions.
    /// The parent asked for SIGKILL before starting this process, so a parent
    /// that died earlier has already killed it.
    #[cfg(target_os = "linux")]
    pub fn terminate_with_parent() {
        // SAFETY: `prctl(PR_SET_PDEATHSIG)` only changes this process's own
        // parent-death signal.
        unsafe {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
        }
    }

    /// Catches the first SIGINT or SIGTERM while a run streams.
    pub struct SignalWatcher(());

    impl SignalWatcher {
        /// Start catching termination signals for a streaming run. Returns
        /// `None` when neither signal can be caught, for example because the
        /// parent ignored both.
        pub fn install() -> Option<Self> {
            if !installed() {
                return None;
            }
            MACHINE.begin_watching();
            Some(Self(()))
        }

        /// The first signal caught during this run.
        pub async fn recv(&mut self) -> Termination {
            loop {
                if let Some(termination) = MACHINE.caught() {
                    return termination;
                }
                tokio::time::sleep(POLL_INTERVAL).await;
            }
        }

        /// Stop catching signals. Returns a signal caught before that, which
        /// the caller should act on instead of losing it; any later signal
        /// takes its default action.
        pub fn restore(self) -> Option<Termination> {
            let caught = MACHINE.stop_watching();
            std::mem::forget(self);
            caught
        }
    }

    impl Drop for SignalWatcher {
        /// Unwinding out of a run must not swallow a signal it caught.
        fn drop(&mut self) {
            if let Some(termination) = MACHINE.stop_watching() {
                super::terminate(termination);
            }
        }
    }

    fn current_action(raw: libc::c_int) -> Option<libc::sigaction> {
        // SAFETY: `sigaction` is plain old data; all-zero is a valid value.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        // SAFETY: a null new action only reads the current disposition into
        // `action`, which is a valid, writable `sigaction`.
        let status = unsafe { libc::sigaction(raw, std::ptr::null(), &raw mut action) };
        (status == 0).then_some(action)
    }

    pub(super) fn reraise(termination: Termination) {
        // Restores the default disposition, unblocks the signal, and raises it.
        if let Err(error) = signal_hook::low_level::emulate_default_handler(termination.raw()) {
            tracing::debug!(%error, signal = termination.name(), "could not re-raise signal");
        }
    }

    #[cfg(test)]
    mod machine_tests {
        use super::{SignalDecision, SignalMachine, REPEAT_WINDOW_NS};
        use crate::termination::Termination;

        #[test]
        fn idle_signals_take_default_action() {
            let machine = SignalMachine::new();
            assert_eq!(machine.caught(), None);
            assert_eq!(
                machine.on_signal(libc::SIGINT, 1_000),
                SignalDecision::DefaultAction
            );
            assert_eq!(
                machine.on_signal(libc::SIGTERM, 2_000),
                SignalDecision::DefaultAction
            );
            assert_eq!(machine.caught(), None);
        }

        #[test]
        fn watching_catches_first_signal_suppresses_window_repeats_and_escalates() {
            let machine = SignalMachine::new();
            machine.begin_watching();

            assert_eq!(
                machine.on_signal(libc::SIGINT, 1_000),
                SignalDecision::Ignore
            );
            assert_eq!(machine.caught(), Some(Termination::Interrupt));

            // Same signal strictly inside the repeat window is treated as the same request.
            assert_eq!(
                machine.on_signal(libc::SIGINT, 1_000 + REPEAT_WINDOW_NS - 1),
                SignalDecision::Ignore
            );
            // A different signal is never treated as a repeat, even inside the window.
            assert_eq!(
                machine.on_signal(libc::SIGTERM, 1_000 + 10),
                SignalDecision::DefaultAction
            );
            // Same signal at the end of the repeat window escalates immediately.
            assert_eq!(
                machine.on_signal(libc::SIGINT, 1_000 + REPEAT_WINDOW_NS),
                SignalDecision::DefaultAction
            );

            assert_eq!(machine.stop_watching(), Some(Termination::Interrupt));
            assert_eq!(machine.stop_watching(), None);
            assert_eq!(
                machine.on_signal(libc::SIGINT, 2_000),
                SignalDecision::DefaultAction
            );
        }

        #[test]
        fn watching_can_be_rearmed_for_a_later_run() {
            let machine = SignalMachine::new();
            machine.begin_watching();
            assert_eq!(machine.stop_watching(), None);

            machine.begin_watching();
            assert_eq!(
                machine.on_signal(libc::SIGTERM, 5_000),
                SignalDecision::Ignore
            );
            assert_eq!(machine.caught(), Some(Termination::Terminate));
            assert_eq!(machine.stop_watching(), Some(Termination::Terminate));
        }

        #[test]
        fn forwarding_holds_first_signal_until_retarget_and_escalates_on_second() {
            let machine = SignalMachine::new();
            machine.begin_forwarding(42);

            // First signal before retarget is held, not forwarded yet.
            assert_eq!(
                machine.on_signal(libc::SIGHUP, 1_000),
                SignalDecision::Ignore
            );
            // Repeat of the same signal inside the window stays held.
            assert_eq!(
                machine.on_signal(libc::SIGHUP, 1_000 + REPEAT_WINDOW_NS - 1),
                SignalDecision::Ignore
            );
            // Different signal before retarget stops the launcher's process group.
            assert_eq!(
                machine.on_signal(libc::SIGINT, 1_000 + 10),
                SignalDecision::KillLauncherGroup { pid: 42 }
            );
            // Same signal past the window also stops the launcher's process group.
            assert_eq!(
                machine.on_signal(libc::SIGHUP, 1_000 + REPEAT_WINDOW_NS),
                SignalDecision::KillLauncherGroup { pid: 42 }
            );

            // Non-positive retarget PIDs are ignored.
            assert_eq!(machine.retarget_forwarding(0), None);
            assert_eq!(machine.retarget_forwarding(-5), None);

            // Retarget delivers the held SIGHUP mapped to SIGTERM.
            assert_eq!(
                machine.retarget_forwarding(99),
                Some(SignalDecision::ForwardToChild {
                    pid: 99,
                    signal: libc::SIGTERM,
                })
            );
            // Subsequent signals forward directly, keeping SIGINT and mapping others to SIGTERM.
            assert_eq!(
                machine.on_signal(libc::SIGINT, 2_000),
                SignalDecision::ForwardToChild {
                    pid: 99,
                    signal: libc::SIGINT,
                }
            );
            assert_eq!(
                machine.on_signal(libc::SIGQUIT, 3_000),
                SignalDecision::ForwardToChild {
                    pid: 99,
                    signal: libc::SIGTERM,
                }
            );

            // Finishing reports the first forwarded signal and stops targeting the exited PID.
            assert_eq!(machine.finish_forwarding(), Some(libc::SIGHUP));
            assert_eq!(
                machine.on_signal(libc::SIGINT, 4_000),
                SignalDecision::Ignore
            );
        }

        #[test]
        fn forwarding_without_prior_signal_retargets_and_finishes_cleanly() {
            let machine = SignalMachine::new();
            machine.begin_forwarding(42);
            assert_eq!(machine.retarget_forwarding(99), None);
            assert_eq!(machine.finish_forwarding(), None);
        }
    }
}

#[cfg(not(unix))]
mod fallback {
    use super::Termination;

    /// Signals are not watched on this platform; runs keep the default
    /// behavior.
    pub struct SignalWatcher;

    pub fn forward(_pid: u32, _termination: Termination) {}

    impl SignalWatcher {
        pub fn install() -> Option<Self> {
            None
        }

        pub async fn recv(&mut self) -> Termination {
            std::future::pending().await
        }

        pub fn restore(self) -> Option<Termination> {
            None
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    use super::{terminate, SignalWatcher};

    const CHILD_MODE: &str = "STRUO_TERMINATION_TEST_CHILD";

    // Signals reach the whole process, so each scenario runs in a re-executed
    // copy of this test binary instead of the shared test harness.
    #[test]
    #[ignore = "run by the scenarios below in a child process"]
    fn child() {
        let Ok(mode) = std::env::var(CHILD_MODE) else {
            return;
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let first = SignalWatcher::install().unwrap();
            assert!(first.restore().is_none());
            let ready = |line: &str| {
                println!("{line}");
                std::io::stdout().flush().unwrap();
            };
            if mode == "second_run" {
                let mut second = SignalWatcher::install().unwrap();
                ready("ready");
                let signal = second.recv().await;
                ready(signal.name());
                terminate(signal);
            }
            ready("ready");
            tokio::time::sleep(Duration::from_secs(10)).await;
            ready("survived");
        });
    }

    fn run_child(mode: &str) -> (Vec<String>, std::process::ExitStatus) {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "termination::tests::child",
                "--ignored",
                "--nocapture",
            ])
            .env(CHILD_MODE, mode)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        for line in lines.by_ref() {
            if line.unwrap() == "ready" {
                break;
            }
        }
        let status = Command::new("kill")
            .args(["-s", "TERM", &child.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success());
        let rest = lines.map(Result::unwrap).collect();
        (rest, child.wait().unwrap())
    }

    #[test]
    fn a_later_run_in_the_same_process_still_catches_the_signal() {
        let (output, status) = run_child("second_run");
        assert!(output.iter().any(|line| line == "SIGTERM"), "{output:?}");
        assert_eq!(status.signal(), Some(libc::SIGTERM));
    }

    #[test]
    fn signals_between_runs_keep_their_default_behavior() {
        let (output, status) = run_child("idle");
        assert!(!output.iter().any(|line| line == "survived"), "{output:?}");
        assert_eq!(status.signal(), Some(libc::SIGTERM));
    }
}
