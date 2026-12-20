//! The per-step credential and egress proxy.
//!
//! An agent or candidate step reaches the network only through one of these.
//! It has two modes, both bound to a random per-step token:
//!
//! - **Upstreams** forward plain HTTP requests from the sandbox to a declared
//!   HTTPS service, adding a credential the sandbox never sees, and only for
//!   the declared methods, paths, and request bodies.
//! - **Tunnels** forward `CONNECT` requests to hosts on the step's allowlist,
//!   without credentials, after checking the destination address and the TLS
//!   server name.
//!
//! Both count against the step's budgets and leave an audit record. Nothing
//! here names a provider: harness and toolchain modules supply the policy.

mod address;
mod audit;
mod policy;
mod server;
mod sni;
mod tunnel;
mod upstream;

pub use audit::{ProxyAuditRecord, ProxyRequestKind};
pub use policy::{
    AllowedHost, BodyPolicy, BodyValueRule, ProxyBudgets, ProxyError, ProxyPolicy, UpstreamPolicy,
};
pub use server::StepProxy;

#[cfg(test)]
mod tests;
