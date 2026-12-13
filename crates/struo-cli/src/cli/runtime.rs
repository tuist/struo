use std::path::PathBuf;

use usage_rs::Subcommands;

#[derive(Subcommands)]
pub enum RuntimeCmd {
    /// Internal: serve isolated actions on a prepared execution worker.
    #[usage(hide = true)]
    Worker {
        #[usage(long, default = "0.0.0.0:8080")]
        listen: std::net::SocketAddr,
        #[usage(long)]
        root: PathBuf,
        #[usage(long)]
        options: PathBuf,
        #[usage(long)]
        token_file: PathBuf,
        #[usage(long)]
        private_proc_mounts: bool,
    },

    /// Start a target in a persisted runtime session.
    Start {
        /// Target id, e.g. `tools/demo/LaunchApp` or `./LaunchApp`.
        target: Option<String>,
    },

    /// Show the latest status for a runtime session.
    Status {
        /// Session id returned by `struo runtime start`.
        session: String,
    },

    /// Read persisted stdout or stderr records for a runtime session.
    Logs {
        /// Session id returned by `struo runtime start`.
        session: String,

        /// Log source to read: `stdout` or `stderr`.
        #[usage(long, choices("stdout", "stderr"))]
        source: Option<String>,

        /// Cursor returned by a previous logs call.
        #[usage(long)]
        cursor: Option<String>,

        /// Maximum number of log records to return.
        #[usage(long)]
        limit: Option<usize>,
    },

    /// Request that a runtime session stop.
    Stop {
        /// Session id returned by `struo runtime start`.
        session: String,
    },

    /// Serve the local runtime JSON-RPC endpoint for a session directory.
    Rpc {
        /// Runtime session directory containing session.json and logs.
        session_dir: PathBuf,

        /// Socket path. Defaults to `<session-dir>/control.sock`.
        #[usage(long)]
        socket: Option<PathBuf>,
    },

    /// Internal: supervise a target process for a runtime session.
    #[usage(hide = true)]
    Supervise {
        /// Runtime session directory containing session.json and logs.
        #[usage(long)]
        session_dir: PathBuf,

        /// Canonical target id to run under supervision.
        #[usage(long)]
        target: String,
    },
}

impl RuntimeCmd {
    pub(super) fn surface_path(&self) -> Vec<&'static str> {
        match self {
            Self::Worker { .. } => vec!["worker"],
            Self::Start { .. } => vec!["start"],
            Self::Status { .. } => vec!["status"],
            Self::Logs { .. } => vec!["logs"],
            Self::Stop { .. } => vec!["stop"],
            Self::Rpc { .. } => vec!["rpc"],
            Self::Supervise { .. } => vec!["supervise"],
        }
    }
}
