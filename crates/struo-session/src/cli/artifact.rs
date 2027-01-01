use std::path::PathBuf;

use struo_core::SandboxMode;
use usage_rs::Subcommands;

#[derive(Subcommands)]
pub enum ArtifactCmd {
    /// Build a target's artifacts and write them to a package on this computer.
    ///
    /// The package is a directory that contains everything the artifacts need.
    /// Its name is the digest of its content. Nothing is uploaded.
    Export {
        /// Target id. `struo query artifacts <target>` shows whether the target
        /// has artifacts.
        target: String,
        /// Directory to create the package in. Defaults to `.struo/artifacts`.
        #[usage(long)]
        output: Option<PathBuf>,
        /// How local commands are kept apart from the workspace. Takes the same
        /// values as `struo build --sandbox`.
        #[usage(long, default = "off")]
        sandbox: SandboxMode,
        /// Change the configuration. Takes the same keys as `struo build --config`.
        #[usage(long, value_name = "KEY=VALUE")]
        config: Vec<String>,
    },
    /// Build a target's artifacts and publish them.
    ///
    /// Publishes to the infrastructure that `use_infrastructure(artifacts = ...)`
    /// names in the root `struo.star`, and also keeps the exported package in
    /// `.struo/artifacts`.
    Publish {
        /// Target id. `struo query artifacts <target>` shows whether the target
        /// has artifacts.
        target: String,
        /// Infrastructure to publish to instead of the configured one. `local`
        /// only keeps the package on this computer.
        #[usage(long)]
        provider: Option<String>,
        /// Distribution track to publish to. Does not change the package or its
        /// digest.
        #[usage(long)]
        track: Option<String>,
        /// Also let later builds on this computer publish this target to the same
        /// place, if the workspace lists it in `publish_on_build`.
        #[usage(long)]
        allow_on_build: bool,
        /// How local commands are kept apart from the workspace. Takes the same
        /// values as `struo build --sandbox`.
        #[usage(long, default = "off")]
        sandbox: SandboxMode,
        /// Change the configuration. Takes the same keys as `struo build --config`.
        #[usage(long, value_name = "KEY=VALUE")]
        config: Vec<String>,
    },
}

impl ArtifactCmd {
    pub fn surface_path(&self) -> Vec<&'static str> {
        vec![match self {
            Self::Export { .. } => "export",
            Self::Publish { .. } => "publish",
        }]
    }
}
