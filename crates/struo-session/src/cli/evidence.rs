use std::path::PathBuf;

use usage_rs::Subcommands;

#[derive(Subcommands)]
pub enum EvidenceCmd {
    /// Record a review's findings against a commit.
    ///
    /// The record covers the whole workspace. With `--subject`, it leaves out
    /// the input directories of targets that the subject does not depend on.
    /// `struo query evidence --stale` reports the reviews whose covered files
    /// have changed.
    ///
    /// Struo does not check the findings. It labels the record
    /// `recorded_by: caller` to show that they are the caller's claim.
    Record {
        /// JSON file with the findings: an array, or an object with a `findings`
        /// array, such as the result of `struo lint --format json`. Each finding
        /// needs a `severity` (`error`, `warning`, `note`, or `none`) and a
        /// `message`. `-` reads standard input.
        #[usage(long, value_name = "PATH")]
        findings: PathBuf,
        /// Who reviewed the code, as `kind:identity[@version]`, where kind is
        /// `tool`, `model`, or `person`.
        #[usage(long, value_name = "KIND:IDENTITY")]
        concluded_by: String,
        /// For a `model` reviewer, the model that was requested.
        #[usage(long, value_name = "MODEL")]
        model: Option<String>,
        /// The model that the provider says it served. Shown with the record, but
        /// not part of its digest.
        #[usage(long, value_name = "MODEL")]
        served_model: Option<String>,
        /// The target the review is about. Leave it out for a review of the whole
        /// workspace.
        #[usage(long, value_name = "TARGET")]
        subject: Option<String>,
        /// The commit the review read. Defaults to `HEAD`.
        #[usage(long, value_name = "REV")]
        revision: Option<String>,
        /// Cover the whole workspace without loading the graph.
        #[usage(long)]
        whole_tree: bool,
    },

    /// Print the findings records created after a time, one JSON object per line.
    Export {
        /// Time in RFC 3339 form, such as `2026-12-20T09:00:00Z`, or in Unix
        /// milliseconds.
        #[usage(long, value_name = "TIME")]
        since: String,
    },

    /// Add exported findings records to this checkout.
    ///
    /// When the repository has a record's commit, Struo works out again what
    /// the review covered and rejects the record if that does not match.
    /// Importing the same file twice is safe.
    Import {
        /// File written by `struo evidence export`. `-` reads standard input.
        #[usage(value_name = "PATH")]
        file: PathBuf,
        /// Label that says where the records came from, such as `ci`. Shown on
        /// every imported record.
        #[usage(long, value_name = "LABEL")]
        from: String,
    },
}

impl EvidenceCmd {
    pub(super) fn surface_path(&self) -> Vec<&'static str> {
        match self {
            Self::Record { .. } => vec!["record"],
            Self::Export { .. } => vec!["export"],
            Self::Import { .. } => vec!["import"],
        }
    }
}
