use usage_rs::Subcommands;

#[derive(Subcommands)]
pub enum AuthCmd {
    /// Sign in to a provider and keep the session on this computer.
    Login {
        /// Provider reference: `tuist`, the name of an `infrastructure(...)`
        /// entry, or `workspace` for the cache provider this workspace uses.
        #[usage(long)]
        provider: String,

        /// Print the sign-in address instead of opening a browser.
        #[usage(long)]
        no_browser: bool,
    },

    /// Remove the stored session of a provider.
    Logout {
        /// Provider reference: `tuist`, the name of an `infrastructure(...)`
        /// entry, or `workspace` for the cache provider this workspace uses.
        #[usage(long)]
        provider: String,
    },
}

impl AuthCmd {
    pub(super) fn surface_path(&self) -> Vec<&'static str> {
        match self {
            Self::Login { .. } => vec!["login"],
            Self::Logout { .. } => vec!["logout"],
        }
    }
}
