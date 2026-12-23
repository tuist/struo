use usage_rs::Subcommands;

#[derive(Subcommands)]
pub enum LoopCmd {
    /// Answer a loop's `ask_person` step, then continue with `struo run`.
    ///
    /// The answer is recorded on the run that the inputs select. The next
    /// `struo run <loop>` reads it and moves past the step.
    Answer {
        /// Loop target id, such as `workflows/fix-issue`.
        #[usage(value_name = "LOOP")]
        loop_target: String,
        /// Name of the `ask_person` step. A loop function that asks again
        /// numbers its questions, such as `confirm:2`; the waiting run says
        /// which one it asks.
        #[usage(value_name = "STEP")]
        step: String,
        /// The answer: `yes` or `no` for a loop function. For a `steps`
        /// loop, JSON, or else a string.
        #[usage(value_name = "ANSWER")]
        answer: String,
        /// What to tell the loop function with a `yes` or `no`, such as why
        /// a plan is not good enough.
        #[usage(long, value_name = "TEXT")]
        note: Option<String>,
        /// Loop input as `name=value`, where the value is JSON, `@path` to a
        /// JSON file, or a string. Selects the run when the loop has a `key`.
        #[usage(long, value_name = "NAME=VALUE")]
        input: Vec<String>,
        /// Answer the server's run with this id instead of a run on this
        /// machine. The server records the answer and continues the run.
        #[usage(long, value_name = "RUN")]
        run: Option<String>,
    },

    /// Grant a run what a `require(granted(...))` asks for, at this terminal.
    ///
    /// Shows what the guarded steps can do and records the grant for the
    /// run on this machine. It needs an interactive terminal. A run a
    /// server started takes grants only from a person on the server.
    Grant {
        /// Loop target id.
        #[usage(value_name = "LOOP")]
        loop_target: String,
        /// The grant's name, as in `granted("send-code-to-claude", ...)`.
        #[usage(value_name = "GRANT")]
        grant: String,
        /// Loop input as `name=value`. Selects the run when the loop has a `key`.
        #[usage(long, value_name = "NAME=VALUE")]
        input: Vec<String>,
    },

    /// Ask the configured server to run a loop at a commit.
    ///
    /// The server reads the loop's rules from its activated definition and
    /// starts a worker. A run for the same key that is still going is
    /// returned instead of starting another.
    Start {
        /// Loop target id.
        #[usage(value_name = "LOOP")]
        loop_target: String,
        /// The commit to check, reachable from an activated branch.
        #[usage(long, value_name = "COMMIT", default = "HEAD")]
        at: String,
        /// Loop input as `name=value`.
        #[usage(long, value_name = "NAME=VALUE")]
        input: Vec<String>,
        /// Start a new run when the key's run has finished, failed, or was fenced.
        #[usage(long)]
        restart: bool,
    },

    /// Ask the configured server to advance one of its waiting runs now.
    Continue {
        /// The run's id.
        #[usage(value_name = "RUN")]
        run: String,
    },

    /// Advance one of the server's runs as its worker.
    ///
    /// Takes the run's lease, reads the rules from the run's definition
    /// revision, which must be checked out, writes the run's state back to
    /// the server after every step, and gives the lease back when the run
    /// stops. Servers start this with a launch token that works once; the
    /// worker never uses a general credential for the run.
    Work {
        /// The run's id.
        #[usage(value_name = "RUN")]
        run: String,
        /// A file holding the single-use launch token the server started
        /// this worker with. The worker reads and deletes it.
        #[usage(long, value_name = "PATH")]
        launch_token_file: std::path::PathBuf,
    },

    /// Print the data-only record of every loop at HEAD.
    ///
    /// A server reads loops from this record, so it never evaluates project
    /// code: each loop's input schemas, key, and definition digest.
    Activation {
        /// Upload it to the configured server as HEAD's activation.
        #[usage(long)]
        publish: bool,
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
            Self::Grant { .. } => vec!["grant"],
            Self::Start { .. } => vec!["start"],
            Self::Continue { .. } => vec!["continue"],
            Self::Work { .. } => vec!["work"],
            Self::Activation { .. } => vec!["activation"],
            Self::Rebase { .. } => vec!["rebase"],
        }
    }
}
