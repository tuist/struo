use std::path::PathBuf;

use usage_rs::Subcommands;

#[derive(Subcommands)]
pub enum QueryCmd {
    /// Search the documentation bundled with this version of Struo.
    ///
    /// Search offline with `struo query docs "remote cache"`. Pass a result's
    /// ID to `struo query docs --page <id>` to read that section, or omit
    /// the #heading suffix to read the whole page. No project is required.
    Docs {
        /// Words to find in titles, headings and text. Quote multiple words.
        query: Option<String>,
        /// Read a page or section instead of searching.
        #[usage(long, value_name = "ID")]
        page: Option<String>,
    },

    /// Show which workspace Struo uses and whether its graph loads.
    ///
    /// Prints the workspace root, whether it has a `struo.star`, the target
    /// operating system and architecture, the tokens that `select()` matches
    /// in order, the number of targets, and any loading error. `--format json`
    /// adds the packages and the calls to make next.
    Workspace,

    /// List the workflows this repository offers: its triggers and loops.
    ///
    /// Reads only the root `struo.star` and the files it loads, so it neither
    /// walks the repository nor runs its build tools. Fails when a definition
    /// cannot be read, after listing the others. A `struo.star` that cannot
    /// be read leaves the list empty.
    Workflows {
        /// Read the definitions from this commit instead of the working
        /// tree. Works in a bare repository.
        #[usage(long, value_name = "REV")]
        at: Option<String>,
        /// JSON event, as `struo run --trigger` takes. Says for each workflow
        /// whether the event starts it. Needs `--at`, because the event's
        /// revision is the commit under test, not where the rules come from.
        #[usage(long, value_name = "PATH")]
        event: Option<PathBuf>,
    },

    /// List the triggers in the root `struo.star` and the ones in effect.
    ///
    /// A trigger takes effect when `struo edit activate-triggers` activates it,
    /// so the two lists can differ. Does not load the graph.
    /// Exits with 1 when a declared trigger is invalid.
    Triggers,

    /// Check a proposed trigger without loading the graph.
    ValidateTrigger {
        /// JSON file with the trigger. Without it, reads standard input.
        #[usage(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },

    /// Show what an activated trigger would run for an event, without running it.
    TriggerPlan {
        /// Id of an activated trigger.
        id: String,
        /// JSON file with the event: `event`, `ref`, and `revision`, a full commit
        /// hash. `base`, the full hash the change starts from, is optional.
        #[usage(long, value_name = "PATH")]
        file: PathBuf,
    },

    /// List the targets in the graph.
    ///
    /// If part of the graph cannot be resolved, the command fails and explains
    /// why, instead of printing an incomplete list. The exception is a target
    /// that needs a tool this computer does not have: it stays in the list with
    /// its diagnostics, and `struo build` without a target skips it. To see every
    /// problem in the graph, run `struo query validate-workspace`.
    Targets {
        /// Show only this target and what it depends on. Also takes the path of a
        /// script, even one that `struo.star` does not name.
        target: Option<String>,

        /// Show only targets of this kind.
        #[usage(long)]
        kind: Option<String>,
    },

    /// List a target's verbs, such as `build` and `test`, and their output groups.
    #[usage(alias_hidden = "capabilities")]
    Verbs {
        /// Target id, such as `apps/service/Service`.
        target: String,
    },

    /// Show whether a target can export artifacts, and how, without building it.
    Artifacts {
        /// Target id, such as `apps/service/Service`.
        target: String,
    },

    /// Show a target kind's attributes, dependencies, providers, verbs, and examples.
    Schema {
        /// Target kind. `struo query target-kinds` lists them.
        kind: String,
    },

    /// Print the files of a target kind's starter example.
    ///
    /// The source files, target names, and paths are samples. In an existing
    /// project, take the settings and write the target for its layout.
    /// `--format json` includes binary files as `contents_base64`.
    Example {
        /// Target kind the example belongs to.
        kind: String,
        /// Short name of the example, as `struo query schema` lists it.
        slug: String,
    },

    /// List target kinds with a one-line description and their examples.
    #[usage(alias = "rules")]
    TargetKinds {
        /// Show only kinds that match an ecosystem, a family of kinds, or a task.
        ///
        /// The name of a family counts more than general words. If no family or
        /// kind matches, Struo searches descriptions, examples, and source references.
        #[usage(long, value_name = "TEXT")]
        query: Option<String>,
    },

    /// Print what a project module can use to define a target kind, with starters.
    ///
    /// Lists the declaration helpers, context fields, and action functions, and
    /// includes starter modules and example lint and test results.
    ModuleContract,

    /// Print a public source file or document, such as a rule to port to Struo.
    ///
    /// Takes only public HTTPS addresses and text in UTF-8, and does not follow
    /// redirects.
    ExternalSource {
        /// Address of the file.
        url: String,
        /// Maximum number of bytes to return, up to 1048576.
        #[usage(long, default = "262144", value_name = "COUNT")]
        max_bytes: usize,
    },

    /// Show a target's kind, sources, dependencies, attributes, and verbs.
    Target {
        /// Target id, such as `packages/core/Core`.
        target: String,
    },

    /// Print one digest of the whole graph, to compare checkouts or computers.
    ///
    /// Covers every target declaration, the contents of the source files, the
    /// root `struo.star`, and `mise.toml` and `mise.lock` if they exist. Also
    /// prints the digest of each part, to show what differs.
    GraphFingerprint {
        /// Leave out the contents of source files.
        #[usage(long)]
        no_sources: bool,
        /// Leave out `mise.toml` and `mise.lock`.
        #[usage(long)]
        no_toolchain: bool,
        /// Leave out the root `struo.star`.
        #[usage(long)]
        no_manifest: bool,
    },

    /// Export a copy of the workspace's native projects to report a graph problem.
    ///
    /// Use it when Struo cannot load a native project's graph, or loads one that
    /// differs from what the project's own build system builds.
    ///
    /// The copy keeps native manifests, lockfiles, and committed toolchain facts.
    /// Of the source files Struo reads to work out the graph, it keeps only the
    /// lines it reads, such as imports. Every other project file becomes an empty
    /// file at the same path. The export also holds the loaded graph or the
    /// loading error, a drafted issue for the Struo repository, and an archive to
    /// attach to it.
    ///
    /// Nothing is sent. Review the copied files before you open the issue.
    GraphRepro {
        /// Directory to write. Defaults to `.struo/graph-repro`. Replaces an
        /// earlier export there.
        #[usage(long, value_name = "PATH")]
        output: Option<PathBuf>,
    },

    /// Report whether the committed facts of each toolchain are valid.
    ///
    /// Facts are what Struo knows about the installation that a
    /// `toolchain(...)` entry, called an instance, stands for. Each instance is
    /// valid, missing, stale, or unsupported, and comes with the command that
    /// repairs it. Reads files only and never runs a toolchain.
    ToolchainFacts {
        /// Instance to report. Without it, reports every instance.
        instance: Option<String>,
    },

    /// Measure installed toolchains in two places and compare with the committed facts.
    ///
    /// The two places must have different system images. Does not use caches or
    /// write anything. Fails when the two places disagree, or when they agree on
    /// something other than the committed facts.
    CheckToolchainFacts {
        /// Instance to check. Without it, checks every instance.
        instance: Option<String>,
        /// Infrastructure on whose worker to measure. Repeat it to name a second
        /// one. With only one, the other place is this computer.
        #[usage(long = "executor", value_name = "NAME")]
        executors: Vec<String>,
    },

    /// List the targets that have a `test` verb.
    Tests,

    /// List the test targets that changed files can affect.
    ///
    /// A test is affected when a changed file is an input of the test or of
    /// something it depends on. A file that is no target's input counts as part
    /// of the nearest package. A change to the root `struo.star`, to a module the
    /// graph uses, or to a file outside every package selects every test.
    AffectedTests {
        /// Changed file, relative to the workspace. Repeat for several. Without
        /// it, lists every test target.
        #[usage(long = "changed-path", value_name = "PATH")]
        changed_paths: Vec<String>,
    },

    /// Print a test plan that `struo test --plan` can run on another computer.
    ///
    /// Save the output of `--format json` as the plan file. The default output
    /// shows only the plan's id and targets.
    ///
    /// The plan divides the selected tests into batches and records the inputs
    /// it was made for. A target is one batch until Struo has found its test
    /// cases, which a complete run of the target does.
    TestPlan {
        /// Changed file, relative to the workspace. Repeat for several. Without
        /// it or `--target`, the plan covers every test target.
        #[usage(long = "changed-path", value_name = "PATH", conflicts = "target")]
        changed_paths: Vec<String>,
        /// Plan this target instead of selecting tests by changed file.
        #[usage(long, conflicts = "changed_paths")]
        target: Option<String>,
        /// Also leave out targets that, by the coverage history of the
        /// infrastructure provider, do not run the changed code. This is an
        /// approximation and can leave out a test that matters. Starts the test
        /// runners to list their tests.
        #[usage(long, conflicts = "target")]
        coverage_selection: bool,
        /// Upload the plan to the infrastructure provider and print a matrix that
        /// divides it over this many CI jobs.
        #[usage(long, value_name = "COUNT")]
        shards: Option<u32>,
        /// Name that the CI jobs of one run share. Defaults to
        /// `TUIST_SHARD_REFERENCE`, or to the CI run.
        #[usage(long, requires = "shards")]
        reference: Option<String>,
    },

    /// Print the results of a target's last test run.
    ///
    /// Reads the saved results, in the `struo.test_results.v1` format, without
    /// loading the graph or running anything.
    TestResults {
        /// Target id, such as `tests/unit`.
        target: String,
        /// Print the status and totals without the test cases.
        #[usage(long)]
        summary_only: bool,
        /// Print only the test case with this exact id. Cannot be combined with
        /// `--summary-only`.
        #[usage(long)]
        case: Option<String>,
        /// Attempt of the test case to print, counted from 1 in the order the
        /// test runner listed them. Defaults to the last. Requires `--case`.
        #[usage(long, allow_negative_numbers)]
        attempt: Option<String>,
    },

    /// List the test cases found in a target's last results.
    ///
    /// When the target can run one case, pass an id from this list to
    /// `struo test --test-unit`. Without results, the list is empty. Run the
    /// whole target once to fill it.
    TestManifest {
        /// Target id, such as `tests/unit`.
        target: String,
    },

    /// List earlier runs of test batches, with how long each took.
    TestAttempts {
        /// Show only the runs of this target id.
        #[usage(long)]
        target: Option<String>,
        /// Show only this many of the newest runs.
        #[usage(long, value_name = "COUNT")]
        limit: Option<usize>,
    },

    /// List evidence: records of what Struo ran, and of review findings.
    ///
    /// By default, lists action results. `struo exec`, `run`, `build`, `lint`,
    /// and `test` write one for each action. It holds the subject, status,
    /// action digest, cache state, and exit code, and the digests of the inputs
    /// and captured output when they are available. For actions of the graph it
    /// also lists each input with its category, label, and digest, without the
    /// values of commands or environment variables. These records are history:
    /// they do not decide what Struo reuses from the cache.
    ///
    /// `--type findings` lists the findings that `struo evidence record` saved.
    /// `--at <REV>` groups them by subject and reviewer, and reports whether the
    /// newest review that applies is fresh, stale, or unknown at that commit.
    Evidence {
        /// What the records are about: a target id, such as `cli`, a target id and
        /// verb, such as `cli:test`, or the action digest of a command that
        /// `struo exec` ran.
        subject: Option<String>,
        /// Show only this many of the newest records, or of the groups when
        /// findings are grouped. Defaults to 100 for findings.
        #[usage(long, value_name = "COUNT")]
        limit: Option<usize>,
        /// Type of record: `action_result` or `findings`.
        #[usage(long = "type", value_name = "TYPE")]
        record_type: Option<String>,
        /// Show only records with this status: `passed` or `failed` for action
        /// results, `open` or `clear` for findings.
        #[usage(long, value_name = "STATUS")]
        status: Option<String>,
        /// Show only findings by this reviewer, as `kind:identity` or only the
        /// identity.
        #[usage(long, value_name = "KIND:IDENTITY")]
        concluded_by: Option<String>,
        /// Report whether findings are still fresh at this commit.
        #[usage(long, value_name = "REV")]
        at: Option<String>,
        /// Show only reviews that are stale or whose freshness is unknown.
        /// Uses `HEAD` unless `--at` names another commit.
        #[usage(long)]
        stale: bool,
        /// List every findings record with its freshness instead of grouping.
        #[usage(long)]
        all: bool,
    },

    /// List loop runs in this workspace, newest first.
    ///
    /// Shows each run's loop, key, status, the reason for that status, latest
    /// commit, and the result of each step.
    LoopRuns {
        /// Show only runs of this loop.
        #[usage(long = "loop", value_name = "LOOP")]
        loop_target: Option<String>,
        /// Show at most this many runs. Defaults to 20.
        #[usage(long, value_name = "COUNT")]
        limit: Option<usize>,
    },

    /// Show the secrets and outbound requests that a loop run's steps used.
    ///
    /// Each record names its step, attempt, and action. Records never include
    /// secret values or URL query strings.
    LoopAudit {
        /// Run id, as `struo query loop-runs` prints it.
        #[usage(value_name = "RUN")]
        run: String,
        /// Show only records of this step.
        #[usage(long, value_name = "STEP")]
        step: Option<String>,
    },

    /// Show the saved report of a `--verify-reproducible` check.
    ///
    /// Does not run the check again.
    Verification {
        /// UUID that the check printed.
        id: String,
    },

    /// Check a proposed target against the schema of its kind.
    ///
    /// Reads `{ "target": { ... } }`. Does not check that its dependencies exist.
    /// `struo query validate-workspace` does that once the target is declared.
    ValidateTarget {
        /// JSON file with the target. Without it, reads standard input.
        #[usage(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },

    /// Check the `# struo` lines of a script, and show what they declare.
    Script {
        /// Script, relative to the workspace.
        path: String,
    },

    /// Check the whole graph: attributes, dependencies, sources, and cycles.
    ValidateWorkspace,

    /// Run a target's actions in a private sandbox to find undeclared files.
    ///
    /// Does not use the action cache. Reports the files an action reads or writes
    /// without declaring them, and how to declare them.
    ValidateActions {
        /// Target id, such as `apps/service/Service`.
        target: String,
        /// Verb whose actions to run.
        #[usage(long, alias = "capability", default = "build")]
        verb: String,
        /// Run only the action at this position, counted from 0.
        #[usage(long)]
        action: Option<usize>,
    },

    /// Check a project's Starlark module before `struo.star` registers it.
    ValidateModule {
        /// Module file, relative to the workspace.
        path: String,
    },
}

impl QueryCmd {
    pub fn surface_path(&self) -> Vec<&'static str> {
        match self {
            Self::Docs { .. } => vec!["docs"],
            Self::Workspace => vec!["workspace"],
            Self::Workflows { .. } => vec!["workflows"],
            Self::Triggers => vec!["triggers"],
            Self::ValidateTrigger { .. } => vec!["validate-trigger"],
            Self::TriggerPlan { .. } => vec!["trigger-plan"],
            Self::Targets { .. } => vec!["targets"],
            Self::Verbs { .. } => vec!["verbs"],
            Self::Schema { .. } => vec!["schema"],
            Self::Example { .. } => vec!["example"],
            Self::TargetKinds { .. } => vec!["target-kinds"],
            Self::ModuleContract => vec!["module-contract"],
            Self::ExternalSource { .. } => vec!["external-source"],
            Self::Target { .. } => vec!["target"],
            Self::GraphFingerprint { .. } => vec!["graph-fingerprint"],
            Self::Artifacts { .. } => vec!["artifacts"],
            Self::GraphRepro { .. } => vec!["graph-repro"],
            Self::ToolchainFacts { .. } => vec!["toolchain-facts"],
            Self::CheckToolchainFacts { .. } => vec!["check-toolchain-facts"],
            Self::Tests => vec!["tests"],
            Self::AffectedTests { .. } => vec!["affected-tests"],
            Self::TestPlan { .. } => vec!["test-plan"],
            Self::TestResults { .. } => vec!["test-results"],
            Self::TestManifest { .. } => vec!["test-manifest"],
            Self::TestAttempts { .. } => vec!["test-attempts"],
            Self::Evidence { .. } => vec!["evidence"],
            Self::LoopRuns { .. } => vec!["loop-runs"],
            Self::LoopAudit { .. } => vec!["loop-audit"],
            Self::Verification { .. } => vec!["verification"],
            Self::ValidateTarget { .. } => vec!["validate-target"],
            Self::Script { .. } => vec!["script"],
            Self::ValidateWorkspace => vec!["validate-workspace"],
            Self::ValidateActions { .. } => vec!["validate-actions"],
            Self::ValidateModule { .. } => vec!["validate-module"],
        }
    }
}
