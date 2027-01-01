//! Embed Struo in Rust, Swift, Objective-C, or C.
//!
//! The Rust programming interface gives embedders a small, stable entry point
//! for cache access and for running actions on remote execution providers.
//!
//! ```no_run
//! # async fn example() -> struo::Result<()> {
//! let cache = struo::Cache::new();
//! let digest = cache.put_blob(b"hello").await?;
//!
//! assert_eq!(cache.get_blob(digest).await?, b"hello");
//! # Ok(())
//! # }
//! ```

#![deny(missing_docs)]
// Proving that a remote run is `Send`, so the C boundary can spawn it,
// walks every execution adapter's future and exceeds the default depth.
#![recursion_limit = "256"]

pub use cache::{digest_from_hex, Cache, Error, Result};
pub use compute::{CachePolicy, Compute, RemoteAction, Run};
pub use graph::{
    Build, BuildEvent, BuildFailure, BuildFailureKind, BuildReport, BuiltTarget, Graph, GraphFile,
    Remote, Stream, Target,
};
pub use infrastructure::{CacheOptions, Infrastructure};
pub use struo_cache_core::ActionKeyBuilder;
pub use struo_cas::{
    ActionResult, CacheProvider, Digest, ErrorKind, GcReport, StagedBlob, StagedBlobReader, Stats,
    TuistCacheConfig,
};
pub use struo_core::{Platform, RemoteExecution};

#[doc(hidden)]
pub use graph::BuildRequest;

mod cache;
mod compute;
mod graph;
mod infrastructure;

// The C ABI entry points are the workspace's only sanctioned use of
// `unsafe`: they dereference caller-supplied pointers and hand back
// owned `CString`s, which cannot be expressed in safe Rust. Scoped to
// this module so the rest of the crate stays under the workspace-wide
// `unsafe_code = "deny"`.
#[allow(unsafe_code)]
mod ffi;

#[cfg(test)]
static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
