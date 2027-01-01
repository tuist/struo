use usage_rs::Subcommands;

#[derive(Subcommands)]
pub enum LoopCmd {
    /// Answer a loop's `ask_person` step, then continue with `struo run`.
    ///
    /// Records the answer on the run that the inputs select. The next
    /// `struo run <loop>` reads it and moves past the step.
    Answer {
        /// Loop target id, such as `workflows/fix-issue`.
        #[usage(value_name = "LOOP")]
        loop_target: String,
        /// Name of the `ask_person` step. When a loop function asks again, its
        /// questions get numbers, such as `confirm:2`. The waiting run shows
        /// which one to answer.
        #[usage(value_name = "STEP")]
        step: String,
        /// The answer. A loop function takes `yes` or `no`. A loop with `steps`
        /// takes JSON, and reads anything else as a string.
        #[usage(value_name = "ANSWER")]
        answer: String,
        /// Message for the loop function to go with a `yes` or `no`, such as why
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

    /// Give a run the permission that a `require(granted(...))` asks for.
    ///
    /// Shows what the protected steps can do, then records the grant for the
    /// run on this computer. Needs an interactive terminal. If a server started
    /// the run, a person has to grant it on the server.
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
    /// The server reads the loop's rules from the definition activated there and
    /// starts a worker. If a run for the same key is still going, the server
    /// returns that one instead of starting another.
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
        /// Start a new run when the key's run has finished, has failed, or was
        /// `fenced`, which means that a changed definition replaced it.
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
    /// Servers start this command. You do not need it to use loops yourself.
    ///
    /// The worker takes a lease on the run, so that no other worker advances
    /// it, and gives the lease back when the run stops. It reads the rules from
    /// the run's definition revision, which must be checked out, and sends the
    /// run's state to the server after every step. The launch token works once,
    /// and the worker never uses a general credential for the run.
    Work {
        /// The run's id.
        #[usage(value_name = "RUN")]
        run: String,
        /// File with the launch token from the server. The worker reads the file
        /// and deletes it.
        #[usage(long, value_name = "PATH")]
        launch_token_file: std::path::PathBuf,
    },

    /// Print or publish the loop definitions of the current commit.
    ///
    /// A server reads loops from this record, so it never runs the project's
    /// code. The record has the input schemas, key, and definition digest of
    /// each loop at `HEAD`.
    Activation {
        /// Send the record to the configured server, which activates the loops of
        /// this commit.
        #[usage(long)]
        publish: bool,
    },

    /// Move a run's base to its merge base with the current base branch.
    ///
    /// The base is the commit that `affected` steps and diffs compare against.
    /// Use this after you merge the base branch into the run's commits. The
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
