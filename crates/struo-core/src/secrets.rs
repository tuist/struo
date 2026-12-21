//! Declared secrets: where a value comes from, how Struo resolves it on the
//! machine running a loop, and how resolved values are kept out of anything
//! Struo records or publishes.
//!
//! Nothing here names a secret manager. A source is one of three generic
//! readers (an environment variable, a command, a file), a deferral to the
//! user's configuration, or a reference in a workspace secret provider, whose
//! Starlark module turns it into a generic reader.

mod redact;
mod resolve;
mod source;
#[cfg(test)]
mod tests;

pub use redact::Redactor;
pub use resolve::{resolve_secret, ResolvedSecret, SecretAccess, SecretContext, SecretValue};
pub use source::{
    valid_provider_name, validate_user_secret_sources, SecretError, SecretProviders, SecretSource,
    SecretSpec, MIN_SECRET_BYTES,
};
