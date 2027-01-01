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

    /// Start a target in the background and print its session id.
    Start {
        /// Target id, such as `tools/demo/LaunchApp` or `./LaunchApp`.
        target: Option<String>,
    },

    /// Show the latest status of a session.
    Status {
        /// Session id returned by `struo runtime start`.
        session: String,
    },

    /// Print the output that a session has written so far.
    Logs {
        /// Session id returned by `struo runtime start`.
        session: String,

        /// Print only `stdout` or only `stderr`.
        #[usage(long, choices("stdout", "stderr"))]
        source: Option<String>,

        /// Print only what follows this cursor, which an earlier call returned.
        #[usage(long)]
        cursor: Option<String>,

        /// Maximum number of lines to print.
        #[usage(long)]
        limit: Option<usize>,
    },

    /// Ask a session to stop.
    Stop {
        /// Session id returned by `struo runtime start`.
        session: String,
    },

    /// Open a local JSON-RPC socket that controls a session.
    Rpc {
        /// Directory of the session, such as `.struo/runtime/<session>`.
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
