use std::path::PathBuf;
use std::str::FromStr;

use struo_cas::Digest;
use usage_rs::Subcommands;

/// Default size cap used when `--max-size` is not passed. 20 GB is
/// large enough that a healthy dev loop does not hit it, small enough
/// that a runaway build cannot fill a 256 GB SSD before the user
/// notices.
pub const DEFAULT_CACHE_SIZE_CAP_BYTES: u64 = 20 * 1_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheSize(u64);

impl CacheSize {
    pub const fn bytes(self) -> u64 {
        self.0
    }
}

impl FromStr for CacheSize {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        struo_frontend::parse_size(raw).map(Self)
    }
}

#[derive(Debug)]
pub struct OutputDigest(String, Digest);

impl OutputDigest {
    pub fn into_inner(self) -> (String, Digest) {
        (self.0, self.1)
    }
}

impl FromStr for OutputDigest {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let (path, digest) = raw
            .split_once('=')
            .ok_or_else(|| "expected workspace/path=blob_digest".to_string())?;
        if path.is_empty() {
            return Err("output path must not be empty".into());
        }
        Ok(Self(path.to_string(), digest.parse()?))
    }
}

#[derive(Subcommands)]
pub enum CacheCmd {
    /// Serve a cache to other machines over HTTP, protected by a token.
    Serve {
        /// Address to listen on. Put a reverse proxy with TLS in front of it for
        /// public access.
        #[usage(long, default = "127.0.0.1:8080")]
        listen: std::net::SocketAddr,

        /// Directory for the cached data. Nothing else may use it.
        #[usage(long)]
        data_dir: PathBuf,

        /// JSON file with the token that clients must send, as a `token` string.
        #[usage(long)]
        token_file: PathBuf,

        /// Maximum disk space for cached data and uploads in progress, such as
        /// `20GiB`.
        #[usage(long, default = "20GiB")]
        max_size: CacheSize,
    },

    /// Print how many blobs and action results the cache has, and their size.
    Stats,

    /// Delete the least recently used entries of the local cache.
    ///
    /// Deletes blobs and action results until the local cache fits in
    /// `--max-size`, except those in use while it runs. A command whose outputs
    /// were deleted runs again when they are needed. A remote cache is never
    /// touched.
    ///
    /// You rarely need this command: build, test, run, lint, and exec already
    /// do the same in the background, at most once an hour, and keep
    /// everything used in the last hour.
    Gc {
        /// Size to shrink the local cache to, in bytes or with a suffix, such as
        /// `500MB` or `2GiB`. `KB`, `MB`, `GB`, and `TB` are powers of 1000.
        /// `KiB`, `MiB`, `GiB`, and `TiB` are powers of 1024. `0` empties the
        /// cache. Defaults to `STRUO_CACHE_MAX_SIZE`, then to
        /// `local_cache(max_size = ...)` in `struo.star`, and to 20 GB if
        /// neither is set or that setting is 0.
        #[usage(long = "max-size", value_name = "SIZE")]
        max_size: Option<CacheSize>,

        /// Report what would be deleted without deleting anything.
        #[usage(long)]
        dry_run: bool,
    },

    /// Store, fetch, or look for blobs.
    Blob {
        #[usage(subcommand)]
        cmd: Option<CacheBlobCmd>,
    },

    /// Store, fetch, or delete action results.
    Action {
        #[usage(subcommand)]
        cmd: Option<CacheActionCmd>,
    },
}

#[derive(Subcommands)]
pub enum CacheBlobCmd {
    /// Store a file or standard input and print its BLAKE3 digest.
    Put {
        /// File to store. Without it, or with `-`, reads standard input.
        path: Option<PathBuf>,
    },

    /// Fetch the blob with a digest.
    Get {
        /// Digest of the blob.
        digest: Digest,

        /// File to write. Without it, or with `-`, writes to standard output.
        #[usage(short, long)]
        output: Option<PathBuf>,
    },

    /// Check whether the cache has a blob.
    ///
    /// Exits with 0 if it does and 1 if it does not. With `--format json` or
    /// `--format toon`, always exits with 0 and reports the answer as `present`.
    Exists {
        /// Digest of the blob.
        digest: Digest,
    },
}

#[derive(Subcommands)]
pub enum CacheActionCmd {
    /// Fetch an action result.
    ///
    /// Name the action by its digest, or repeat the `--input` options it was
    /// stored with, in the same order. A miss also exits with 0 unless you pass
    /// `--if-success`.
    Get {
        /// Digest of the action.
        #[usage(conflicts = "inputs")]
        action: Option<Digest>,

        /// Input of the action: a path, `path:FILE`, `value:TEXT`, `env:NAME`, or
        /// `-` for standard input. Repeat for several. Their order matters.
        #[usage(long = "input", value_name = "SPEC", conflicts = "action")]
        inputs: Vec<String>,

        /// Exit with 0 only if the cache has the result and its recorded exit
        /// code is 0. Otherwise exit with a non-zero code.
        #[usage(long)]
        if_success: bool,
    },

    /// Store an action result.
    ///
    /// Name the action by its digest, or describe its inputs with `--input`.
    /// The same options on `get` read the result back.
    Put {
        /// Digest of the action.
        #[usage(conflicts = "inputs")]
        action: Option<Digest>,

        /// Input of the action: a path, `path:FILE`, `value:TEXT`, `env:NAME`, or
        /// `-` for standard input. Repeat for several. Their order matters.
        #[usage(long = "input", value_name = "SPEC", conflicts = "action")]
        inputs: Vec<String>,

        /// Exit code to record.
        #[usage(long, default = "0")]
        exit_code: i32,

        /// Digest of the blob that holds the standard output.
        #[usage(long)]
        stdout: Option<Digest>,

        /// Digest of the blob that holds the standard error.
        #[usage(long)]
        stderr: Option<Digest>,

        /// Output file as `workspace/path=blob_digest`. Repeat for several.
        #[usage(long = "output")]
        outputs: Vec<OutputDigest>,
    },

    /// Delete one action result.
    Forget {
        /// Digest of the action.
        action: Digest,
    },
}

impl CacheCmd {
    pub(super) fn surface_path(&self) -> Vec<&'static str> {
        match self {
            Self::Serve { .. } => vec!["serve"],
            Self::Stats => vec!["stats"],
            Self::Gc { .. } => vec!["gc"],
            Self::Blob { cmd } => {
                let mut path = vec!["blob"];
                if let Some(cmd) = cmd {
                    path.extend(cmd.surface_path());
                }
                path
            }
            Self::Action { cmd } => {
                let mut path = vec!["action"];
                if let Some(cmd) = cmd {
                    path.extend(cmd.surface_path());
                }
                path
            }
        }
    }
}

impl CacheBlobCmd {
    fn surface_path(&self) -> Vec<&'static str> {
        match self {
            Self::Put { .. } => vec!["put"],
            Self::Get { .. } => vec!["get"],
            Self::Exists { .. } => vec!["exists"],
        }
    }
}

impl CacheActionCmd {
    fn surface_path(&self) -> Vec<&'static str> {
        match self {
            Self::Get { .. } => vec!["get"],
            Self::Put { .. } => vec!["put"],
            Self::Forget { .. } => vec!["forget"],
        }
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::CacheSize;

    #[test]
    fn parses_bare_bytes_and_b_suffix() {
        assert_eq!(CacheSize::from_str("0").unwrap().bytes(), 0);
        assert_eq!(CacheSize::from_str("1024").unwrap().bytes(), 1024);
        assert_eq!(CacheSize::from_str("512B").unwrap().bytes(), 512);
    }

    #[test]
    fn parses_decimal_and_binary_suffixes() {
        assert_eq!(CacheSize::from_str("500MB").unwrap().bytes(), 500_000_000);
        assert_eq!(
            CacheSize::from_str("2GiB").unwrap().bytes(),
            2 * 1024 * 1024 * 1024
        );
        assert_eq!(
            CacheSize::from_str("1TB").unwrap().bytes(),
            1_000_000_000_000
        );
    }

    #[test]
    fn is_case_insensitive_and_allows_a_space_before_the_unit() {
        assert_eq!(
            CacheSize::from_str("750 mib").unwrap().bytes(),
            750 * 1024 * 1024
        );
        assert_eq!(
            CacheSize::from_str("  4gb ").unwrap().bytes(),
            4_000_000_000
        );
    }

    #[test]
    fn short_binary_aliases_match_their_long_forms() {
        assert_eq!(
            CacheSize::from_str("3g").unwrap().bytes(),
            CacheSize::from_str("3GiB").unwrap().bytes()
        );
        assert_eq!(
            CacheSize::from_str("8k").unwrap().bytes(),
            CacheSize::from_str("8KiB").unwrap().bytes()
        );
    }

    #[test]
    fn rejects_garbage_and_unknown_units() {
        assert!(CacheSize::from_str("").is_err());
        assert!(CacheSize::from_str("MB").is_err());
        assert!(CacheSize::from_str("12ZB").is_err());
        assert!(CacheSize::from_str("abc").is_err());
    }

    #[test]
    fn rejects_overflow() {
        assert!(CacheSize::from_str("99999999999999999999TiB").is_err());
    }
}
