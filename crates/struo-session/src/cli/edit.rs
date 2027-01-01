use std::path::PathBuf;

use usage_rs::Subcommands;

#[derive(Subcommands)]
pub enum EditCmd {
    /// Copy generated files into the source tree, or check that it would work.
    ///
    /// Reads a JSON object with an `updates` array, of at most 512 KiB. Each
    /// update names the file to change in `destination`, relative to the
    /// workspace. All paths must stay inside the workspace.
    ///
    /// `expected` is the state the file must be in before the change: `absent`,
    /// or `sha256` with a hex `digest`.
    ///
    /// `change` is what to do with it: `delete`, or `output` with a `path`
    /// inside `--outputs` and the BLAKE3 `digest` of that file.
    ///
    /// The files do not all change at the same instant, so stop other programs
    /// that write to them. A failed command can leave some files changed. If it
    /// is interrupted, run `struo edit recover-sources` before you try again.
    Sources {
        /// JSON file inside the workspace. Without it, reads standard input.
        #[usage(long, value_name = "PATH")]
        file: Option<PathBuf>,
        /// Existing directory with the generated files, relative to the workspace.
        #[usage(long, value_name = "DIR")]
        outputs: PathBuf,
        /// Check the expected states and the generated files without writing
        /// anything.
        #[usage(long)]
        check: bool,
    },

    /// Clean up after an interrupted `struo edit sources`.
    ///
    /// Undoes the changes if the edit had not finished, or removes its leftover
    /// records if it had. If a file has changed since, the command leaves it
    /// alone and keeps the records and backups for you to resolve by hand.
    RecoverSources,

    /// Create, replace, or delete triggers in the root `struo.star`.
    ///
    /// The edits have no effect until you run `struo edit activate-triggers`.
    Triggers {
        /// JSON file with the operations. Without it, reads standard input.
        #[usage(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },

    /// Put the triggers of a commit into effect.
    ActivateTriggers {
        /// Full hash of the commit whose triggers to activate.
        #[usage(long, value_name = "FULL_SHA")]
        revision: String,
    },

    /// Create, update, or delete targets in the root `struo.star`.
    ///
    /// Reads `{ "package": "...", "operations": [...] }`, where `package` is
    /// the directory of the targets. Each operation has an `op` of `create`,
    /// `update`, or `delete`. Target attributes go under `attrs`. The `attrs` of
    /// an update replace every attribute, so include the ones to keep.
    ///
    /// Struo applies all the operations or none. It prints the path of the file
    /// it changed, or what is wrong with the operations.
    ///
    /// Commands that change `struo.star` wait for each other, so edits made at
    /// the same time are all kept. If an editor saves the file during an edit,
    /// the command fails without writing. Run it again.
    Apply {
        /// JSON file with the operations. Without it, reads standard input.
        #[usage(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },

    /// Measure installed toolchains again and update their committed facts.
    ///
    /// Facts are what Struo knows about the installation that a
    /// `toolchain(...)` entry, called an instance, stands for. Each instance's
    /// files are replaced together, and stay untouched when the installation
    /// has not changed.
    RefreshToolchainFacts {
        /// Instance to refresh. Without it, refreshes every instance.
        #[usage(value_name = "INSTANCE")]
        instances: Vec<String>,
        /// Infrastructure on whose worker to measure the installation. Defaults
        /// to this computer. With `--verify`, repeat it to name a second
        /// infrastructure instead of this computer.
        #[usage(long = "executor", value_name = "NAME")]
        executors: Vec<String>,
        /// Measure in two places with different system images, without caches,
        /// and write only if both give the same record.
        #[usage(long)]
        verify: bool,
        /// Accepted, but has no effect in this version.
        #[usage(long)]
        force: bool,
        /// Accepted, but has no effect in this version.
        #[usage(long)]
        add_set: bool,
        /// Accepted, but has no effect in this version.
        #[usage(long)]
        prune_sets: bool,
    },

    /// Add, change, or remove a `toolchain(...)` entry in the root `struo.star`.
    ///
    /// Options you leave out keep their value. Struo checks the result with the
    /// rules it uses to load `struo.star`, and does not write the file if the
    /// check fails.
    Toolchain {
        /// Name of the entry, called an instance.
        instance: String,
        /// Toolchain family, as a target kind defines it.
        #[usage(long)]
        family: Option<String>,
        /// Field that selects the installation. Repeat for several. Replaces the
        /// whole `select` table.
        #[usage(long = "select", value_name = "KEY=VALUE")]
        select: Vec<String>,
        /// Execution platform the facts cover. Repeat for several. Replaces the
        /// whole list.
        #[usage(long = "platform", value_name = "OS-ARCH")]
        platforms: Vec<String>,
        /// Component the facts cover. Repeat for several. Replaces the whole list.
        #[usage(
            long = "component",
            value_name = "NAME",
            conflicts = "clear_components"
        )]
        components: Vec<String>,
        /// Remove `components`, so the family's defaults apply.
        #[usage(long)]
        clear_components: bool,
        /// Facts file, relative to the workspace.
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
}

impl EditCmd {
    pub fn surface_path(&self) -> Vec<&'static str> {
        match self {
            Self::Sources { .. } => vec!["sources"],
            Self::RecoverSources => vec!["recover-sources"],
            Self::Triggers { .. } => vec!["triggers"],
            Self::ActivateTriggers { .. } => vec!["activate-triggers"],
            Self::Apply { .. } => vec!["apply"],
            Self::RefreshToolchainFacts { .. } => vec!["refresh-toolchain-facts"],
            Self::Toolchain { .. } => vec!["toolchain"],
        }
    }
}
