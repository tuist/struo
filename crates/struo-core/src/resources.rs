//! Resource accounting for local and remote action scheduling.

mod limits;
mod pool;
mod queue;
mod request;
mod transfers;

pub use limits::ResourceLimits;
pub(crate) use pool::JobserverClient;
pub use pool::{EvictableCache, ResourcePermit, ResourcePool};
pub use request::{ResourceRequest, DEFAULT_ACTION_MEMORY_BYTES};
pub use transfers::{transfer_slot, TransferSlot};
