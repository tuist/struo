use std::sync::{Arc, OnceLock};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// A slot that bounds how many network transfers hold descriptors at once.
pub type TransferSlot = OwnedSemaphorePermit;

/// Fetches and downloads hold lock files, a connection and partial outputs
/// while they wait on the network, and resource admission bounds them by
/// memory alone. A lockfile of hundreds of packages would start them all at
/// once and exhaust the descriptor limit, which macOS sets to 256, so each
/// transfer holds one of a sixteenth of the soft limit's slots. Take the slot
/// before a resource permit or a worker lane, as every transfer does, so a
/// holder of one never waits for a slot.
pub async fn transfer_slot() -> TransferSlot {
    static SLOTS: OnceLock<Arc<Semaphore>> = OnceLock::new();
    Arc::clone(SLOTS.get_or_init(|| Arc::new(Semaphore::new(concurrent_transfers()))))
        .acquire_owned()
        .await
        .expect("transfer slot semaphore is never closed")
}

fn concurrent_transfers() -> usize {
    const MAX_SLOTS: usize = 1024;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(current) = rustix::process::getrlimit(rustix::process::Resource::Nofile).current {
        return usize::try_from(current / 16)
            .unwrap_or(MAX_SLOTS)
            .clamp(1, MAX_SLOTS);
    }
    MAX_SLOTS
}
