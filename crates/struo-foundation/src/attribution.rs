//! Which part of a run made an access, for audit records.

use serde::{Deserialize, Serialize};

/// The part of a run a proxy request or a secret read belongs to. The loop
/// runtime fills it in when it starts a step's proxy or resolves a secret,
/// and every record copies it, so records say who acted without a lookup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attribution {
    pub run_id: String,
    pub step: String,
    /// Starts at 1, and grows each time the step runs again in the same run.
    pub attempt: u32,
    /// The action the access was made for, when the step runs actions. A
    /// proxy serves one step, so per-action records need one proxy per
    /// action.
    pub action_digest: Option<String>,
    /// The lease the worker held when it made the access. A server that
    /// lets several workers advance one run drops records from a worker
    /// whose lease has since passed to another.
    #[serde(default)]
    pub lease_epoch: u64,
}

/// What a secret was handed to: a graph action that ran in this run, or a
/// loop step, which may outlive one run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AccessSubject {
    /// One attempt of a declared action. `target_id`, `verb`, and
    /// `action_index` are the same run-local identity action events carry.
    Action {
        target_id: String,
        verb: String,
        action_index: u32,
        attempt: u32,
    },
    /// A loop step. `run_id` is the loop run's id.
    Step(Attribution),
}
