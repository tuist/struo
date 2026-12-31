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

    /// Describe the configured workspace and graph loading state.
    ///
    /// Reports the exact workspace root, root manifest state, normalized
    /// target operating system and architecture, ordered selection tokens,
    /// loaded packages, target count, graph loading errors, and suggested
    /// discovery or validation calls.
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

    /// List data-only root trigger declarations and their activated snapshot.
    Triggers,

    /// Validate a proposed trigger without evaluating project modules.
    ValidateTrigger {
        /// JSON document containing a trigger. Reads stdin when omitted.
        #[usage(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },

    /// Simulate an event against an activated trigger without executing work.
    TriggerPlan {
        /// Activated trigger id.
        id: String,
        /// JSON event with event, ref, and full revision fields, plus an optional full base revision.
        #[usage(long, value_name = "PATH")]
        file: PathBuf,
    },

    /// List declared graph targets.
    ///
    /// Resolver failures return a non-zero exit status and a structured
    /// diagnostic instead of listing an incomplete graph. A target whose
    /// resolver needs a tool this host lacks is the exception: it stays
    /// listed with its diagnostics, as targetless builds skip it. Use query
    /// validate-workspace to inspect all graph diagnostics.
    Targets {
        /// Show only this target and what it depends on. The path of a script
        /// works too, also when no `struo.star` names it.
        target: Option<String>,

        /// Only include targets with this target kind.
        #[usage(long)]
        kind: Option<String>,
    },

    /// List verbs and output groups for a target.
    #[usage(alias_hidden = "capabilities")]
    Verbs {
        /// Target id, such as `apps/service/Service`.
        target: String,
    },

    /// Inspect a target's artifact verb and portable export contract without building.
    Artifacts { target: String },

    /// Inspect a target kind schema.
    Schema {
        /// Target kind to inspect. Discover names with `struo query target-kinds`.
        kind: String,
    },

    /// Return the files in a target kind starter example.
    ///
    /// The source files, target names, and paths are samples. In a project
    /// that has its own, take the settings and write the target for its
    /// layout. `--format json` includes binary files as `contents_base64`.
    Example {
        /// Target kind that owns the example.
        kind: String,
        /// Example slug from `struo query schema`.
        slug: String,
    },

    /// List target kinds with their one-line docs and example slugs.
    #[usage(alias = "rules")]
    TargetKinds {
        /// Match an ecosystem, target-kind family, or intent against the catalog.
        ///
        /// A family term takes priority over generic intent words. When no family
        /// or kind segment matches, Struo searches docs, examples, and source references.
        #[usage(long, value_name = "TEXT")]
        query: Option<String>,
    },

    /// Return the project-module authoring contract, starters, and result examples.
    ModuleContract,

    /// Fetch public external rule, plugin, or build-system source text.
    ExternalSource {
        /// Public HTTPS address for source code, metadata, or documentation.
        url: String,
        /// Maximum response bytes to return.
        #[usage(long, default = "262144", value_name = "COUNT")]
        max_bytes: usize,
    },

    /// Resolve one target's kind, sources, dependency roles, attributes, and verbs.
    Target {
        /// Target id, such as `packages/core/Core`.
        target: String,
    },

    /// Compute a deterministic, content-addressed digest of the whole graph.
    ///
    /// Folds every target declaration, resolved source contents, the pinned
    /// Mise toolchain (`mise.toml` and `mise.lock`), and the root workspace
    /// manifest into one stable digest with categorized components.
    GraphFingerprint {
        /// Exclude resolved source file contents from the digest.
        #[usage(long)]
        no_sources: bool,
        /// Exclude the Mise toolchain declarations from the digest.
        #[usage(long)]
        no_toolchain: bool,
        /// Exclude the root workspace manifest from the digest.
        #[usage(long)]
        no_manifest: bool,
    },

    /// Export a redacted copy of the workspace's native projects for reproducing graph problems.
    ///
    /// Copies native manifests, lockfiles and committed toolchain facts, reduces
    /// sources a resolver reads to those lines, writes every other project
    /// file as an empty placeholder at the same path,
    /// records the loaded graph or its loading error, and drafts an issue for
    /// the Struo repository with an archive to attach. Nothing is shared.
    /// Review the copied files before opening the issue.
    GraphRepro {
        /// Directory to write. Defaults to `.struo/graph-repro`. An earlier export there is replaced.
        #[usage(long, value_name = "PATH")]
        output: Option<PathBuf>,
    },

    /// Report whether each `toolchain(...)` instance's committed facts are valid.
    ///
    /// Reads files only and never runs a toolchain. Reports each instance as
    /// valid, missing, stale or unsupported, with the command that repairs it.
    ToolchainFacts {
        /// Instance to report. Reports every instance when omitted.
        instance: Option<String>,
    },

    /// Measure installed toolchains on two sources and compare them with their committed facts.
    ///
    /// Bypasses caches, writes nothing, and fails when the two sources
    /// disagree or their record differs from the committed one.
    CheckToolchainFacts {
        /// Instance to check. Checks every instance when omitted.
        instance: Option<String>,
        /// Infrastructure whose executor is one of the two sources. Repeat
        /// for a second; the local host is the other source otherwise.
        #[usage(long = "executor", value_name = "NAME")]
        executors: Vec<String>,
    },

    /// List targets that expose the generic test verb.
    Tests,

    /// List test targets likely affected by changed workspace paths.
    ///
    /// Uses declared target inputs, package ownership, and reverse dependency
    /// traversal. An otherwise unowned path belongs to its nearest package.
    /// The root manifest, configured graph modules, and paths outside every
    /// known package conservatively select every test.
    AffectedTests {
        /// Changed workspace-relative path. Repeat for multiple paths.
        #[usage(long = "changed-path", value_name = "PATH")]
        changed_paths: Vec<String>,
    },

    /// Export a replayable test plan with complete discovery and input bindings.
    TestPlan {
        /// Changed workspace-relative path. Repeat for multiple paths.
        #[usage(long = "changed-path", value_name = "PATH", conflicts = "target")]
        changed_paths: Vec<String>,
        /// Create an explicit plan for this target instead of selecting by changed path.
        #[usage(long, conflicts = "changed_paths")]
        target: Option<String>,
        /// Opt in to approximate whole-target exclusion using coverage history from the infrastructure provider.
        #[usage(long, conflicts = "target")]
        coverage_selection: bool,
        /// Upload the plan to the configured host and emit a CI shard matrix.
        #[usage(long, value_name = "COUNT")]
        shards: Option<u32>,
        /// Hosted execution reference. Defaults to `TUIST_SHARD_REFERENCE` or the CI run.
        #[usage(long, requires = "shards")]
        reference: Option<String>,
    },

    /// Read normalized `struo.test_results.v1` results for a target.
    TestResults {
        /// Target id, such as `tests/unit`.
        target: String,
        /// Return the normalized status and totals without case-level records.
        #[usage(long)]
        summary_only: bool,
        /// Inspect an exact retained case id; conflicts with --summary-only.
        #[usage(long)]
        case: Option<String>,
        /// One-based producer attempt position, requires --case; defaults to the last array element.
        #[usage(long, allow_negative_numbers)]
        attempt: Option<String>,
    },

    /// List stable test units discovered in a target's normalized results.
    TestManifest {
        /// Target identifier, such as `tests/unit`.
        target: String,
    },

    /// List persisted test batch attempts and measured durations.
    TestAttempts {
        /// Only include attempts for this canonical target id.
        #[usage(long)]
        target: Option<String>,
        /// Return only the newest matching attempts.
        #[usage(long, value_name = "COUNT")]
        limit: Option<usize>,
    },

    /// List durable evidence records, optionally filtered by subject.
    ///
    /// Without `--type`, `--at`, or `--stale`, this lists action results.
    /// `--type findings` lists recorded review findings. `--at <REV>` groups
    /// findings by subject and reviewer and reports whether each group's
    /// newest applicable review is fresh, stale, or unknown at that commit;
    /// `--stale` keeps the stale and unknown groups at `HEAD`, and `--all`
    /// lists every record with its freshness instead of grouping.
    ///
    /// Evidence records are provenance for action outcomes. They record
    /// what happened after `struo exec`, `struo run`, `struo build`, `struo lint`,
    /// or `struo test`: the subject, status, action digest, input digest when
    /// available, an input fingerprint manifest for declared graph actions,
    /// cache state, exit code, and captured output digests when available.
    /// Fingerprint components expose only their category, label, and digest,
    /// not raw command or environment values. Evidence is queryable history;
    /// it does not change action-cache reuse rules.
    Evidence {
        /// Subject id, e.g. `cli` or `cli:test`.
        subject: Option<String>,
        /// Return only the newest matching records, or for grouped findings
        /// the first groups. Findings queries default to 100.
        #[usage(long, value_name = "COUNT")]
        limit: Option<usize>,
        /// Record type: `action_result` or `findings`.
        #[usage(long = "type", value_name = "TYPE")]
        record_type: Option<String>,
        /// Status of the chosen type: `passed` or `failed` for action results,
        /// `open` or `clear` for findings.
        #[usage(long, value_name = "STATUS")]
        status: Option<String>,
        /// Findings by this reviewer, as `kind:identity` or a bare identity.
        #[usage(long, value_name = "KIND:IDENTITY")]
        concluded_by: Option<String>,
        /// Report findings freshness at this commit.
        #[usage(long, value_name = "REV")]
        at: Option<String>,
        /// Report only reviews that no longer cover the code, or whose
        /// freshness is unknown. Implies `--at HEAD`.
        #[usage(long)]
        stale: bool,
        /// List every findings record with its freshness instead of grouping.
        #[usage(long)]
        all: bool,
    },

    /// List loop runs in this workspace, newest first.
    ///
    /// Each run reports its loop, key, status, the reason it stopped, its
    /// latest commit, and each step's result.
    LoopRuns {
        /// Only runs of this loop target.
        #[usage(long = "loop", value_name = "LOOP")]
        loop_target: Option<String>,
        /// Return at most this many runs. Defaults to 20.
        #[usage(long, value_name = "COUNT")]
        limit: Option<usize>,
    },

    /// Show what a loop run's steps accessed: secrets and outbound requests,
    /// each attributed to its step, attempt, and action.
    ///
    /// Records never include secret values or URL query strings.
    LoopAudit {
        /// Run id, as `query loop-runs` reports it.
        #[usage(value_name = "RUN")]
        run: String,
        /// Only records from this step.
        #[usage(long, value_name = "STEP")]
        step: Option<String>,
    },

    /// Inspect a retained reproducibility check without executing it again.
    Verification {
        /// Verification UUID printed by a build or script check.
        id: String,
    },

    /// Validate a proposed target against its target kind schema.
    ///
    /// Reads `{ "target": { ... } }` from `--file` or, if omitted,
    /// from stdin.
    ValidateTarget {
        /// Path to a JSON file. When omitted, the JSON document is read from stdin.
        #[usage(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },

    /// Validate and inspect an annotated script contract.
    Script {
        /// Workspace-relative script path.
        path: String,
    },

    /// Validate target schemas, dependency edges, providers, sources, and cycles across the workspace.
    ValidateWorkspace,

    /// Run scripted actions in a private validation sandbox and report filesystem contract repairs.
    ValidateActions {
        /// Target id whose scripted verb should be probed.
        target: String,
        /// Verb to validate.
        #[usage(long, alias = "capability", default = "build")]
        verb: String,
        /// Validate only one zero-based action index.
        #[usage(long)]
        action: Option<usize>,
    },

    /// Validate one project-local Starlark module without registering it.
    ValidateModule {
        /// Workspace-relative module path.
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
