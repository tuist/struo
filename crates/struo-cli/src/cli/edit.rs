use std::path::PathBuf;

use usage_rs::Subcommands;

#[derive(Subcommands)]
pub enum EditCmd {
    /// Explicitly publish a source transaction, or validate it without writing.
    ///
    /// Reads a JSON object with an `updates` array, bounded to 512 KiB.
    /// Each update declares a workspace-relative `destination`, an `expected`
    /// state (`absent` or `sha256` with a hex `digest`), and a `change`:
    /// `delete`, or `output` with an output-relative `path` and raw-file
    /// BLAKE3 `digest`. All paths must stay inside the workspace.
    /// Apply is recoverable, not an atomic multi-file rename. Stop other writers
    /// during apply and recovery. After an interrupted apply, recover before
    /// retrying; a failed apply does not guarantee unchanged sources.
    Sources {
        /// Proposal JSON inside the workspace. Reads stdin when omitted.
        #[usage(long, value_name = "PATH")]
        file: Option<PathBuf>,
        /// Existing output directory inside the workspace, relative to its root.
        #[usage(long, value_name = "DIR")]
        outputs: PathBuf,
        /// Validate preimages and outputs without journal, lock-file, or source writes.
        #[usage(long)]
        check: bool,
    },

    /// Explicitly recover an interrupted source transaction in the workspace.
    ///
    /// Rolls back uncommitted changes or cleans a committed journal. Conflicts
    /// retain the journal and backups for manual resolution, never force edits.
    RecoverSources,

    /// Atomically edit root trigger declarations without changing activation.
    Triggers {
        /// JSON document containing trigger operations. Reads stdin when omitted.
        #[usage(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },

    /// Activate root trigger declarations from an exact committed revision.
    ActivateTriggers {
        /// Full source revision containing the declarations to activate.
        #[usage(long, value_name = "FULL_SHA")]
        revision: String,
    },

    /// Apply a batch of operations to one `struo.toml` or `struo.star` atomically.
    ///
    /// Reads `{ "package": "...", "operations": [...] }` from `--file`
    /// or, if omitted, from stdin. On success, the manifest is
    /// rewritten and the resolved path is printed. On failure,
    /// structured diagnostics are emitted and the manifest is left
    /// untouched.
    Apply {
        /// Path to a JSON file. When omitted, the JSON document is read from stdin.
        #[usage(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },

    /// Regenerate the committed facts of `[toolchains.<name>]` instances.
    ///
    /// Measures each installation, evaluates its family's producer, and
    /// commits each instance's record and sidecars atomically. Rerunning is
    /// safe: unchanged installations leave the files untouched.
    RefreshToolchainFacts {
        /// Instances to refresh. Refreshes every instance when omitted.
        #[usage(value_name = "INSTANCE")]
        instances: Vec<String>,
        /// Infrastructure whose executor measures the installation on one of
        /// its workers. Defaults to the local host. With --verify, repeat it
        /// to name a second infrastructure instead of the local host.
        #[usage(long = "executor", value_name = "NAME")]
        executors: Vec<String>,
        /// Measure on two sources with different image identities, bypassing
        /// caches, and commit only when both produce the same record.
        #[usage(long)]
        verify: bool,
        /// Regenerate even when the committed record matches the installation.
        #[usage(long)]
        force: bool,
        /// Add the measured evidence set to a family that accepts several.
        #[usage(long)]
        add_set: bool,
        /// Keep only the evidence sets that eligible executors still observe.
        #[usage(long)]
        prune_sets: bool,
    },

    /// Add, change or remove one toolchain instance in the root `struo.toml` or `struo.star`.
    ///
    /// Fields left out keep their value. The result is validated with the
    /// same rules that load the manifest, and the file is left untouched when
    /// it fails.
    Toolchain {
        /// Instance name.
        instance: String,
        /// Toolchain family, as a target kind defines it.
        #[usage(long)]
        family: Option<String>,
        /// Selector field. Repeat for several; replaces the whole `select` table.
        #[usage(long = "select", value_name = "KEY=VALUE")]
        select: Vec<String>,
        /// Execution platform the facts cover. Repeat for several; replaces the list.
        #[usage(long = "platform", value_name = "OS-ARCH")]
        platforms: Vec<String>,
        /// Component the facts cover. Repeat for several; replaces the list.
        #[usage(
            long = "component",
            value_name = "NAME",
            conflicts = "clear_components"
        )]
        components: Vec<String>,
        /// Remove `components`, so the family's defaults apply.
        #[usage(long)]
        clear_components: bool,
        /// Workspace-relative path of the facts file.
        #[usage(long, value_name = "PATH")]
        facts: Option<String>,
        /// Mark this instance as its family's default.
        #[usage(long, conflicts = "no_default")]
        default: bool,
        /// Stop marking this instance as its family's default.
        #[usage(long)]
        no_default: bool,
        /// Remove the instance.
        #[usage(long)]
        remove: bool,
    },

    /// Materialize a target kind starter inside the workspace.
    ///
    /// Copies the complete example bundle without printing file contents.
    /// Existing files with identical contents are kept. Any conflicting
    /// file rejects the complete operation before Struo writes anything.
    MaterializeExample {
        /// Target kind that owns the example.
        kind: String,
        /// Example slug from `struo query schema`.
        slug: String,
        /// Workspace-relative directory that receives the example.
        #[usage(long, default = "", value_name = "DIR")]
        destination: String,
        /// Write the starter's manifests as `struo.star` instead of `struo.toml`.
        #[usage(long)]
        starlark: bool,
    },
}

impl EditCmd {
    pub fn surface_path(&self) -> Vec<&'static str> {
        match self {
            Self::Sources { .. } => vec!["sources"],
            Self::RecoverSources => vec!["recover-sources"],
            Self::Triggers { .. } => vec!["triggers"],
            Self::ActivateTriggers { .. } => vec!["activate-triggers"],
            Self::Apply { .. } => vec!["apply"],
            Self::MaterializeExample { .. } => vec!["materialize-example"],
            Self::RefreshToolchainFacts { .. } => vec!["refresh-toolchain-facts"],
            Self::Toolchain { .. } => vec!["toolchain"],
        }
    }
}
