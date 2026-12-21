//! What a loop run reports while it advances, so a server can show each run
//! as it happens. Events name steps, commits, and grants; they never hold
//! prompts, diffs, file contents, or secret values.

use crate::Attribution;

/// Clients send loop events only to servers that list this feature.
pub const LOOP_RUNS_FEATURE: &str = "loop_runs.v1";

/// One thing that happened in a loop run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopEvent {
    pub at_epoch_ms: i64,
    /// The loop run's id, which a server mints for runs it starts.
    pub loop_run_id: String,
    pub kind: LoopEventKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoopEventKind {
    /// A process started advancing the run.
    RunAdvanced {
        loop_target: String,
        key: String,
        definition_revision: String,
        /// The commit the run is at.
        revision: String,
        lease_epoch: u64,
    },
    StepStarted {
        subject: Attribution,
        revision: String,
    },
    StepCompleted {
        subject: Attribution,
        status: String,
        /// The commit the step produced or checked.
        revision: String,
        /// For verb steps, how many actions ran and how many of them came
        /// from the cache.
        actions: u32,
        actions_cached: u32,
    },
    /// A `require` sent the run back.
    SentBack {
        from: String,
        to: String,
        retries: u32,
        reasons: Vec<LoopReason>,
    },
    /// The run stopped until something changes.
    Waiting { kind: LoopWait, on: String },
    /// A `granted` condition is pending. `request_json` lists what the
    /// guarded steps can do, by name.
    GrantRequested {
        name: String,
        role: String,
        digest: String,
        request_json: String,
    },
    /// The run read a grant and continued. A report, never a grant.
    GrantObserved {
        name: String,
        digest: String,
        granted_by: String,
    },
}

/// Why a `require` sent the run back: the step and condition that failed,
/// and the keys and severities of its findings, never their text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopReason {
    pub step: String,
    pub condition: String,
    pub findings: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopWait {
    Answer,
    Condition,
    Grant,
}
