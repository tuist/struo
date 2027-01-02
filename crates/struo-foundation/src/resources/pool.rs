use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::task::{Poll, Waker};
use std::time::Instant;

use tracing::{debug, trace};

// Keep existing STRUO_LOG filters working across the crate boundary.
const LOG_TARGET: &str = "struo_core::resources::pool";

use super::queue::Queue;
use super::{ResourceLimits, ResourceRequest};
use crate::Result;

mod cache;
mod jobserver;
pub use cache::EvictableCache;
pub use jobserver::JobserverClient;

#[cfg(unix)]
type ReclaimTask = (
    tokio::runtime::Handle,
    Weak<ResourcePool>,
    std::os::fd::OwnedFd,
);

#[cfg(not(unix))]
type ReclaimTask = ();

#[derive(Debug, Default)]
struct PoolState {
    queue: Queue,
    jobserver: jobserver::JobserverSlot,
    /// Whether the backing reservation shrinks to what admitted work uses.
    retired: bool,
    reclaimer_armed: bool,
    runtime: Option<tokio::runtime::Handle>,
    pool_weak: Option<Weak<ResourcePool>>,
}

impl PoolState {
    fn sync_jobserver(&mut self) {
        self.jobserver.sync(self.queue.used_cpu_slots());
    }

    fn dispatch_and_sync(
        &mut self,
        limits: &ResourceLimits,
    ) -> (Vec<Waker>, Option<ReclaimTask>, bool) {
        if self.queue.used_cpu_slots() == 0 {
            self.jobserver.sync(0);
        }
        let pending_cpu = self.queue.pending_cpu_slots();
        let can_reclaim = cfg!(unix) && self.runtime.is_some() && self.pool_weak.is_some();
        let borrowed = if pending_cpu > 0 && can_reclaim {
            let target = self
                .queue
                .used_cpu_slots()
                .saturating_add(pending_cpu)
                .min(limits.cpu_slots);
            self.jobserver.reclaim_for(target)
        } else {
            0
        };
        let (wakers, cpu_starved) = self.queue.dispatch_with_borrowed(limits, borrowed);
        let need_borrowed_tokens = borrowed > 0
            && cpu_starved
            && self.jobserver.has_borrowed()
            && self.queue.used_cpu_slots() > 0;
        if !need_borrowed_tokens {
            self.jobserver.sync(self.queue.used_cpu_slots());
        }
        let spawn = if need_borrowed_tokens && !self.reclaimer_armed {
            #[cfg(unix)]
            {
                if let (Some(runtime), Some(weak), Some(fd)) = (
                    self.runtime.clone(),
                    self.pool_weak.clone(),
                    self.jobserver.reclaim_fd(),
                ) {
                    self.reclaimer_armed = true;
                    Some((runtime, weak, fd))
                } else {
                    None
                }
            }
            #[cfg(not(unix))]
            {
                None
            }
        } else {
            None
        };
        (wakers, spawn, need_borrowed_tokens)
    }
}

/// Admission control over a [`ResourceLimits`] budget.
///
/// Requests are admitted in arrival order. A request that cannot start yet
/// keeps its claim on the capacity it needs, so a stream of small requests
/// can never starve an older large one; later requests only start beside it
/// when they need capacity it is not waiting for.
#[derive(Debug)]
pub struct ResourcePool {
    limits: ResourceLimits,
    state: Mutex<PoolState>,
    caches: Mutex<Vec<Weak<dyn EvictableCache>>>,
    /// What this pool's budget is reserved from.
    backing: Option<ResourcePermit>,
}

impl ResourcePool {
    /// Build an empty pool over `limits`.
    pub fn new(limits: ResourceLimits) -> Self {
        let limits = ResourceLimits {
            cpu_slots: limits.cpu_slots.max(1),
            ..limits
        };
        Self {
            limits,
            state: Mutex::new(PoolState::default()),
            caches: Mutex::new(Vec::new()),
            backing: None,
        }
    }

    /// Build a pool whose budget `backing` reserves from another pool. The
    /// reservation lasts as long as this pool, which every permit it admits
    /// keeps alive, so work that outlives its caller stays accounted for.
    #[must_use]
    pub fn backed_by(limits: ResourceLimits, backing: ResourcePermit) -> Self {
        Self {
            backing: Some(backing),
            ..Self::new(limits)
        }
    }

    /// Return the backing memory that no admitted work uses, now and as that
    /// work ends. Call it once the work this pool was made for has stopped, so
    /// cleanup that is still running holds only its own memory.
    pub fn retire(&self) {
        let mut state = self.lock_state();
        state.retired = true;
        self.redistribute(state);
    }

    /// See [`ResourceLimits::max_parallel_actions`].
    pub fn max_parallel_actions(&self) -> usize {
        self.limits.max_parallel_actions()
    }

    /// See [`ResourceLimits::max_admitted_actions`].
    pub fn max_admitted_actions(&self) -> usize {
        self.limits.max_admitted_actions()
    }

    /// Copy of the budget this pool admits against.
    pub fn limits(&self) -> ResourceLimits {
        self.limits.clone()
    }

    /// Wait for `request`, treated as an estimate: dimensions larger than
    /// the pool are clamped so the request can always eventually run alone.
    pub async fn acquire(self: &Arc<Self>, request: ResourceRequest) -> ResourcePermit {
        self.acquire_with_priority(request, crate::resource_scope::current_priority())
            .await
    }

    /// Wait for `request` with a scheduling `priority` (higher values are
    /// admitted before lower ones; equal priorities remain FIFO).
    pub async fn acquire_with_priority(
        self: &Arc<Self>,
        request: ResourceRequest,
        priority: usize,
    ) -> ResourcePermit {
        self.admit(request.bounded_by(&self.limits), priority, true, None)
            .await
    }

    /// Wait for `request` on behalf of something that outlives one action and
    /// needs more actions admitted here before it can end, such as a machine
    /// that later commands run on. The request is clamped so `room` bytes
    /// always stay free for that work, or one ordinary action if that is more, and holds nothing back while it waits.
    /// Starting is therefore not guaranteed while other work keeps the pool
    /// full.
    pub async fn acquire_standing(
        self: &Arc<Self>,
        request: ResourceRequest,
        room: u64,
    ) -> Result<ResourcePermit> {
        let room = room.max(self.limits.undeclared_memory_bytes());
        let request = request.standing_within(&self.limits, room)?;
        Ok(self.admit(request, 0, true, Some(room)).await)
    }

    /// Wait for `request`, treated as a minimum. A dimension the pool can
    /// never provide fails immediately instead of being clamped.
    pub async fn acquire_required(
        self: &Arc<Self>,
        request: ResourceRequest,
    ) -> Result<ResourcePermit> {
        self.acquire_required_with_priority(request, crate::resource_scope::current_priority())
            .await
    }

    /// Like [`acquire_required`](Self::acquire_required), admitting higher
    /// `priority` waiters ahead of lower-priority ones.
    pub async fn acquire_required_with_priority(
        self: &Arc<Self>,
        request: ResourceRequest,
        priority: usize,
    ) -> Result<ResourcePermit> {
        let request = request.required_within(&self.limits)?;
        Ok(self.admit(request, priority, true, None).await)
    }

    #[cfg(target_os = "linux")]
    pub async fn acquire_worker(
        self: &Arc<Self>,
        resident_bytes: u64,
        request: ResourceRequest,
    ) -> Result<(ResourcePermit, ResourcePermit)> {
        let request = request.required_within(&self.limits)?;
        let mut combined = request.clone();
        combined.memory_bytes = resident_bytes
            .checked_add(request.memory_bytes)
            .ok_or_else(|| crate::Error::ResourceRequirementUnsatisfied {
                resource: "memory bytes (worker total overflow)".into(),
                requested: u64::MAX,
                capacity: self.limits.memory_bytes,
            })?;
        let mut active = self.acquire_required(combined).await?;
        // Split the single grant without touching queue usage or dispatch.
        Arc::get_mut(&mut active.reservation)
            .expect("new grant is exclusive")
            .request = request;
        let resident = ResourcePermit {
            reservation: Arc::new(Reservation {
                pool: Arc::clone(self),
                request: ResourceRequest {
                    cpu_slots: 0,
                    memory_bytes: resident_bytes,
                    slots: BTreeMap::new(),
                },
                standing: false,
                cpu_slots_released: AtomicBool::new(false),
                memory_released: AtomicU64::new(0),
            }),
            owners: Vec::new(),
        };
        Ok((resident, active))
    }

    #[cfg(target_os = "linux")]
    pub fn try_acquire_worker_request(
        self: &Arc<Self>,
        request: ResourceRequest,
    ) -> Result<Option<ResourcePermit>> {
        let request = request.required_within(&self.limits)?;
        let mut state = self.lock_state();
        if state.queue.used_cpu_slots() == 0 {
            state.jobserver.sync(0);
        }
        let borrowed = if request.cpu_slots > 0 {
            let target = state
                .queue
                .used_cpu_slots()
                .saturating_add(request.cpu_slots)
                .min(self.limits.cpu_slots);
            state.jobserver.reclaim_for(target)
        } else {
            0
        };
        if !state.queue.try_grant(&self.limits, borrowed, &request) {
            if !state.reclaimer_armed {
                state.sync_jobserver();
            }
            return Ok(None);
        }
        if !state.reclaimer_armed {
            state.sync_jobserver();
        }
        drop(state);
        Ok(Some(ResourcePermit {
            reservation: Arc::new(Reservation {
                pool: Arc::clone(self),
                request,
                standing: false,
                cpu_slots_released: AtomicBool::new(false),
                memory_released: AtomicU64::new(0),
            }),
            owners: Vec::new(),
        }))
    }

    pub async fn acquire_client(
        self: &Arc<Self>,
        memory_bytes: u64,
        slots: BTreeMap<String, usize>,
    ) -> ResourcePermit {
        let mut request = ResourceRequest {
            cpu_slots: 0,
            memory_bytes,
            slots,
        }
        .bounded_by(&self.limits);
        // Client requests reserve buffers and host-wide slots, not guest CPUs.
        request.cpu_slots = 0;
        self.admit(
            request,
            crate::resource_scope::current_priority(),
            true,
            None,
        )
        .await
    }

    async fn admit(
        self: &Arc<Self>,
        request: ResourceRequest,
        priority: usize,
        evict: bool,
        standing: Option<u64>,
    ) -> ResourcePermit {
        let mut ticket = Ticket {
            pool: self,
            id: None,
            queued_at: Instant::now(),
        };
        let (wakers, spawn, pressure) = {
            let mut state = self.lock_state();
            if state.runtime.is_none() {
                state.runtime = tokio::runtime::Handle::try_current().ok();
            }
            if state.pool_weak.is_none() {
                state.pool_weak = Some(Arc::downgrade(self));
            }
            let id = if let Some(room) = standing {
                state.queue.enqueue_standing(request.clone(), room)
            } else {
                state.queue.enqueue_with_priority(request.clone(), priority)
            };
            ticket.id = Some(id);
            let (wakers, spawn, _) = state.dispatch_and_sync(&self.limits);
            trace!(
                target: LOG_TARGET,
                request_cpu_slots = request.cpu_slots,
                request_memory_bytes = request.memory_bytes,
                request_slots = ?request.slots,
                waiting = state.queue.waiting(),
                "resource request queued"
            );
            (
                wakers,
                spawn,
                evict && state.queue.memory_pressure(&self.limits),
            )
        };
        wake(wakers);
        spawn_reclaimer(spawn);
        if pressure {
            self.evict_caches();
        }
        let mut waited = false;
        std::future::poll_fn(|cx| {
            let admitted = ticket.poll(cx.waker());
            waited |= admitted.is_pending();
            admitted
        })
        .await;
        ticket.id = None;
        let waited_ms = u64::try_from(ticket.queued_at.elapsed().as_millis()).unwrap_or(u64::MAX);
        if waited || request.schedules_work() {
            debug!(
                target: LOG_TARGET,
                request_cpu_slots = request.cpu_slots,
                request_memory_bytes = request.memory_bytes,
                request_slots = ?request.slots,
                waited_ms,
                "resource request acquired"
            );
        } else {
            trace!(
                target: LOG_TARGET,
                request_cpu_slots = request.cpu_slots,
                request_memory_bytes = request.memory_bytes,
                request_slots = ?request.slots,
                waited_ms,
                "resource request acquired"
            );
        }
        ResourcePermit {
            reservation: Arc::new(Reservation {
                pool: Arc::clone(self),
                request,
                standing: standing.is_some(),
                cpu_slots_released: AtomicBool::new(false),
                memory_released: AtomicU64::new(0),
            }),
            owners: Vec::new(),
        }
    }

    /// Whether queued claims exceed the memory currently available. An
    /// evictable owner can recheck this under its own lock before parking a
    /// reservation, so pressure observed while it was busy is not lost.
    /// This does not change admission or invoke eviction callbacks.
    #[must_use]
    pub fn has_queued_memory_pressure(&self) -> bool {
        self.lock_state().queue.memory_pressure(&self.limits)
    }

    fn lock_state(&self) -> MutexGuard<'_, PoolState> {
        // Accounting stays consistent under a panic elsewhere, and a permit
        // released while unwinding must not panic again.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn jobserver_client(&self) -> Option<jobserver::JobserverClient> {
        let mut state = self.lock_state();
        let used = state.queue.used_cpu_slots();
        state.jobserver.client(self.limits.cpu_slots, used)
    }

    pub fn rebalance_jobserver(&self) {
        self.lock_state().sync_jobserver();
    }

    fn release(&self, request: &ResourceRequest, standing: bool) {
        let mut state = self.lock_state();
        if standing {
            state.queue.release_standing(request);
        } else {
            state.queue.release(request);
        }
        self.redistribute(state);
    }

    /// Hand capacity that became free to waiters, or back to the pool it came
    /// from.
    fn redistribute(&self, mut state: MutexGuard<'_, PoolState>) {
        let (wakers, spawn, _) = state.dispatch_and_sync(&self.limits);
        let kept = state.retired.then(|| state.queue.used_memory_bytes());
        drop(state);
        wake(wakers);
        spawn_reclaimer(spawn);
        if let (Some(kept), Some(backing)) = (kept, &self.backing) {
            backing.shrink_memory(kept);
        }
    }

    #[cfg(unix)]
    fn reclaim_jobserver_tokens(&self) -> bool {
        let mut state = self.lock_state();
        let (wakers, _, keep_watching) = state.dispatch_and_sync(&self.limits);
        if !keep_watching {
            state.reclaimer_armed = false;
        }
        let kept = state.retired.then(|| state.queue.used_memory_bytes());
        drop(state);
        wake(wakers);
        if let (Some(kept), Some(backing)) = (kept, &self.backing) {
            backing.shrink_memory(kept);
        }
        keep_watching
    }

    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        self.lock_state().queue.waiting()
    }

    #[cfg(test)]
    pub(super) fn is_idle(&self) -> bool {
        self.lock_state().queue.is_idle()
    }

    #[cfg(test)]
    pub(super) fn used(&self) -> (usize, u64) {
        self.lock_state().queue.used()
    }
}

fn wake(wakers: Vec<Waker>) {
    for waker in wakers {
        waker.wake();
    }
}

#[cfg(unix)]
struct ArmedGuard {
    pool: Weak<ResourcePool>,
    armed: bool,
}

#[cfg(unix)]
impl Drop for ArmedGuard {
    fn drop(&mut self) {
        if self.armed {
            if let Some(pool) = self.pool.upgrade() {
                pool.lock_state().reclaimer_armed = false;
            }
        }
    }
}

#[cfg(unix)]
fn spawn_reclaimer(task: Option<ReclaimTask>) {
    let Some((runtime, weak, fd)) = task else {
        return;
    };
    runtime.spawn(async move {
        let mut guard = ArmedGuard {
            pool: weak.clone(),
            armed: true,
        };
        let Ok(async_fd) =
            tokio::io::unix::AsyncFd::with_interest(fd, tokio::io::Interest::READABLE)
        else {
            return;
        };
        loop {
            let Ok(mut ready) = async_fd.readable().await else {
                break;
            };
            ready.clear_ready();
            let Some(pool) = weak.upgrade() else {
                break;
            };
            if !pool.reclaim_jobserver_tokens() {
                guard.armed = false;
                break;
            }
        }
    });
}

#[cfg(not(unix))]
fn spawn_reclaimer(_task: Option<ReclaimTask>) {}

/// A queued request. Dropping it before it is admitted withdraws the
/// request, and returns capacity granted after the caller stopped waiting.
struct Ticket<'a> {
    pool: &'a ResourcePool,
    id: Option<u64>,
    queued_at: Instant,
}

impl Ticket<'_> {
    fn poll(&mut self, waker: &Waker) -> Poll<()> {
        let id = self.id.expect("a polled ticket is queued");
        self.pool.lock_state().queue.poll(id, waker)
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        let Some(id) = self.id else {
            return;
        };
        let mut state = self.pool.lock_state();
        if !state.queue.cancel(id) {
            return;
        }
        self.pool.redistribute(state);
        debug!(
            target: LOG_TARGET,
            waited_ms = u64::try_from(self.queued_at.elapsed().as_millis()).unwrap_or(u64::MAX),
            "resource request withdrawn"
        );
    }
}

/// Proof that a request was admitted.
///
/// Releasing is tied to `Drop`, so a panicking or cancelled action cannot
/// leak its reservation and starve the pool.
#[derive(Clone)]
pub struct ResourcePermit {
    reservation: Arc<Reservation>,
    owners: Vec<Arc<dyn Send + Sync>>,
}

impl std::fmt::Debug for ResourcePermit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ResourcePermit")
            .field("request", self.request())
            .finish_non_exhaustive()
    }
}

impl ResourcePermit {
    /// Whether this reservation is charged to the supplied pool.
    #[must_use]
    pub fn belongs_to(&self, pool: &Arc<ResourcePool>) -> bool {
        Arc::ptr_eq(&self.reservation.pool, pool)
    }

    /// Release the CPU slots held by this permit while keeping its memory and
    /// named-slot reservations until the permit is dropped.
    pub fn release_cpu_slots(&self) {
        let cpu_slots = self.reservation.request.cpu_slots;
        if cpu_slots == 0
            || self
                .reservation
                .cpu_slots_released
                .swap(true, Ordering::AcqRel)
        {
            return;
        }
        self.reservation.pool.release(
            &ResourceRequest::new(cpu_slots, 0),
            self.reservation.standing,
        );
        debug!(target: LOG_TARGET, request_cpu_slots = cpu_slots, "resource cpu slots released");
    }

    /// The CPU slots this permit still reserves.
    #[must_use]
    pub fn held_cpu_slots(&self) -> usize {
        if self.reservation.cpu_slots_released.load(Ordering::Acquire) {
            return 0;
        }
        self.reservation.request.cpu_slots
    }

    /// Release all but `bytes` of the memory held by this permit.
    fn shrink_memory(&self, bytes: u64) {
        let unused = self.reservation.request.memory_bytes.saturating_sub(bytes);
        let released = self
            .reservation
            .memory_released
            .fetch_max(unused, Ordering::AcqRel);
        if unused > released {
            self.reservation.pool.release(
                &ResourceRequest {
                    cpu_slots: 0,
                    memory_bytes: unused - released,
                    slots: BTreeMap::new(),
                },
                self.reservation.standing,
            );
        }
    }

    pub fn request(&self) -> &ResourceRequest {
        &self.reservation.request
    }

    pub fn jobserver_client(&self) -> Option<jobserver::JobserverClient> {
        (self.reservation.request.cpu_slots == 1
            && !self.reservation.cpu_slots_released.load(Ordering::Acquire))
        .then(|| self.reservation.pool.jobserver_client())
        .flatten()
    }

    pub fn rebalance_jobserver(&self) {
        if self.reservation.request.cpu_slots > 0
            && !self.reservation.cpu_slots_released.load(Ordering::Acquire)
        {
            self.reservation.pool.rebalance_jobserver();
        }
    }

    #[cfg(target_os = "linux")]
    pub fn is_exclusive(&self) -> bool {
        Arc::strong_count(&self.reservation) == 1
    }

    #[must_use]
    pub fn with_lifetime_owner(mut self, owner: impl Send + Sync + 'static) -> Self {
        self.owners.push(Arc::new(owner));
        self
    }

    pub fn try_additional_default(&self) -> Option<Self> {
        use futures::FutureExt;
        let mut extra = self
            .reservation
            .pool
            .acquire(ResourceRequest::default())
            .now_or_never()?;
        extra.owners.clone_from(&self.owners);
        Some(extra)
    }

    pub fn try_additional_default_without_eviction(&self) -> Option<Self> {
        use futures::FutureExt;
        let pool = &self.reservation.pool;
        let request = ResourceRequest::default().bounded_by(&pool.limits);
        let mut extra = pool.admit(request, 0, false, None).now_or_never()?;
        extra.owners.clone_from(&self.owners);
        Some(extra)
    }
}

#[derive(Debug)]
struct Reservation {
    pool: Arc<ResourcePool>,
    request: ResourceRequest,
    /// Whether [`ResourcePool::acquire_standing`] granted it.
    standing: bool,
    cpu_slots_released: AtomicBool,
    memory_released: AtomicU64,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut remaining = self.request.clone();
        if self.cpu_slots_released.load(Ordering::Acquire) {
            remaining.cpu_slots = 0;
        }
        remaining.memory_bytes -= self.memory_released.load(Ordering::Acquire);
        self.pool.release(&remaining, self.standing);
        if remaining.schedules_work() {
            debug!(target: LOG_TARGET, request_cpu_slots = remaining.cpu_slots, request_memory_bytes = remaining.memory_bytes,
                request_slots = ?remaining.slots, "resource request released");
        } else {
            trace!(target: LOG_TARGET, request_cpu_slots = remaining.cpu_slots, request_memory_bytes = remaining.memory_bytes,
                request_slots = ?remaining.slots, "resource request released");
        }
    }
}

#[cfg(test)]
mod tests;
