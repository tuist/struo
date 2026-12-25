//! The data a `loop` target declares: its steps, conditions, agents, and
//! actions, as the loop runtime reads them from the target's attributes.
//!
//! Every field is generic. Harness and forge modules in the prelude turn
//! tool-specific choices, such as which agent CLI to run or which forge API
//! to call, into the commands and proxy policies below, so nothing here
//! names a tool.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use struo_foundation::SecretSpec;

pub use crate::starlark_manifest::{
    Call, CallKind, CallOutcome, LoopFunction, Progress, RecordedCall,
};

/// A `loop` target's attributes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopSpec {
    /// Input name to a package-relative JSON Schema file.
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
    /// A dot path into the inputs that names the run, such as
    /// `issue.number`. Without it, a run is keyed by the current branch.
    #[serde(default)]
    pub key: Option<String>,
    /// How many times `require` steps may send the run back, in total.
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,
    /// The branch the run's base is the merge base with. Defaults to the
    /// remote's default branch.
    #[serde(default)]
    pub base_branch: Option<String>,
    /// The name of the function that runs the loop, for a loop written as
    /// one. Such a loop has no `steps`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(default)]
    pub steps: Vec<Step>,
    /// Actions that run once when the run fails.
    #[serde(default)]
    pub on_failure: Vec<Step>,
    /// Paths a commit Struo authored for an agent may not touch, in
    /// addition to the loop's own files, the root manifest, and `.struo/`.
    #[serde(default)]
    pub protected_paths: Vec<String>,
}

fn default_max_retries() -> u32 {
    3
}

/// One step of a loop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    /// An agent, or a fixed command, changes the code; Struo commits the
    /// result.
    Edit {
        name: String,
        #[serde(default)]
        agent: Option<Agent>,
        #[serde(default)]
        command: Option<Vec<String>>,
        #[serde(default = "one")]
        candidates: u32,
        #[serde(default)]
        when: Vec<Condition>,
        #[serde(default)]
        sees: Vec<String>,
    },
    /// An agent returns findings about the latest commit.
    Review {
        name: String,
        agent: Agent,
        /// The target the review covers; the whole workspace when omitted.
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        reuse: Reuse,
        #[serde(default)]
        when: Vec<Condition>,
        #[serde(default)]
        sees: Vec<String>,
    },
    /// An agent returns data matching a schema. It cannot change code.
    AskAgent {
        name: String,
        agent: Agent,
        /// Package-relative JSON Schema file for the output.
        output: String,
        #[serde(default)]
        reuse: Reuse,
        #[serde(default)]
        when: Vec<Condition>,
        #[serde(default)]
        sees: Vec<String>,
    },
    /// Asks a person and waits for the answer.
    AskPerson {
        name: String,
        question: String,
        #[serde(default)]
        output: Option<String>,
        #[serde(default)]
        when: Vec<Condition>,
        #[serde(default)]
        sees: Vec<String>,
    },
    /// Applies a verb to targets at the latest commit.
    Verb {
        name: String,
        verb: String,
        #[serde(default)]
        targets: Vec<TargetRef>,
        #[serde(default)]
        affected: bool,
        #[serde(default)]
        rerun: bool,
        #[serde(default)]
        when: Vec<Condition>,
    },
    /// Decides whether the run continues.
    Require {
        name: String,
        conditions: Vec<Condition>,
        #[serde(default)]
        else_back_to: Option<String>,
    },
    /// Changes something outside the repository.
    Action {
        name: String,
        effect: Effect,
        /// Whether the action may run without an approval a module
        /// observed. Effects that merge never may.
        #[serde(default)]
        without_approval: bool,
        #[serde(default)]
        when: Vec<Condition>,
        #[serde(default)]
        sees: Vec<String>,
    },
}

fn one() -> u32 {
    1
}

impl Step {
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Edit { name, .. }
            | Self::Review { name, .. }
            | Self::AskAgent { name, .. }
            | Self::AskPerson { name, .. }
            | Self::Verb { name, .. }
            | Self::Require { name, .. }
            | Self::Action { name, .. } => name,
        }
    }

    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Edit { .. } => "edit",
            Self::Review { .. } => "review",
            Self::AskAgent { .. } => "ask_agent",
            Self::AskPerson { .. } => "ask_person",
            Self::Verb { .. } => "verb",
            Self::Require { .. } => "require",
            Self::Action { .. } => "action",
        }
    }

    /// Whether steps after it wait for it and everything before it.
    #[must_use]
    pub fn is_boundary(&self) -> bool {
        matches!(
            self,
            Self::Edit { .. } | Self::AskPerson { .. } | Self::Require { .. } | Self::Action { .. }
        )
    }

    #[must_use]
    pub fn when(&self) -> &[Condition] {
        match self {
            Self::Edit { when, .. }
            | Self::Review { when, .. }
            | Self::AskAgent { when, .. }
            | Self::AskPerson { when, .. }
            | Self::Verb { when, .. }
            | Self::Action { when, .. } => when,
            Self::Require { .. } => &[],
        }
    }

    #[must_use]
    pub fn sees(&self) -> &[String] {
        match self {
            Self::Edit { sees, .. }
            | Self::Review { sees, .. }
            | Self::AskAgent { sees, .. }
            | Self::AskPerson { sees, .. }
            | Self::Action { sees, .. } => sees,
            Self::Verb { .. } | Self::Require { .. } => &[],
        }
    }
}

/// Whether an agent step's result is reused beyond the run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reuse {
    #[default]
    Run,
    AcrossRuns,
}

/// A target named literally or taken from an input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TargetRef {
    Label(String),
    Input { input: String },
}

/// A condition a `require` or a `when` reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "condition", rename_all = "snake_case", deny_unknown_fields)]
pub enum Condition {
    Passed {
        step: String,
    },
    Failed {
        step: String,
    },
    Clear {
        step: String,
        #[serde(default = "default_blocking")]
        blocking: Vec<String>,
    },
    Touches {
        globs: Vec<String>,
    },
    Answered {
        step: String,
    },
    AnyOf {
        conditions: Vec<Condition>,
    },
    /// A condition a module observes outside the repository, such as an
    /// approval on a change request.
    Observed {
        name: String,
        observe: Command,
        /// Whether it counts as an approval for actions.
        #[serde(default)]
        approval: bool,
    },
    /// A person's permission for the steps after this `require`, up to the
    /// next one. Only valid directly in a `require`.
    Granted {
        name: String,
        /// The role that may grant it, passed to the server as written.
        by: String,
        /// Whether one grant covers every commit of the run.
        #[serde(default)]
        for_run: bool,
    },
}

fn default_blocking() -> Vec<String> {
    vec!["error".to_string(), "warning".to_string()]
}

/// An agent a harness module describes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    /// The harness module's name, for records.
    pub harness: String,
    /// The program, an absolute path or a name on `PATH`.
    pub program: String,
    /// Arguments. Struo replaces `{prompt}` with the prompt text,
    /// `{request}` with the request file, `{output}` with the output file,
    /// `{output_schema}` with the schema file, `{model}` with the model,
    /// and `{upstream:<name>}` with the proxy URL for that upstream.
    pub args: Vec<String>,
    /// Environment variables, with the same placeholders.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Package-relative prompt file.
    pub prompt: String,
    #[serde(default)]
    pub model: Option<String>,
    /// Whether the harness can pin the model it asks for.
    #[serde(default = "yes")]
    pub pins_model: bool,
    /// Services the proxy adds a credential for.
    #[serde(default)]
    pub upstreams: Vec<Upstream>,
    /// Hosts reachable without credentials, as `host:port`.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Host paths the agent sees read-only, such as the harness install.
    /// `~/` expands to the home directory of the user running the loop.
    #[serde(default)]
    pub read_only: Vec<String>,
    /// Files from the user's home the harness needs, copied into the
    /// sandbox's private home at the same relative path.
    #[serde(default)]
    pub home_files: Vec<String>,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u64,
    #[serde(default = "default_memory")]
    pub memory_mb: u64,
}

fn yes() -> bool {
    true
}

fn default_timeout() -> u64 {
    3600
}

fn default_memory() -> u64 {
    2048
}

/// A service the step proxy forwards to with a credential.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upstream {
    pub name: String,
    pub url: String,
    pub header: String,
    /// The header value, with `{secret}` where the secret goes.
    pub value: String,
    pub secret: SecretSpec,
    /// Allowed methods. Empty allows none.
    pub methods: Vec<String>,
    /// Allowed path prefixes, matched by whole segments. Empty allows none;
    /// `/` allows every path.
    pub path_prefixes: Vec<String>,
}

/// An action's effect: how to see the destination's state, and how to
/// change it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    /// Prints `{"done": bool, ...}`: whether the destination is already in
    /// the intended state for this run's revision.
    pub observe: Command,
    /// Brings the destination to the intended state.
    pub apply: Command,
    /// Whether this effect merges, which always needs an observed approval.
    #[serde(default)]
    pub merges: bool,
    /// Whether Struo pushes the run's latest commit to the run's branch
    /// before `observe`. The push happens every time the action runs, so
    /// a destination that already exists, such as an open change request,
    /// receives the new revision.
    #[serde(default)]
    pub push: bool,
    /// Paths the destination treats as configuration, such as a forge's CI
    /// workflows, which a commit Struo authored for an agent may not touch
    /// in any run that holds this effect.
    #[serde(default)]
    pub protected_paths: Vec<String>,
}

/// A command a module runs on the loop machine, outside any sandbox.
/// Arguments may use `{revision}`, `{branch}`, `{base}` (the base branch
/// name), `{run_id}`, `{call_id}` (one id per call of the step), `{summary}`
/// (a Markdown file), `{input:<dot path>}`, `{literal:<name>}`, and
/// `{output:<step>}` (a JSON file). Struo replaces only these names;
/// any other text in braces, such as a jq object, is left as written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub argv: Vec<String>,
    /// Text by name for `{literal:<name>}` in `argv`. Struo passes it as
    /// written, without replacing anything inside it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub literals: BTreeMap<String, String>,
    /// Environment variable to the secret it holds.
    #[serde(default)]
    pub secrets: BTreeMap<String, SecretSpec>,
    #[serde(default = "default_command_timeout")]
    pub timeout_seconds: u64,
}

fn default_command_timeout() -> u64 {
    120
}

impl LoopSpec {
    /// Reads a loop target's attributes.
    /// Attributes Struo adds, whose names start with `_`, are ignored.
    pub fn from_attrs(attrs: &BTreeMap<String, crate::AttrValue>) -> Result<Self, String> {
        let declared = attrs
            .iter()
            .filter(|(name, _)| !name.starts_with('_'))
            .collect::<BTreeMap<_, _>>();
        if declared.contains_key(&"run".to_owned()) == declared.contains_key(&"steps".to_owned()) {
            return Err("a loop takes either `run` or `steps`".to_owned());
        }
        let value = serde_json::to_value(declared).map_err(|error| error.to_string())?;
        serde_json::from_value(value).map_err(|error| error.to_string())
    }

    /// The prelude source behind the step helpers. A function's steps are not
    /// in its spec, so its definition also depends on the helpers' code.
    pub fn helper_sources() -> impl Iterator<Item = &'static str> {
        crate::modules::MANIFEST_HELPER_SOURCES.iter().copied()
    }

    pub fn step(&self, name: &str) -> Option<(usize, &Step)> {
        self.steps
            .iter()
            .enumerate()
            .find(|(_, step)| step.name() == name)
    }
}
