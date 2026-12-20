//! Declared secrets: where a value comes from, how Struo resolves it on the
//! machine running a loop, and how resolved values are kept out of anything
//! Struo records or publishes.
//!
//! Nothing here names a secret manager. A source is one of three generic
//! readers (an environment variable, a command, a file) or a deferral to the
//! user's configuration; Starlark modules build 1Password, cloud secret
//! managers, and keychains on top of them.

mod redact;
mod resolve;
mod source;
#[cfg(test)]
mod tests;

pub use redact::Redactor;
pub use resolve::{resolve_secret, ResolvedSecret, SecretContext, SecretValue};
pub use source::{
    validate_user_secret_sources, SecretError, SecretSource, SecretSpec, MIN_SECRET_BYTES,
};
