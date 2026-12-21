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
}
