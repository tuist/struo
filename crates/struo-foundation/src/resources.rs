//! Resource accounting for local and remote action scheduling.

mod demand;
mod limits;
mod pool;
mod queue;
mod request;
mod transfers;

pub use demand::CpuDemand;
pub use limits::{memory_headroom, ResourceLimits};
pub use pool::JobserverClient;
pub use pool::{EvictableCache, ResourcePermit, ResourcePool};
pub use request::{ResourceRequest, DEFAULT_ACTION_MEMORY_BYTES};
pub use transfers::{transfer_slot, TransferSlot};
