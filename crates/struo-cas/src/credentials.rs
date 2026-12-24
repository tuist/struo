//! Values a program supplies in place of environment variables.
//!
//! Providers read their credentials, and some endpoints, from environment
//! variables. A program that serves several customers cannot set those for the
//! whole process, so it gives each cache its own [`Credentials`]. Code that
//! connects to a provider reads variables with [`var`], which looks in the
//! credentials in scope first.

use std::collections::BTreeMap;
use std::env::VarError;
use std::fmt;
use std::future::Future;
use std::sync::Arc;

tokio::task_local! {
    static CREDENTIALS: Credentials;
}

/// Values by the name of the environment variable each one replaces.
#[derive(Clone, Default)]
pub struct Credentials(Arc<BTreeMap<String, String>>);

impl Credentials {
    /// Values by variable name.
    pub fn new(values: BTreeMap<String, String>) -> Self {
        Self(Arc::new(values))
    }

    /// The credentials in scope, for a connection to keep and read later.
    pub(crate) fn current() -> Self {
        CREDENTIALS.try_with(Self::clone).unwrap_or_default()
    }

    /// Let [`var`] read these values while `work` runs. Tasks `work` spawns do
    /// not see them.
    pub async fn scope<F: Future>(self, work: F) -> F::Output {
        CREDENTIALS.scope(self, work).await
    }

    /// Like [`scope`](Self::scope), for work that is not asynchronous.
    pub fn sync_scope<T>(self, work: impl FnOnce() -> T) -> T {
        CREDENTIALS.sync_scope(self, work)
    }
}

/// Prints names only, because the values are secrets.
impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

/// The value of an environment variable, or the credential in scope that
/// replaces it.
pub fn var(name: &str) -> Result<String, VarError> {
    CREDENTIALS
        .try_with(|credentials| credentials.0.get(name).cloned())
        .ok()
        .flatten()
        .map_or_else(|| std::env::var(name), Ok)
}

/// Every credential in scope whose name starts with `prefix`.
pub(crate) fn supplied_with_prefix(prefix: &str) -> BTreeMap<String, String> {
    CREDENTIALS
        .try_with(|credentials| {
            credentials
                .0
                .iter()
                .filter(|(name, _)| name.starts_with(prefix))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default()
}
