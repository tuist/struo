use usage_rs::Subcommands;

#[derive(Subcommands)]
pub enum ToolchainCmd {
    /// Print the tools in `mise.toml`, their locked versions, and a fingerprint.
    ///
    /// Locked versions come from `mise.lock`. Fails when the project has no
    /// `mise.toml`.
    Inspect {
        /// Platform to inspect, as Mise names it, such as `linux-x64`. Defaults
        /// to the platform of this computer.
        #[usage(long)]
        platform: Option<String>,
    },
}

impl ToolchainCmd {
    pub(super) fn surface_path(&self) -> Vec<&'static str> {
        match self {
            Self::Inspect { .. } => vec!["inspect"],
        }
    }
}
