//! Command-line argument parsing and its small helper types.

use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;

use struo_core::{LintSeverity, NetworkPolicy, SandboxMode, WorkspacePath};

mod artifact;
mod auth;
mod cache;
mod edit;
mod evidence;
mod loops;
mod query;
mod runtime;
mod toolchain;

pub use artifact::ArtifactCmd;
pub use auth::AuthCmd;
pub use cache::OutputDigest;
pub use cache::{CacheActionCmd, CacheBlobCmd, CacheCmd};
pub use cache::{CacheSize, DEFAULT_CACHE_SIZE_CAP_BYTES};
pub use edit::EditCmd;
pub use evidence::EvidenceCmd;
pub use loops::LoopCmd;
pub use query::QueryCmd;
pub use runtime::RuntimeCmd;
pub use toolchain::ToolchainCmd;

/// Workspace-relative directory holding Struo's CAS, action results,
/// runtime state, and action results. Hidden so VCS and editors ignore
/// it by default.
pub const CACHE_DIR: &str = ".struo";

/// Output format for verbs that emit Struo's own structured data
/// (`cache stats`, `run`, `exec` trailers). `human` is the
/// readable default; `json` and `toon` let agents and scripts consume
/// output without scraping prose.
#[derive(Copy, Clone, Debug, usage_rs::ValueEnum, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Human,
    Json,
    Toon,
}

/// When to emit ANSI color escapes in human-mode output. `auto`
/// respects TTY detection and the standard `NO_COLOR`,
/// `CLICOLOR_FORCE`, and `TERM=dumb` environment variables; `always`
/// forces color even when piped; `never` suppresses it entirely.
#[derive(Copy, Clone, Debug, usage_rs::ValueEnum, Default, PartialEq, Eq)]
pub enum ColorChoice {
    #[default]
    Auto,
    Always,
    Never,
}

/// Whether to emit terminal status, hyperlinks, and synchronized redraws.
#[derive(Copy, Clone, Debug, usage_rs::ValueEnum, Default, PartialEq, Eq)]
pub enum TerminalControls {
    #[default]
    Auto,
    Never,
}

/// Output policy passed to command handlers. Bundles the chosen
/// [`Format`] with the global `--quiet`, `--color`, and `--verbose`
/// flags so commands have one argument to consult instead of four.
/// Cheap to copy.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub format: Format,
    /// When true, suppress human-mode success and progress trailers.
    /// Errors and the structured
    /// envelope of `--format json`/`toon` are never suppressed.
    pub quiet: bool,
    /// When and how to emit ANSI color escapes.
    pub color: ColorChoice,
    pub terminal_controls: TerminalControls,
    /// Repeat count of the `-v/--verbose` flag. In human mode the
    /// terminal reporter treats `>=1` as "show completed actions and a
    /// short tail of captured output on every target" and `>=2` as "stream all
    /// captured output live". Values `>=1` also raise the tracing
    /// stderr filter (see `logging::init`), which is unchanged.
    pub verbose: u8,
}

impl Output {
    #[must_use]
    pub fn new(format: Format, quiet: bool) -> Self {
        Self {
            format,
            quiet,
            color: ColorChoice::default(),
            terminal_controls: TerminalControls::default(),
            verbose: 0,
        }
    }

    #[must_use]
    pub fn with_color(mut self, color: ColorChoice) -> Self {
        self.color = color;
        self
    }

    #[must_use]
    pub fn with_terminal_controls(mut self, controls: TerminalControls) -> Self {
        self.terminal_controls = controls;
        self
    }

    #[must_use]
    pub fn with_verbose(mut self, verbose: u8) -> Self {
        self.verbose = verbose;
        self
    }

    /// Whether human-mode progress and success trailers should print.
    /// Always false in non-human formats, since those don't produce
    /// trailers in the first place; combining the checks here keeps
    /// call sites readable.
    #[must_use]
    pub fn show_human_trailers(self) -> bool {
        self.format == Format::Human && !self.quiet
    }

    /// Print a progress note on stderr, where it stays apart from a wrapped
    /// command's stdout.
    pub fn note(self, message: &str) {
        if self.show_human_trailers() {
            eprintln!("struo: {message}");
        }
    }
}

/// Release pipeline sets `STRUO_VERSION` at build time so the binary
/// reports the actual release tag rather than the pre-1.0 root package
/// version. Falls back to the Cargo version for local dev builds.
pub const CLI_VERSION: &str = match option_env!("STRUO_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// Map a subprocess exit code to a command-line interface [`ExitCode`].
///
/// `Command::status().code()` returns `None` when the child was killed
/// by a signal; we surface that as 255 (the lowest 8 bits of -1) which
/// is what most build tools do. We do not attempt the shell convention
/// of `128 + signo` since we don't have the signal number on stable
/// Rust without `std::os::unix`-specific code, and pretending otherwise
/// would be misleading.
pub fn exit_from(code: i32) -> ExitCode {
    let clamped = u8::try_from(code & 0xff).unwrap_or(1);
    ExitCode::from(clamped)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryLimit(u64);

impl MemoryLimit {
    pub const fn bytes(self) -> u64 {
        self.0
    }
}

impl FromStr for MemoryLimit {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        parse_byte_size(raw).map(Self)
    }
}

#[derive(Debug)]
pub struct EnvironmentAssignment(String, String);

impl EnvironmentAssignment {
    pub fn into_inner(self) -> (String, String) {
        (self.0, self.1)
    }
}

impl FromStr for EnvironmentAssignment {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let (key, value) = raw
            .split_once('=')
            .ok_or_else(|| format!("expected KEY=VALUE, got `{raw}`"))?;
        Ok(Self(key.to_string(), value.to_string()))
    }
}

#[derive(usage_rs::Cli)]
#[usage(
    bin = "struo",
    version = CLI_VERSION,
    about = "Run a project's builds, tests, and scripts, and reuse the results that still hold",
    arg_required_else_help = true,
    unknown_flags = "error",
    args_override_self = false
)]
pub struct Cli {
    /// Project root. Defaults to the current directory. Struo keeps a project's
    /// outputs and records in `<project>/.struo/`.
    #[usage(short = 'C', long = "directory", global = true, value_name = "DIR")]
    pub directory: Option<PathBuf>,

    /// Output format for what Struo itself prints, such as results and the
    /// answers of `struo query`. `json` and `toon` are for scripts and agents.
    #[usage(long, global = true, value_enum, default = "human")]
    pub format: Format,

    /// Print more. `-v` lists finished actions with the end of their output,
    /// and `-vv` streams all output. Also raises the log level to info, debug,
    /// then trace with `-vvv`, unless `RUST_LOG` sets it.
    #[usage(short, long, count, global = true)]
    pub verbose: u8,

    /// Hide progress and success messages. Errors and `json` or `toon` results
    /// still print.
    #[usage(short = 'q', long, global = true)]
    pub quiet: bool,

    /// When to color human output. `auto` colors it in a terminal and honors
    /// `NO_COLOR`, `CLICOLOR_FORCE`, and `TERM=dumb`.
    #[usage(long, global = true, value_enum, default = "auto")]
    pub color: ColorChoice,

    /// Live status, clickable links, and redraws. `auto` turns them on in an
    /// interactive terminal with human output, except in CI or with
    /// `TERM=dumb`. `never` turns them off and leaves color alone.
    #[usage(long, global = true, value_enum, default = "auto")]
    pub terminal_controls: TerminalControls,

    /// Play a soft note when work starts and as each action completes, and a
    /// chord when the command finishes. Has no effect without an audio device.
    #[usage(long, global = true)]
    pub sound: bool,

    /// Print this command's subcommands, options, and arguments as a tree.
    #[usage(long, global = true)]
    pub list: bool,

    /// Memory that local actions may reserve together, such as `8GiB`.
    /// Defaults to two thirds of the memory visible to the host or container.
    #[usage(long, global = true, value_name = "SIZE")]
    pub memory_limit: Option<MemoryLimit>,

    /// CPU slots that local actions may use together, including nested test batches.
    /// Defaults to the CPU capacity visible to the host or container.
    #[usage(long, global = true, value_name = "COUNT")]
    pub cpu_limit: Option<std::num::NonZeroUsize>,

    #[usage(subcommand)]
    pub command: Option<Cmd>,
}

#[derive(usage_rs::Subcommands)]
pub enum Cmd {
    /// Build a target.
    ///
    /// Builds the target's dependencies first, then the target. Work whose
    /// inputs have not changed reuses its earlier outputs. Most targets write
    /// to `<workspace>/.struo/out/<target>/`. `struo query targets` lists the
    /// ids you can pass.
    ///
    /// Without a target, Struo builds the targets it found in your own
    /// projects, in id order, and stops at the first failure. That can leave
    /// out a target that only `struo.star` declares: name it, or pass `--all`.
    Build {
        /// How local commands are kept apart from the workspace: `off`, `inputs`
        /// (they see only their declared inputs), `copied-inputs` (the same,
        /// with copies instead of links), or `read-only-workspace` (they can
        /// write only to a private directory).
        #[usage(long, default = "off")]
        sandbox: SandboxMode,

        /// Run the build's commands on a compute provider. The tools Struo finds
        /// while it reads the graph must match the provider's environment.
        #[usage(long, conflicts = "verify_reproducible")]
        remote: bool,

        /// Compute provider for `--remote`. Defaults to the configured execution provider.
        #[usage(long, value_name = "PROVIDER", requires = "remote")]
        compute: Option<String>,

        /// With `--remote`, plan the work on this computer even when `struo.star`
        /// names an orchestrator, a small machine next to the remote workers.
        #[usage(long, requires = "remote")]
        no_orchestrator: bool,

        /// Build twice, each time in a private copy of the workspace with an
        /// empty local Struo cache, then compare outputs and logs and keep a
        /// report. Host services and external side effects are not isolated.
        #[usage(long)]
        verify_reproducible: bool,

        /// Change the configuration. Keys are `os`, `arch`, `token` (repeatable),
        /// `platform`, and the flags that the root `struo.star` declares.
        /// Targets that use `select` follow the new values, and outputs for
        /// different values are kept apart.
        #[usage(long, value_name = "KEY=VALUE")]
        config: Vec<String>,

        /// Build every target that exposes `build`, including those that only
        /// `struo.star` declares and those of vendored dependencies.
        #[usage(long, conflicts = "target")]
        all: bool,

        /// Add the complete graph of this build to the result. Requires a target
        /// and `--format json`. Fails if part of the graph is still unresolved.
        #[usage(long, requires = "target", conflicts = "verify_reproducible")]
        graph_inventory: bool,

        /// Add source paths to the graph inventory.
        #[usage(long, requires = "graph_inventory")]
        graph_inventory_srcs: bool,

        /// Add this attribute to the graph inventory. Repeat for several.
        #[usage(
            long = "graph-inventory-attr",
            value_name = "KEY",
            requires = "graph_inventory"
        )]
        graph_inventory_attrs: Vec<String>,

        /// Target id, such as `services/api/Api` or `./Api`.
        target: Option<String>,
    },

    /// Export or publish a target's artifacts as immutable packages.
    Artifact {
        #[usage(subcommand)]
        cmd: Option<ArtifactCmd>,
    },

    /// Run a target's static analysis.
    ///
    /// Runs the target's `lint` verb and reports its findings in the same
    /// format whichever analyzer produced them. Fails when a finding is at
    /// least as severe as `--fail-on`.
    ///
    /// Without a target, Struo lints the targets it found in your own
    /// projects, and goes on to the next target after one with findings. That
    /// can leave out a target that only `struo.star` declares: name it, or
    /// pass `--all`.
    Lint {
        /// How local commands are kept apart from the workspace: `off`, `inputs`
        /// (they see only their declared inputs), `copied-inputs` (the same,
        /// with copies instead of links), or `read-only-workspace` (they can
        /// write only to a private directory).
        #[usage(long, default = "off")]
        sandbox: SandboxMode,

        /// Change the configuration. Takes the same keys as `struo build --config`.
        #[usage(long, value_name = "KEY=VALUE")]
        config: Vec<String>,

        /// Lowest severity that makes this command fail: `none` (any finding),
        /// `note`, `warning`, or `error`.
        #[usage(long, default = "warning")]
        fail_on: LintSeverity,

        /// Lint every target that exposes `lint`, including those that only
        /// `struo.star` declares and those of your dependencies.
        #[usage(long, conflicts = "target")]
        all: bool,

        /// Target id, such as `quality/python` or `./python`.
        target: Option<String>,
    },

    /// Run a target, a loop, or an activated trigger.
    ///
    /// Runs the target's `run` verb. If the target is a `loop`, starts or
    /// continues a run of it: pass its inputs with `--input`, because the
    /// other options do not apply. With `--trigger` and `--event`, does the
    /// work of an activated trigger on this machine, such as a CI worker.
    Run {
        /// Id of the activated trigger to run for `--event`. Cannot be combined
        /// with a target.
        #[usage(
            long,
            value_name = "ID",
            requires = "event",
            conflicts(
                "target",
                "arguments",
                "config",
                "sandbox",
                "visible",
                "runtime_rpc",
                "runtime_rpc_socket",
                "remote",
                "compute"
            )
        )]
        trigger: Option<String>,

        /// JSON file with the event to run a trigger or a target for: `event`,
        /// `ref`, the full `revision`, and an optional full `base` revision.
        /// Struo does not check where the event came from.
        #[usage(long, value_name = "PATH")]
        event: Option<PathBuf>,

        /// Input to a `loop` target as `name=value`, where the value is JSON,
        /// `@path` to a JSON file, or a string. Repeat for each input.
        #[usage(
            long,
            value_name = "NAME=VALUE",
            requires = "target",
            conflicts("trigger")
        )]
        input: Vec<String>,

        /// How local commands are kept apart from the workspace: `off` (the
        /// default), `inputs` (they see only their declared inputs),
        /// `copied-inputs` (the same, with copies instead of links), or
        /// `read-only-workspace` (they can write only to a private directory).
        #[usage(long)]
        sandbox: Option<SandboxMode>,

        /// Change the configuration. Takes the same keys as `struo build --config`.
        #[usage(long, value_name = "KEY=VALUE")]
        config: Vec<String>,

        /// Open a visible interface, such as a window, if the target kind
        /// supports one.
        #[usage(long)]
        visible: bool,

        /// Open a local JSON-RPC socket that other programs can use to control
        /// this run.
        #[usage(long)]
        runtime_rpc: bool,

        /// Path of the `--runtime-rpc` socket. Defaults to
        /// `.struo/runtime/<session>/control.sock`.
        #[usage(long)]
        runtime_rpc_socket: Option<PathBuf>,

        /// Run the target's action on a compute provider.
        #[usage(long)]
        remote: bool,

        /// Compute provider for `--remote`. Defaults to the configured execution provider.
        #[usage(long, value_name = "PROVIDER")]
        compute: Option<String>,

        /// Target id, such as `examples/hello/hello` or `./hello`.
        target: Option<String>,

        /// Arguments for the target. Their meaning depends on its target kind.
        #[usage(double_dash = "required", value_name = "ARG")]
        arguments: Vec<String>,
    },

    /// Test one target, all of them, or those a change can affect.
    ///
    /// Builds what the tests need, then runs them. Whether an unchanged test
    /// runs again or reuses its earlier result depends on its target kind.
    /// Without a target or a selection option, Struo runs the tests it found
    /// in your own projects.
    ///
    /// `--all` and `--changed-path` divide the selected tests into batches and
    /// start the ones that took longest in earlier runs first. `--jobs` limits
    /// how many batches run at once. It does not change what a batch contains
    /// or its ID.
    Test {
        /// How local commands are kept apart from the workspace: `off`, `inputs`
        /// (they see only their declared inputs), `copied-inputs` (the same,
        /// with copies instead of links), or `read-only-workspace` (they can
        /// write only to a private directory).
        #[usage(long, default = "off")]
        sandbox: SandboxMode,

        /// Run the tests, and the builds they need, on a compute provider.
        #[usage(long)]
        remote: bool,

        /// Compute provider for `--remote`. Defaults to the configured execution provider.
        #[usage(long, value_name = "PROVIDER", requires = "remote")]
        compute: Option<String>,

        /// With `--remote`, plan the work on this computer even when `struo.star`
        /// names an orchestrator, a small machine next to the remote workers.
        #[usage(long, requires = "remote")]
        no_orchestrator: bool,

        #[usage(long, hide = true, conflicts("remote", "compute", "config"))]
        internal_test_configuration: Option<PathBuf>,

        /// Change the configuration. Takes the same keys as `struo build --config`.
        #[usage(long, value_name = "KEY=VALUE")]
        config: Vec<String>,

        /// Maximum number of test batches to run at once. Defaults to the
        /// number of CPUs, or fewer when the memory budget is too small for
        /// that many, and cannot go above that default.
        #[usage(short = 'j', long, value_name = "COUNT")]
        jobs: Option<usize>,

        /// Record what each test covers and send that to the configured
        /// infrastructure provider, for `--coverage-selection` to use later.
        #[usage(
            long,
            conflicts("plan", "shard_plan", "test_unit", "test_batch", "batch_test_units")
        )]
        coverage_report: bool,

        /// Run one shard of the plan with this UUID, which
        /// `struo query test-plan --shards` uploaded, and report its results.
        /// Defaults to `TUIST_SHARD_PLAN_ID`.
        #[usage(
            long,
            value_name = "UUID",
            env = "TUIST_SHARD_PLAN_ID",
            conflicts(
                "plan",
                "target",
                "all",
                "changed_paths",
                "test_unit",
                "test_batch",
                "batch_test_units",
                "test_batch_id",
                "config"
            )
        )]
        shard_plan: Option<String>,

        /// Which shard to run, counting from zero. Defaults to
        /// `TUIST_SHARD_INDEX`.
        #[usage(long, requires = "shard_plan")]
        shard_index: Option<u32>,

        /// Attempt number, counting from one. Raise it each time you repeat a
        /// shard. Defaults to `TUIST_SHARD_ATTEMPT` or the CI attempt.
        #[usage(long, requires = "shard_plan")]
        shard_attempt: Option<u32>,

        /// Revision of the report within this attempt. Raise it to replace a
        /// report that was already sent.
        #[usage(long, requires = "shard_plan", default = "0")]
        shard_report_revision: u32,

        /// Run a plan saved from `struo query test-plan --format json`.
        #[usage(
            long,
            value_name = "FILE",
            conflicts(
                "target",
                "all",
                "changed_paths",
                "test_unit",
                "test_batch",
                "batch_test_units",
                "test_batch_id",
                "config"
            )
        )]
        plan: Option<PathBuf>,

        /// ID of a batch of `--plan` to run. Repeat for several.
        #[usage(long = "batch", value_name = "ID", requires = "plan")]
        batches: Vec<String>,

        /// UUID of the external test report group that this run's diagnostics
        /// belong to. Requires `--plan` and `--partition-index`.
        #[usage(long, value_name = "UUID", requires("plan", "partition_index"))]
        external_group: Option<String>,

        /// Index, counting from zero, of this part of the work that an external
        /// CI coordinator divided. The coordinator owns the report.
        #[usage(long, requires = "external_group")]
        partition_index: Option<u32>,

        #[usage(long, hide = true, requires = "plan")]
        internal_test_batch: bool,

        /// Run every test target Struo finds.
        #[usage(long, conflicts("target", "changed_paths", "test_unit"))]
        all: bool,

        /// Run the tests that a change to this path can affect. The path is
        /// relative to the workspace. Repeat for several. Cannot be combined
        /// with a target.
        #[usage(long = "changed-path", value_name = "PATH", conflicts = "target")]
        changed_paths: Vec<String>,

        /// Skip selected tests when the coverage that the infrastructure provider
        /// keeps shows that the change cannot affect them. With `--all`, the
        /// change is everything since the nearest baseline. The selection is
        /// approximate.
        #[usage(long, conflicts("target", "coverage_report", "plan", "shard_plan"))]
        coverage_selection: bool,

        /// Run one unit of the target, by its ID from
        /// `struo query test-manifest`. Fails before running anything when the
        /// manifest lacks the unit or the target cannot run single units.
        #[usage(
            long = "test-unit",
            value_name = "UNIT",
            requires = "target",
            conflicts("changed_paths", "all", "batch_test_units", "test_batch")
        )]
        test_unit: Option<String>,

        /// Run one batch of the target's current plan, by its ID from
        /// `struo query test-plan --target <target> --format json`.
        #[usage(
            long = "test-batch",
            value_name = "ID",
            requires = "target",
            conflicts("test_unit", "all", "changed_paths", "batch_test_units")
        )]
        test_batch: Option<String>,

        #[usage(
            long = "batch-test-unit",
            hide = true,
            requires = "target",
            conflicts = "test_unit"
        )]
        batch_test_units: Vec<String>,

        #[usage(long, hide = true, requires = "batch_test_units")]
        test_batch_id: Option<String>,

        /// Target id, such as `tests/unit` or `./unit`.
        target: Option<String>,
    },

    /// Run a command, or reuse its saved result.
    ///
    /// The saved output and exit code are reused when the command line, the
    /// variables passed with `-e`, the working directory, the timeout, and the
    /// sandbox and network settings are all the same. Struo does not notice
    /// changes in the files that a plain command reads.
    ///
    /// To declare those files, run a script with `# struo` lines. Struo follows
    /// those lines when you pass `--script`, or when the command has the form
    /// `<runtime> <script> [args...]` and the script contains them.
    Exec {
        /// How the command is kept apart from the workspace: `off`, `inputs`
        /// (it sees only its declared inputs), `copied-inputs` (the same, with
        /// copies instead of links), or `read-only-workspace` (it can write
        /// only to a private directory).
        #[usage(long, default = "off")]
        sandbox: SandboxMode,

        /// Read the command as `<runtime> <script> [args...]` and follow the
        /// script's `# struo` lines, as in
        /// `struo exec --script -- bash scripts/build.sh`. A script can also
        /// start itself this way with the first line
        /// `#!/usr/bin/env -S struo exec -- bash`.
        #[usage(long)]
        script: bool,

        /// Environment variable for the command, as `KEY=VALUE`. Repeat for
        /// several. Not for secrets: a value the command prints is saved in
        /// the cache.
        #[usage(short = 'e')]
        env: Vec<EnvironmentAssignment>,

        /// Working directory inside the project, relative to its root.
        #[usage(long)]
        cwd: Option<WorkspacePath>,

        /// Time limit in milliseconds. Struo kills a command that exceeds it.
        #[usage(long, value_name = "MS")]
        timeout_ms: Option<u64>,

        /// Also save and reuse results with a non-zero exit code. Without this,
        /// a command that failed runs again.
        #[usage(long)]
        cache_failures: bool,

        /// Run twice, each time in a private copy of the workspace with an empty
        /// local Struo cache, including the script's dependencies and
        /// fingerprints. Keeps both results and compares declared outputs
        /// separately from logs. Host services and external side effects are
        /// not isolated.
        #[usage(long)]
        verify_reproducible: bool,

        /// Run the command on a compute provider.
        #[usage(long)]
        remote: bool,

        /// Whether the command may reach the network: `unrestricted` or `deny`.
        /// `deny` blocks network sockets, including loopback, but not local
        /// Unix sockets. A computer that cannot block them refuses to run the
        /// command.
        #[usage(long, default = "unrestricted")]
        network: NetworkPolicy,

        /// Compute provider for `--remote`. Defaults to the configured execution provider.
        #[usage(long, value_name = "PROVIDER")]
        compute: Option<String>,

        /// Run the command on the orchestrator, a small machine next to the
        /// remote workers, in a copy of this Git worktree. Uncommitted and
        /// untracked files are sent, ignored files are not. The machine is
        /// kept for the next run, which sends only what changed.
        #[usage(long, conflicts("remote", "script", "verify_reproducible"))]
        orchestrator: bool,

        /// With `--orchestrator`, file or directory to bring back after the
        /// command, relative to the project root. Repeat for several.
        #[usage(long, value_name = "PATH", requires = "orchestrator")]
        copy_back: Vec<String>,

        /// With `--orchestrator`, untracked file to send although it looks like a
        /// credential. Repeat for several.
        #[usage(long, value_name = "PATH", requires = "orchestrator")]
        send: Vec<String>,

        /// With `--orchestrator`, delete the machine when the command ends.
        #[usage(long, requires = "orchestrator")]
        delete_orchestrator: bool,

        /// Command and its arguments. Put `--` before it, so that Struo does not
        /// read its options as its own.
        #[usage(trailing_var_arg = true)]
        argv: Vec<String>,
    },

    /// Inspect, clean, or serve the cache, and read or write its entries.
    ///
    /// The cache holds two kinds of entries. A blob is a sequence of bytes,
    /// stored under the digest of its content. An action result records the
    /// exit code, output streams, and output files of a command, stored under
    /// the digest of its inputs. `cache blob` and `cache action` give other
    /// tools and scripts direct access to both.
    Cache {
        #[usage(subcommand)]
        cmd: Option<CacheCmd>,
    },

    /// Sign in to or out of an infrastructure provider.
    ///
    /// The session stays on this computer until you sign out. `tuist` needs no
    /// configuration. Other providers need an `infrastructure(...)` entry in
    /// the root `struo.star` or in your user configuration.
    Auth {
        #[usage(subcommand)]
        cmd: Option<AuthCmd>,
    },

    /// Record review findings and move them between checkouts.
    ///
    /// Each record keeps the findings of a review together with the code it
    /// covered. `struo query evidence --stale` uses that to report the reviews
    /// whose files have changed since.
    Evidence {
        #[usage(subcommand)]
        cmd: Option<EvidenceCmd>,
    },

    /// Answer, approve, and rebase loop runs, or run loops on a server.
    ///
    /// `struo run <loop>` starts or continues a run on this computer.
    /// `struo query loop-runs` and `struo query loop-audit` inspect runs.
    Loop {
        #[usage(subcommand)]
        cmd: Option<LoopCmd>,
    },

    /// Connect this workspace to a project at an infrastructure provider.
    ///
    /// Selects the project, or creates it with `--create`, and writes the
    /// connection to the root `struo.star` with `infrastructure(...)` and
    /// `use_infrastructure(cache = ...)`.
    Connect {
        /// Provider reference, the same as for `struo auth login`.
        #[usage(long)]
        provider: String,

        /// Account or organization that owns the project.
        #[usage(long)]
        account: Option<String>,

        /// Project handle. Defaults to the workspace directory name when
        /// `--create` is set.
        #[usage(long)]
        project: Option<String>,

        /// Create the project if it does not exist.
        #[usage(long)]
        create: bool,

        /// Print the connection without writing `struo.star`.
        #[usage(long)]
        dry_run: bool,
    },

    /// Inspect the tools that the project's `mise.toml` pins.
    ///
    /// The fingerprint it prints changes when a tool, its version, the
    /// platform, or the `[env]` table changes. Compare it between two machines
    /// to rule out a tool difference as the cause of a cache miss.
    Toolchain {
        #[usage(subcommand)]
        cmd: Option<ToolchainCmd>,
    },

    /// Ask about targets, target kinds, tests, and past runs.
    ///
    /// Each subcommand answers one question. To ask one of your own about the
    /// graph, pass a `MATCH ... RETURN ...` expression instead. Add
    /// `--format json` or `--format toon` to get any answer as data.
    ///
    /// ## Query Expressions
    ///
    /// An expression is written in a read-only subset of the Cypher query
    /// language. It has one `MATCH` pattern, optional `WHERE` predicates joined
    /// with `AND` and `OR`, and a `RETURN` list of the properties to print.
    /// Quote it so that the shell passes it on unchanged.
    ///
    /// ```sh
    /// struo query 'MATCH (app:Target {id: "services/api/Api"})-[:DEPENDS_ON*]->(dep:Target) RETURN dep.id, dep.kind'
    /// struo query 'MATCH (t:Target)-[:EXPOSES]->(c:Verb {name: "test"}) RETURN t.id'
    /// struo query 'MATCH (t:Target) WHERE t.visibility CONTAINS "public" OR t.attrs.tier IN ["core", "shared"] RETURN t.id, t.attrs.tier'
    /// ```
    ///
    /// The labels are `Target`, `Verb`, and `Provider`, written after a colon
    /// as in `(t:Target)`. Without the colon, `(Target)` matches any node and
    /// names it `Target`. The relationships are `DEPENDS_ON`, `EXPOSES`, and
    /// `EMITS`. Add `*` to follow one through any number of steps, as in
    /// `[:DEPENDS_ON*]`.
    ///
    /// Predicates can use `=`, `<>`, `CONTAINS`, `IN`, `STARTS WITH`, and
    /// `ENDS WITH`. `CONTAINS` looks for a substring in a string or a member in
    /// an array. `IN` checks whether an array literal has the value. A property
    /// path can reach into nested maps, as in `t.attrs.bundle_id`.
    ///
    /// Strings take single or double quotes and the escapes `\n`, `\r`, `\t`,
    /// `\\`, `\"`, and `\'`. Other escapes, including Unicode ones, are errors.
    #[usage(verbatim_doc_comment)]
    Query {
        /// Query expression, in quotes.
        #[usage(value_name = "QUERY")]
        expression: Option<String>,
        #[usage(subcommand)]
        cmd: Option<QueryCmd>,
    },

    /// Run a target in the background, then follow or stop it.
    ///
    /// `runtime start` returns at once and prints a session id for the other
    /// subcommands. Struo keeps the output and status of each session in
    /// `<workspace>/.struo/runtime/<session>/`.
    Runtime {
        #[usage(subcommand)]
        cmd: Option<RuntimeCmd>,
    },

    /// Pin the versions of dependencies and tools in `struo.lock/`.
    ///
    /// Covers the crates of Cargo workspaces and the tools that `struo.star`
    /// declares, with one small file for each. Builds then use only those
    /// versions, and stop when the manifests ask for something else.
    ///
    /// Without options, `struo lock` keeps every pin the manifests still
    /// accept, adds what is missing, removes what is unused, and prints each
    /// change. The first run takes its versions from an existing native
    /// lockfile.
    Lock {
        /// Move pins to the newest versions the manifests accept: the named
        /// packages, or every package when none is named.
        #[usage(long, conflicts = "check")]
        update: bool,

        /// Write nothing, and fail when `struo lock` would change a file.
        #[usage(long)]
        check: bool,

        /// Package or tool to update, such as `serde` or `serde@1.0.228`.
        /// Requires `--update`.
        #[usage(value_name = "NAME[@VERSION]", requires = "update")]
        packages: Vec<String>,
    },

    /// Change targets, triggers, toolchains, and source files from a program.
    ///
    /// These commands take structured input and check it before they write. An
    /// edit of `struo.star` that fails leaves the file as it was.
    Edit {
        #[usage(subcommand)]
        cmd: Option<EditCmd>,
    },

    /// Run an `xcodebuild` command, through Struo when it can.
    ///
    /// Struo does the work of the builds it supports. Every other command runs
    /// the installed `xcodebuild` with the same arguments.
    /// `STRUO_XCODEBUILD_PATH` chooses which one.
    #[usage(name = "xcodebuild")]
    Compatibility {
        /// Arguments of the `xcodebuild` command. Put `--` before them.
        #[usage(trailing_var_arg = true, value_name = "ARG")]
        argv: Vec<String>,
    },

    /// Run a `swift` command, through Struo when it can.
    ///
    /// Struo does the work of the `swift build` and `swift test` commands it
    /// supports. Every other command runs the installed `swift` with the same
    /// arguments. `STRUO_SWIFT_PATH` chooses which one.
    #[usage(name = "swift")]
    PackageCompatibility {
        /// Arguments of the `swift` command. Put `--` before them.
        #[usage(trailing_var_arg = true, value_name = "ARG")]
        argv: Vec<String>,
    },

    /// Run a `bazel` command, through Struo when it can.
    ///
    /// Struo does the work of the `bazel build` and `bazel test` commands it
    /// supports. Every other command runs the installed `bazel` with the same
    /// arguments. `STRUO_BAZEL_PATH` chooses which one.
    #[usage(name = "bazel")]
    BazelCompatibility {
        /// Arguments of the `bazel` command. Put `--` before them.
        #[usage(trailing_var_arg = true, value_name = "ARG")]
        argv: Vec<String>,
    },

    /// Run a `cargo` command, through Struo when it can.
    ///
    /// Struo does the work of the `cargo build` and `cargo test` commands it
    /// supports. Every other command runs the installed `cargo` with the same
    /// arguments. `STRUO_CARGO_PATH` chooses which one.
    #[usage(name = "cargo")]
    CrateCompatibility {
        /// Arguments of the `cargo` command. Put `--` before them.
        #[usage(trailing_var_arg = true, value_name = "ARG")]
        argv: Vec<String>,
    },

    /// Give a coding agent Struo's tools over the Model Context Protocol.
    ///
    /// The agent starts this command and talks to it over standard input and
    /// output. By default it gets the tools that inspect and validate. With
    /// `--allow-run`, it also gets those that edit `struo.star` and that
    /// build, test, run, and publish.
    Mcp {
        /// Workspace the tools work in. Defaults to the global `--directory`
        /// option, or else the current directory.
        #[usage(long, value_name = "DIR")]
        workspace: Option<PathBuf>,

        /// Also offer the tools that change files or run commands.
        #[usage(long)]
        allow_run: bool,
    },

    /// Internal: emit the markdown CLI reference into `out`. Hidden
    /// from `--help` because it is a documentation build hook, not a
    /// user-facing verb. Drives `docs/reference/cli/*.md` so the
    /// website's flag and synopsis sections never drift from the
    /// real command declarations.
    #[usage(hide = true)]
    Reference {
        /// Directory to emit per-subcommand markdown files into.
        #[usage(long, value_name = "DIR")]
        out: PathBuf,
    },

    #[usage(name = "__change-tracker", hide = true)]
    ChangeTracker,

    #[usage(name = "__cache-gc", hide = true)]
    CacheRetention,

    #[usage(name = "__warm-up", hide = true)]
    WarmUp,

    #[usage(name = "__orchestrator-collect", hide = true)]
    OrchestratorCollect {
        #[usage(long)]
        root: PathBuf,
        #[usage(long)]
        have: Option<String>,
    },

    #[usage(name = "__orchestrator-receive", hide = true)]
    OrchestratorReceive {
        #[usage(long)]
        archive: Option<PathBuf>,
        #[usage(long)]
        root: PathBuf,
        #[usage(long)]
        nonce: String,
        #[usage(trailing_var_arg = true)]
        argv: Vec<String>,
    },
}

/// A compatibility invocation that preserves an established build-tool
/// command while routing equivalent requests through Struo.
pub enum CompatibilityInvocation {
    Xcodebuild(Vec<String>),
    Swift(Vec<String>),
    Bazel(Vec<String>),
    Cargo(Vec<String>),
}

impl Cli {
    pub fn surface_path(&self) -> Vec<&'static str> {
        self.command
            .as_ref()
            .map_or_else(Vec::new, Cmd::surface_path)
    }

    pub fn incomplete_command_help_path(&self) -> Option<&'static [&'static str]> {
        if self.list {
            return None;
        }

        match self.command.as_ref()? {
            Cmd::Run {
                target: None,
                trigger: None,
                ..
            } => Some(&["run"]),
            Cmd::Exec { argv, .. } if argv.is_empty() => Some(&["exec"]),
            Cmd::Cache { cmd: None } => Some(&["cache"]),
            Cmd::Cache {
                cmd: Some(CacheCmd::Blob { cmd: None }),
            } => Some(&["cache", "blob"]),
            Cmd::Cache {
                cmd: Some(CacheCmd::Action { cmd: None }),
            } => Some(&["cache", "action"]),
            Cmd::Auth { cmd: None } => Some(&["auth"]),
            Cmd::Evidence { cmd: None } => Some(&["evidence"]),
            Cmd::Loop { cmd: None } => Some(&["loop"]),
            Cmd::Artifact { cmd: None } => Some(&["artifact"]),
            Cmd::Toolchain { cmd: None } => Some(&["toolchain"]),
            Cmd::Query {
                expression: None,
                cmd: None,
            } => Some(&["query"]),
            Cmd::Runtime { cmd: None } => Some(&["runtime"]),
            Cmd::Runtime {
                cmd: Some(RuntimeCmd::Start { target: None }),
            } => Some(&["runtime", "start"]),
            Cmd::Edit { cmd: None } => Some(&["edit"]),
            _ => None,
        }
    }
}

impl Cmd {
    pub fn compatibility(&self) -> Option<CompatibilityInvocation> {
        match self {
            Self::Compatibility { argv } => Some(CompatibilityInvocation::Xcodebuild(argv.clone())),
            Self::PackageCompatibility { argv } => {
                Some(CompatibilityInvocation::Swift(argv.clone()))
            }
            Self::BazelCompatibility { argv } => Some(CompatibilityInvocation::Bazel(argv.clone())),
            Self::CrateCompatibility { argv } => Some(CompatibilityInvocation::Cargo(argv.clone())),
            _ => None,
        }
    }

    pub fn surface_path(&self) -> Vec<&'static str> {
        match self {
            Self::Build { .. } => vec!["build"],
            Self::Artifact { cmd } => {
                let mut path = vec!["artifact"];
                if let Some(cmd) = cmd {
                    path.extend(cmd.surface_path());
                }
                path
            }
            Self::Lint { .. } => vec!["lint"],
            Self::Run { .. } => vec!["run"],
            Self::Exec { .. } => vec!["exec"],
            Self::Test { .. } => vec!["test"],
            Self::Cache { cmd } => {
                let mut path = vec!["cache"];
                if let Some(cmd) = cmd {
                    path.extend(cmd.surface_path());
                }
                path
            }
            Self::Auth { cmd } => {
                let mut path = vec!["auth"];
                if let Some(cmd) = cmd {
                    path.extend(cmd.surface_path());
                }
                path
            }
            Self::Evidence { cmd } => {
                let mut path = vec!["evidence"];
                if let Some(cmd) = cmd {
                    path.extend(cmd.surface_path());
                }
                path
            }
            Self::Loop { cmd } => {
                let mut path = vec!["loop"];
                if let Some(cmd) = cmd {
                    path.extend(cmd.surface_path());
                }
                path
            }
            Self::Connect { .. } => vec!["connect"],
            Self::Toolchain { cmd } => {
                let mut path = vec!["toolchain"];
                if let Some(cmd) = cmd {
                    path.extend(cmd.surface_path());
                }
                path
            }
            Self::Query { cmd, .. } => {
                let mut path = vec!["query"];
                if let Some(cmd) = cmd {
                    path.extend(cmd.surface_path());
                }
                path
            }
            Self::Lock { .. } => vec!["lock"],
            Self::Edit { cmd } => {
                let mut path = vec!["edit"];
                if let Some(cmd) = cmd {
                    path.extend(cmd.surface_path());
                }
                path
            }
            Self::Compatibility { .. } => vec!["xcodebuild"],
            Self::PackageCompatibility { .. } => vec!["swift"],
            Self::BazelCompatibility { .. } => vec!["bazel"],
            Self::CrateCompatibility { .. } => vec!["cargo"],
            Self::Runtime { cmd } => {
                let mut path = vec!["runtime"];
                if let Some(cmd) = cmd {
                    path.extend(cmd.surface_path());
                }
                path
            }
            Self::Mcp { .. } => vec!["mcp"],
            Self::Reference { .. } => vec!["reference"],
            Self::ChangeTracker => vec!["__change-tracker"],
            Self::CacheRetention => vec!["__cache-gc"],
            Self::WarmUp => vec!["__warm-up"],
            Self::OrchestratorReceive { .. } => vec!["__orchestrator-receive"],
            Self::OrchestratorCollect { .. } => vec!["__orchestrator-collect"],
        }
    }
}

fn parse_byte_size(raw: &str) -> std::result::Result<u64, String> {
    let value = raw.trim();
    let digit_count = value.bytes().take_while(u8::is_ascii_digit).count();
    if digit_count == 0 {
        return Err(format!("expected a positive byte size, got `{raw}`"));
    }
    let (number, suffix) = value.split_at(digit_count);
    let number = number
        .parse::<u64>()
        .map_err(|_| format!("invalid byte size `{raw}`"))?;
    if number == 0 {
        return Err("memory limit must be greater than zero".to_string());
    }
    let multiplier = match suffix.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "kb" => 1_000,
        "mb" => 1_000_000,
        "gb" => 1_000_000_000,
        "tb" => 1_000_000_000_000,
        "kib" => 1 << 10,
        "mib" => 1 << 20,
        "gib" => 1 << 30,
        "tib" => 1_u64 << 40,
        _ => return Err(format!("unsupported byte-size suffix in `{raw}`")),
    };
    number
        .checked_mul(multiplier)
        .ok_or_else(|| format!("byte size `{raw}` is too large"))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    fn parse(argv: &[&str]) -> Cli {
        let argv = argv.iter().map(OsStr::new).collect::<Vec<_>>();
        Cli::try_parse_from(&argv).unwrap()
    }

    #[test]
    fn coverage_report_accepts_the_configuration_selecting_instrumented_tests() {
        let Some(Cmd::Test {
            coverage_report,
            config,
            ..
        }) = parse(&[
            "struo",
            "test",
            "--all",
            "--coverage-report",
            "--config",
            "instrument=true",
        ])
        .command
        else {
            panic!("expected test command");
        };
        assert!(coverage_report);
        assert_eq!(config, ["instrument=true"]);
    }

    #[test]
    fn test_remote_options_accept_direct_scheduled_and_portable_execution() {
        for selection in [
            vec!["tests"],
            vec!["--all", "--jobs", "2"],
            vec!["--plan", "plan.json", "--batch", "batch-id", "--jobs", "2"],
            vec!["--shard-plan", "hosted-plan", "--shard-index", "0"],
        ] {
            let mut arguments = vec!["struo", "test", "--remote", "--compute", "workers"];
            arguments.extend(selection);
            let Some(Cmd::Test {
                remote, compute, ..
            }) = parse(&arguments).command
            else {
                panic!("expected test command");
            };
            assert!(remote);
            assert_eq!(compute.as_deref(), Some("workers"));
        }
        let Some(Cmd::Test {
            remote, compute, ..
        }) = parse(&["struo", "test", "--remote", "tests"]).command
        else {
            panic!("expected test command");
        };
        assert!(remote);
        assert!(compute.is_none());
    }

    #[test]
    fn test_compute_requires_remote_and_internal_configuration_cannot_be_overridden() {
        for options in [
            vec!["--compute", "workers"],
            vec!["--internal-test-configuration", "config.json", "--remote"],
            vec![
                "--internal-test-configuration",
                "config.json",
                "--config",
                "os=linux",
            ],
        ] {
            let mut arguments = vec!["struo", "test", "tests"];
            arguments.extend(options);
            let argv = arguments.iter().map(OsStr::new).collect::<Vec<_>>();
            assert!(Cli::try_parse_from(&argv).is_err(), "{arguments:?}");
        }
    }

    #[test]
    fn output_show_human_trailers_only_when_human_and_not_quiet() {
        assert!(Output::new(Format::Human, false).show_human_trailers());
        assert!(!Output::new(Format::Human, true).show_human_trailers());
        // Structured formats never emit human trailers, so quiet has no
        // effect on the predicate either way.
        assert!(!Output::new(Format::Json, false).show_human_trailers());
        assert!(!Output::new(Format::Json, true).show_human_trailers());
        assert!(!Output::new(Format::Toon, false).show_human_trailers());
    }

    #[test]
    fn byte_sizes_accept_decimal_binary_and_raw_values() {
        assert_eq!(MemoryLimit::from_str("1024").unwrap().bytes(), 1024);
        assert_eq!(MemoryLimit::from_str("2MB").unwrap().bytes(), 2_000_000);
        assert_eq!(
            MemoryLimit::from_str("2 MiB").unwrap().bytes(),
            2 * 1024 * 1024
        );
    }

    #[test]
    fn byte_sizes_reject_zero_unknown_suffixes_and_overflow() {
        assert!(MemoryLimit::from_str("0").is_err());
        assert!(MemoryLimit::from_str("1XB").is_err());
        assert!(MemoryLimit::from_str("18446744073709551615TiB").is_err());
    }

    #[test]
    fn run_accepts_target_arguments_after_separator() {
        let cli = parse(&[
            "struo",
            "run",
            "server/application_dev",
            "--",
            "phx.server",
            "--port",
            "4001",
        ]);

        let Some(Cmd::Run {
            target, arguments, ..
        }) = cli.command
        else {
            panic!("expected run command");
        };
        assert_eq!(target.as_deref(), Some("server/application_dev"));
        assert_eq!(arguments, ["phx.server", "--port", "4001"]);
    }

    #[test]
    fn trigger_run_accepts_an_event_and_global_memory_budget_without_target_help() {
        let cli = parse(&[
            "struo",
            "--memory-limit",
            "512MiB",
            "run",
            "--trigger",
            "verify-main",
            "--event",
            "event.json",
        ]);
        assert_eq!(cli.incomplete_command_help_path(), None);
        assert_eq!(cli.surface_path(), ["run"]);
        assert_eq!(cli.memory_limit.unwrap().bytes(), 512 * 1024 * 1024);
        let Some(Cmd::Run {
            trigger,
            event,
            target,
            sandbox,
            ..
        }) = cli.command
        else {
            panic!("expected run command");
        };
        assert_eq!(trigger.as_deref(), Some("verify-main"));
        assert_eq!(event, Some(PathBuf::from("event.json")));
        assert!(target.is_none());
        assert!(sandbox.is_none());
    }

    #[test]
    fn trigger_run_requires_an_event() {
        let argv = ["struo", "run", "--trigger", "verify-main"].map(OsStr::new);
        assert!(Cli::try_parse_from(&argv).is_err());
    }

    #[test]
    fn trigger_run_rejects_target_execution_overrides_in_either_order() {
        let trigger = ["--trigger", "verify-main", "--event", "event.json"];
        for conflicting in [
            vec!["checks/core"],
            vec!["--config", "os=linux"],
            vec!["--sandbox", "off"],
            vec!["--sandbox", "inputs"],
            vec!["--visible"],
            vec!["--runtime-rpc"],
            vec!["--runtime-rpc-socket", "control.sock"],
            vec!["--remote"],
            vec!["--compute", "worker"],
        ] {
            for before in [true, false] {
                let mut arguments = vec!["struo", "run"];
                if before {
                    arguments.extend(&conflicting);
                    arguments.extend(trigger);
                } else {
                    arguments.extend(trigger);
                    arguments.extend(&conflicting);
                }
                let argv = arguments.iter().map(OsStr::new).collect::<Vec<_>>();
                assert!(Cli::try_parse_from(&argv).is_err(), "{arguments:?}");
            }
        }
        let argv = [
            "struo",
            "run",
            "--trigger",
            "verify-main",
            "--event",
            "event.json",
            "--",
            "extra",
        ]
        .map(OsStr::new);
        assert!(Cli::try_parse_from(&argv).is_err());
    }

    #[test]
    fn trigger_json_inputs_preserve_paths_and_allow_stdin_where_supported() {
        let cli = parse(&["struo", "query", "validate-trigger", "--file", "draft.json"]);
        assert!(matches!(
            cli.command,
            Some(Cmd::Query {
                cmd: Some(QueryCmd::ValidateTrigger { file: Some(file) }),
                ..
            }) if file == std::path::Path::new("draft.json")
        ));
        let cli = parse(&[
            "struo",
            "query",
            "trigger-plan",
            "verify-main",
            "--file",
            "event.json",
        ]);
        assert!(matches!(
            cli.command,
            Some(Cmd::Query {
                cmd: Some(QueryCmd::TriggerPlan { id, file }),
                ..
            }) if id == "verify-main" && file == std::path::Path::new("event.json")
        ));
        let cli = parse(&["struo", "edit", "triggers", "--file", "edit.json"]);
        assert!(matches!(
            cli.command,
            Some(Cmd::Edit {
                cmd: Some(EditCmd::Triggers { file: Some(file) })
            }) if file == std::path::Path::new("edit.json")
        ));
        for arguments in [
            vec!["struo", "query", "validate-trigger"],
            vec!["struo", "edit", "triggers"],
        ] {
            assert_eq!(parse(&arguments).incomplete_command_help_path(), None);
        }
        for arguments in [
            vec!["struo", "query", "trigger-plan", "verify-main"],
            vec!["struo", "edit", "activate-triggers"],
        ] {
            let argv = arguments.iter().map(OsStr::new).collect::<Vec<_>>();
            assert!(Cli::try_parse_from(&argv).is_err(), "{arguments:?}");
        }
    }

    #[test]
    fn compatibility_accepts_xcodebuild_arguments_after_separator() {
        let cli = parse(&["struo", "xcodebuild", "--", "-showBuildSettings"]);

        let Some(Cmd::Compatibility { argv }) = cli.command else {
            panic!("expected compatibility command");
        };
        assert_eq!(argv, ["-showBuildSettings"]);
    }

    #[test]
    fn compatibility_accepts_swift_arguments_after_separator() {
        let cli = parse(&["struo", "swift", "--", "build"]);

        let Some(Cmd::PackageCompatibility { argv }) = cli.command else {
            panic!("expected Swift compatibility command");
        };
        assert_eq!(argv, ["build"]);
    }

    #[test]
    fn compatibility_accepts_cargo_arguments_after_separator() {
        let cli = parse(&["struo", "cargo", "--", "build"]);

        let Some(Cmd::CrateCompatibility { argv }) = cli.command else {
            panic!("expected Cargo compatibility command");
        };
        assert_eq!(argv, ["build"]);
    }

    #[test]
    fn rejects_unknown_options() {
        let argv = ["struo", "build", "target", "--unrecognized"].map(OsStr::new);

        assert!(Cli::try_parse_from(&argv).is_err());
    }

    #[test]
    fn identifies_commands_that_need_their_help_rendered() {
        assert_eq!(
            parse(&["struo", "build"]).incomplete_command_help_path(),
            None
        );
        assert_eq!(
            parse(&["struo", "cache", "blob"]).incomplete_command_help_path(),
            Some(&["cache", "blob"][..])
        );
        assert_eq!(
            parse(&["struo", "test", "--all"]).incomplete_command_help_path(),
            None
        );
        assert_eq!(
            parse(&["struo", "test"]).incomplete_command_help_path(),
            None
        );
        assert_eq!(
            parse(&["struo", "run", "--list"]).incomplete_command_help_path(),
            None
        );
    }
}
