use std::path::PathBuf;

use usage_rs::Subcommands;

#[derive(Subcommands)]
pub enum EvidenceCmd {
    /// Record a review's findings against a commit.
    ///
    /// Struo stores what the review covered: with `--subject`, the whole
    /// workspace except the input directories of targets the subject cannot
    /// reach, as the build graph declares them; otherwise the whole
    /// workspace. `struo query evidence --stale` then reports reviews whose
    /// covered files changed. A recorded review is the recorder's claim and is
    /// labeled `recorded_by: caller`.
    Record {
        /// JSON findings: an array, or an object with a `findings` array such
        /// as `struo.lint_results.v1`. `-` reads standard input.
        #[usage(long, value_name = "PATH")]
        findings: PathBuf,
        /// Who reached the conclusion, as `kind:identity[@version]`, where kind
        /// is `tool`, `model`, or `person`.
        #[usage(long, value_name = "KIND:IDENTITY")]
        concluded_by: String,
        /// The model a `model` concluder requested.
        #[usage(long, value_name = "MODEL")]
        model: Option<String>,
        /// The model the provider reported serving, shown but not digested.
        #[usage(long, value_name = "MODEL")]
        served_model: Option<String>,
        /// The target the review is about. Omit for a review of the whole workspace.
        #[usage(long, value_name = "TARGET")]
        subject: Option<String>,
        /// The commit the review read. Defaults to `HEAD`.
        #[usage(long, value_name = "REV")]
        revision: Option<String>,
        /// Cover the whole workspace without loading the graph.
        #[usage(long)]
        whole_tree: bool,
    },

    /// Write findings records created after a time as JSON lines.
    Export {
        /// RFC 3339 time, such as `2026-12-20T09:00:00Z`, or Unix milliseconds.
        #[usage(long, value_name = "TIME")]
        since: String,
    },

    /// Read exported findings records after checking them against this repository.
    ///
    /// Import recomputes each record's coverage when its commit is here and
    /// rejects records that do not match. Imported records are labeled with
    /// `--from`; importing the same file twice is safe.
    Import {
        /// JSON lines written by `struo evidence export`. `-` reads standard input.
        #[usage(value_name = "PATH")]
        file: PathBuf,
        /// Where the records came from, such as `ci`; shown on every record.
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
