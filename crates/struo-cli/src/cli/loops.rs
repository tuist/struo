use usage_rs::Subcommands;

#[derive(Subcommands)]
pub enum LoopCmd {
    /// Answer a loop's `ask_person` step, then continue with `struo run`.
    ///
    /// The answer is recorded on the run that the inputs select. The next
    /// `struo run <loop>` reads it and moves past the step.
    Answer {
        /// Loop target id, such as `loops/fix-issue`.
        #[usage(value_name = "LOOP")]
        loop_target: String,
        /// Name of the `ask_person` step.
        #[usage(value_name = "STEP")]
        step: String,
        /// The answer: JSON, or else a string.
        #[usage(value_name = "ANSWER")]
        answer: String,
        /// Loop input as `name=value`, where the value is JSON, `@path` to a
        /// JSON file, or a string. Selects the run when the loop has a `key`.
        #[usage(long, value_name = "NAME=VALUE")]
        input: Vec<String>,
    },

    /// Move a run's base to its merge base with the current base branch.
    ///
    /// The base decides what `affected` steps and diffs compare against. Use
    /// after merging the base branch into the run's commits; the run's
    /// commits themselves do not move.
    Rebase {
        /// Loop target id.
        #[usage(value_name = "LOOP")]
        loop_target: String,
        /// Loop input as `name=value`. Selects the run when the loop has a `key`.
        #[usage(long, value_name = "NAME=VALUE")]
        input: Vec<String>,
    },
}

impl LoopCmd {
    pub(super) fn surface_path(&self) -> Vec<&'static str> {
        match self {
            Self::Answer { .. } => vec!["answer"],
            Self::Rebase { .. } => vec!["rebase"],
        }
    }
}
