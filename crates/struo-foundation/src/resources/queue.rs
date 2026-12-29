use std::collections::{BTreeMap, VecDeque};
use std::task::{Poll, Waker};

use super::{ResourceLimits, ResourceRequest};

/// Capacity currently granted, across every axis the pool admits.
#[derive(Debug, Default)]
struct Usage {
    cpu_slots: usize,
    memory_bytes: u64,
    /// Entries are created on first use and kept to avoid churn under load.
    slots: BTreeMap<String, usize>,
}

impl Usage {
    fn add(&mut self, request: &ResourceRequest) {
        self.cpu_slots += request.cpu_slots;
        self.memory_bytes = self.memory_bytes.saturating_add(request.memory_bytes);
        for (name, count) in &request.slots {
            *self.slots.entry(name.clone()).or_insert(0) += count;
        }
    }

    fn remove(&mut self, request: &ResourceRequest) {
        self.cpu_slots = self.cpu_slots.saturating_sub(request.cpu_slots);
        self.memory_bytes = self.memory_bytes.saturating_sub(request.memory_bytes);
        for (name, count) in &request.slots {
            if let Some(used) = self.slots.get_mut(name) {
                *used = used.saturating_sub(*count);
            }
        }
    }
}

#[derive(Debug)]
struct Waiter {
    id: u64,
    priority: usize,
    request: ResourceRequest,
    /// The memory a standing request leaves free, see
    /// [`Queue::enqueue_standing`]. `None` for an ordinary request.
    standing: Option<u64>,
    granted: bool,
    waker: Option<Waker>,
}

impl Waiter {
    /// Whether later waiters must leave this one the capacity it needs. A
    /// waiter that cannot start before a standing grant ends must not hold
    /// back the work that lets the grant end.
    fn reserves(&self, limits: &ResourceLimits, standing: &Usage) -> bool {
        self.standing.is_none() && Free::new(limits, standing).fits(&self.request)
    }
}

/// Priority-ordered FIFO admission with reservations.
///
/// Waiters are considered in descending priority order, and arrival order
/// within the same priority. A waiter that does not fit reserves what it
/// needs from the capacity that is free, so a stream of small requests can
/// never starve an older or higher-priority large one; later waiters only
/// start beside it when they need capacity it is not waiting for. Grants are
/// recorded here before the waiter observes them, so a waiter dropped
/// between grant and observation hands its capacity back.
#[derive(Debug, Default)]
pub(super) struct Queue {
    used: Usage,
    /// The part of `used` that standing grants hold.
    standing: Usage,
    waiters: VecDeque<Waiter>,
    next_id: u64,
}

impl Queue {
    #[cfg(test)]
    pub(super) fn enqueue(&mut self, request: ResourceRequest) -> u64 {
        self.enqueue_with_priority(request, 0)
    }

    pub(super) fn enqueue_with_priority(
        &mut self,
        request: ResourceRequest,
        priority: usize,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let waiter = Waiter {
            id,
            priority,
            request,
            standing: None,
            granted: false,
            waker: None,
        };
        if priority == 0 {
            self.waiters.push_back(waiter);
        } else if let Some(index) = self
            .waiters
            .iter()
            .position(|existing| !existing.granted && existing.priority < priority)
        {
            self.waiters.insert(index, waiter);
        } else {
            self.waiters.push_back(waiter);
        }
        id
    }

    /// Queue a request whose holder waits for other work admitted here before
    /// it gives the capacity back. It is granted only when a CPU slot and `room`
    /// bytes stay free beside it, and reserves nothing while it waits, so neither
    /// the grant nor the wait can stop that work.
    pub(super) fn enqueue_standing(&mut self, request: ResourceRequest, room: u64) -> u64 {
        let id = self.enqueue_with_priority(request, 0);
        let index = self.position(id).expect("the waiter was just queued");
        self.waiters[index].standing = Some(room);
        id
    }

    /// `Ready` once the waiter was granted, removing it from the queue.
    pub(super) fn poll(&mut self, id: u64, waker: &Waker) -> Poll<()> {
        let Some(index) = self.position(id) else {
            unreachable!("resource waiter {id} polled after it left the queue");
        };
        if self.waiters[index].granted {
            self.waiters.remove(index);
            return Poll::Ready(());
        }
        let waiter = &mut self.waiters[index];
        if !waiter
            .waker
            .as_ref()
            .is_some_and(|known| known.will_wake(waker))
        {
            waiter.waker = Some(waker.clone());
        }
        Poll::Pending
    }

    /// Abandon a waiter. Capacity it was granted but never observed
    /// returns to the pool. Returns whether anything changed.
    pub(super) fn cancel(&mut self, id: u64) -> bool {
        let Some(index) = self.position(id) else {
            return false;
        };
        let waiter = self.waiters.remove(index).expect("waiter index is valid");
        if waiter.granted && waiter.standing.is_some() {
            self.release_standing(&waiter.request);
        } else if waiter.granted {
            self.release(&waiter.request);
        }
        true
    }

    pub(super) fn release(&mut self, request: &ResourceRequest) {
        self.used.remove(request);
    }

    pub(super) fn release_standing(&mut self, request: &ResourceRequest) {
        self.used.remove(request);
        self.standing.remove(request);
    }

    #[cfg(target_os = "linux")]
    pub(super) fn try_grant(
        &mut self,
        limits: &ResourceLimits,
        borrowed_cpu_slots: usize,
        request: &ResourceRequest,
    ) -> bool {
        let mut free = Free::new_with_borrowed(limits, &self.used, borrowed_cpu_slots);
        for waiter in self.waiters.iter().filter(|waiter| !waiter.granted) {
            if waiter.reserves(limits, &self.standing) {
                free.take(&waiter.request);
            }
        }
        if !free.fits(request) {
            return false;
        }
        self.used.add(request);
        true
    }

    /// Grant every waiter that fits without taking capacity an earlier
    /// waiter is waiting for. Returns the wakers to call after unlocking.
    #[cfg(test)]
    pub(super) fn dispatch(&mut self, limits: &ResourceLimits) -> Vec<Waker> {
        self.dispatch_with_borrowed(limits, 0).0
    }

    /// Grant every waiter that fits without taking capacity an earlier
    /// waiter is waiting for. Also reports whether at least one remaining
    /// waiter is blocked specifically by `cpu_slots` (so reclaiming borrowed
    /// jobserver tokens can unblock it).
    pub(super) fn dispatch_with_borrowed(
        &mut self,
        limits: &ResourceLimits,
        borrowed_cpu_slots: usize,
    ) -> (Vec<Waker>, bool) {
        let mut free = Free::new_with_borrowed(limits, &self.used, borrowed_cpu_slots);
        let mut cpu_blocked_memory_floor = 0_u64;
        let mut cpu_starved = false;
        let mut granted = Vec::new();
        let mut wakers = Vec::new();
        for waiter in &mut self.waiters {
            if waiter.granted {
                continue;
            }
            if let Some(room) = waiter.standing {
                let mut with_room = waiter.request.clone();
                with_room.cpu_slots += 1;
                with_room.memory_bytes = with_room
                    .memory_bytes
                    .saturating_add(room)
                    .saturating_add(cpu_blocked_memory_floor);
                if free.fits(&with_room) {
                    free.take(&waiter.request);
                    self.standing.add(&waiter.request);
                    waiter.granted = true;
                    granted.push(&waiter.request);
                    wakers.extend(waiter.waker.take());
                } else if free.blocked_only_on_cpu(&with_room) {
                    cpu_starved = true;
                }
                continue;
            }
            let fits = free.fits(&waiter.request)
                && (waiter.request.cpu_slots > 0
                    || free.memory_bytes.is_none_or(|free_mem| {
                        free_mem.saturating_sub(waiter.request.memory_bytes)
                            >= cpu_blocked_memory_floor
                    }));
            if fits {
                free.take(&waiter.request);
                waiter.granted = true;
                granted.push(&waiter.request);
                wakers.extend(waiter.waker.take());
            } else if !waiter.reserves(limits, &self.standing) {
                // It waits for a standing grant to end.
            } else if waiter.request.cpu_slots > free.cpu_slots
                && free
                    .memory_bytes
                    .is_none_or(|free_mem| waiter.request.memory_bytes <= free_mem)
            {
                if free.blocked_only_on_cpu(&waiter.request) {
                    cpu_starved = true;
                }
                // A waiter blocked on CPU cannot start until a CPU slot frees
                // up; keep enough headroom for the largest such waiter without
                // letting a long CPU queue drain all free memory from 0-CPU
                // preparation/materialization work.
                free.take_cpu_and_slots(&waiter.request);
                cpu_blocked_memory_floor =
                    cpu_blocked_memory_floor.max(waiter.request.memory_bytes);
            } else {
                free.take(&waiter.request);
            }
        }
        for request in granted {
            self.used.add(request);
        }
        (wakers, cpu_starved)
    }

    pub(super) fn waiting(&self) -> usize {
        self.waiters.iter().filter(|waiter| !waiter.granted).count()
    }

    pub(super) fn memory_pressure(&self, limits: &ResourceLimits) -> bool {
        if limits.memory_bytes == 0 {
            return false;
        }
        let mut free = limits.memory_bytes.saturating_sub(self.used.memory_bytes);
        self.waiters
            .iter()
            .filter(|waiter| !waiter.granted)
            .any(|waiter| {
                let fits = waiter.request.memory_bytes <= free;
                free = free.saturating_sub(waiter.request.memory_bytes);
                !fits
            })
    }

    fn position(&self, id: u64) -> Option<usize> {
        self.waiters.iter().position(|waiter| waiter.id == id)
    }

    pub(super) fn used_cpu_slots(&self) -> usize {
        self.used.cpu_slots
    }

    pub(super) fn pending_cpu_slots(&self) -> usize {
        self.waiters
            .iter()
            .filter(|waiter| !waiter.granted)
            .fold(0usize, |sum, waiter| {
                let needed = waiter
                    .request
                    .cpu_slots
                    .saturating_add(usize::from(waiter.standing.is_some()));
                sum.saturating_add(needed)
            })
    }

    #[cfg(test)]
    pub(super) fn is_idle(&self) -> bool {
        self.waiters.is_empty()
            && self.used.cpu_slots == 0
            && self.used.memory_bytes == 0
            && self.used.slots.values().all(|count| *count == 0)
    }

    pub(super) fn used_memory_bytes(&self) -> u64 {
        self.used.memory_bytes
    }

    #[cfg(test)]
    pub(super) fn used(&self) -> (usize, u64) {
        (self.used.cpu_slots, self.used.memory_bytes)
    }
}

/// Capacity not yet granted or reserved during one dispatch pass.
struct Free<'a> {
    limits: &'a ResourceLimits,
    used: &'a Usage,
    cpu_slots: usize,
    memory_bytes: Option<u64>,
    slots: BTreeMap<String, usize>,
}

impl<'a> Free<'a> {
    fn new(limits: &'a ResourceLimits, used: &'a Usage) -> Self {
        Self::new_with_borrowed(limits, used, 0)
    }

    fn new_with_borrowed(
        limits: &'a ResourceLimits,
        used: &'a Usage,
        borrowed_cpu_slots: usize,
    ) -> Self {
        Self {
            limits,
            used,
            cpu_slots: limits
                .cpu_slots
                .saturating_sub(used.cpu_slots)
                .saturating_sub(borrowed_cpu_slots),
            memory_bytes: (limits.memory_bytes != 0)
                .then(|| limits.memory_bytes.saturating_sub(used.memory_bytes)),
            slots: BTreeMap::new(),
        }
    }

    fn slot(&mut self, name: &str) -> &mut usize {
        if !self.slots.contains_key(name) {
            let used = self.used.slots.get(name).copied().unwrap_or(0);
            let free = self.limits.slot_capacity(name).saturating_sub(used);
            self.slots.insert(name.to_string(), free);
        }
        self.slots
            .get_mut(name)
            .expect("slot entry was just inserted")
    }

    fn fits(&mut self, request: &ResourceRequest) -> bool {
        request.cpu_slots <= self.cpu_slots
            && self
                .memory_bytes
                .is_none_or(|free| request.memory_bytes <= free)
            && request
                .slots
                .iter()
                .all(|(name, count)| *count <= *self.slot(name))
    }

    fn blocked_only_on_cpu(&mut self, request: &ResourceRequest) -> bool {
        request.cpu_slots > self.cpu_slots
            && self
                .memory_bytes
                .is_none_or(|free| request.memory_bytes <= free)
            && request
                .slots
                .iter()
                .all(|(name, count)| *count <= *self.slot(name))
    }

    fn take(&mut self, request: &ResourceRequest) {
        self.take_cpu_and_slots(request);
        if let Some(free) = &mut self.memory_bytes {
            *free = free.saturating_sub(request.memory_bytes);
        }
    }

    fn take_cpu_and_slots(&mut self, request: &ResourceRequest) {
        self.cpu_slots = self.cpu_slots.saturating_sub(request.cpu_slots);
        for (name, count) in &request.slots {
            let free = self.slot(name);
            *free = free.saturating_sub(*count);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::task::Waker;

    use super::*;

    fn request(cpu_slots: usize, memory_bytes: u64) -> ResourceRequest {
        ResourceRequest {
            cpu_slots,
            memory_bytes,
            slots: BTreeMap::new(),
        }
    }

    fn granted(queue: &mut Queue, id: u64) -> bool {
        queue.poll(id, Waker::noop()).is_ready()
    }

    fn admit(queue: &mut Queue, limits: &ResourceLimits, request: ResourceRequest) -> u64 {
        let id = queue.enqueue(request);
        queue.dispatch(limits);
        id
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn immediate_grant_never_publishes_a_ticket_and_can_use_unclaimed_capacity() {
        let limits = ResourceLimits::new(4, 100);
        let mut queue = Queue::default();
        let running = admit(&mut queue, &limits, request(2, 10));
        assert!(granted(&mut queue, running));
        let older = admit(&mut queue, &limits, request(3, 50));
        assert!(!granted(&mut queue, older));
        let next_id = queue.next_id;
        assert!(!queue.try_grant(&limits, 0, &request(1, 1)));
        assert_eq!(queue.used(), (2, 10));
        assert!(queue.try_grant(&limits, 0, &request(0, 40)));
        assert_eq!(queue.used(), (2, 50));
        assert_eq!(queue.next_id, next_id);
    }

    #[test]
    fn grants_follow_arrival_order() {
        let limits = ResourceLimits::new(2, 0);
        let mut queue = Queue::default();
        let first = admit(&mut queue, &limits, request(2, 0));
        assert!(granted(&mut queue, first));
        let large = admit(&mut queue, &limits, request(2, 0));
        let small = admit(&mut queue, &limits, request(1, 0));
        assert!(!granted(&mut queue, large));
        assert!(!granted(&mut queue, small));

        queue.release(&request(2, 0));
        queue.dispatch(&limits);
        assert!(granted(&mut queue, large));
        assert!(
            !granted(&mut queue, small),
            "a later request must not take the head's CPUs"
        );
    }

    #[test]
    fn later_requests_cannot_take_capacity_an_earlier_waiter_needs() {
        let limits = ResourceLimits::new(4, 100);
        let mut queue = Queue::default();
        let running = admit(&mut queue, &limits, request(2, 10));
        assert!(granted(&mut queue, running));
        // The head waits for CPUs and will need 50 bytes of memory.
        let head = admit(&mut queue, &limits, request(4, 50));
        // Needs a CPU the head is waiting for. Being earlier, it would also
        // hold back any memory it asked for.
        let cpu = admit(&mut queue, &limits, request(1, 0));
        // Needs no CPU, and memory beyond what the head will need.
        let memory_only = admit(&mut queue, &limits, request(0, 40));
        // Needs no CPU, but memory the head will need.
        let too_much_memory = admit(&mut queue, &limits, request(0, 41));

        assert!(!granted(&mut queue, head));
        assert!(!granted(&mut queue, cpu));
        assert!(granted(&mut queue, memory_only));
        assert!(!granted(&mut queue, too_much_memory));

        queue.release(&request(2, 10));
        queue.dispatch(&limits);
        assert!(granted(&mut queue, head));
    }

    #[test]
    fn named_slots_queue_independently() {
        let limits = ResourceLimits::new(8, 0)
            .with_slot_limit("device", 1)
            .with_slot_limit("license", 1);
        let mut queue = Queue::default();
        let device = request(1, 0).with_slot("device", 1);
        let license = request(1, 0).with_slot("license", 1);
        let holder = admit(&mut queue, &limits, device.clone());
        assert!(granted(&mut queue, holder));
        let waiting_device = admit(&mut queue, &limits, device.clone());
        let other_device = admit(&mut queue, &limits, device.clone());
        let other_slot = admit(&mut queue, &limits, license);

        assert!(!granted(&mut queue, waiting_device));
        assert!(!granted(&mut queue, other_device));
        assert!(granted(&mut queue, other_slot));

        queue.release(&device);
        queue.dispatch(&limits);
        assert!(granted(&mut queue, waiting_device));
        assert!(!granted(&mut queue, other_device));
    }

    #[test]
    fn cancelling_a_blocked_head_unblocks_later_waiters() {
        let limits = ResourceLimits::new(2, 0);
        let mut queue = Queue::default();
        let running = admit(&mut queue, &limits, request(1, 0));
        assert!(granted(&mut queue, running));
        let head = admit(&mut queue, &limits, request(2, 0));
        let next = admit(&mut queue, &limits, request(1, 0));
        assert!(!granted(&mut queue, next));

        assert!(queue.cancel(head));
        queue.dispatch(&limits);
        assert!(granted(&mut queue, next));
    }

    #[test]
    fn a_grant_nobody_observed_returns_its_capacity() {
        let limits = ResourceLimits::new(1, 0);
        let mut queue = Queue::default();
        let running = admit(&mut queue, &limits, request(1, 0));
        assert!(granted(&mut queue, running));
        let waiter = admit(&mut queue, &limits, request(1, 0));
        assert!(!granted(&mut queue, waiter));

        queue.release(&request(1, 0));
        queue.dispatch(&limits);
        // Granted, then abandoned before it was polled again.
        assert!(queue.cancel(waiter));
        queue.dispatch(&limits);
        assert!(queue.is_idle());
    }

    #[test]
    fn cancelling_after_observation_changes_nothing() {
        let limits = ResourceLimits::new(1, 0);
        let mut queue = Queue::default();
        let id = admit(&mut queue, &limits, request(1, 0));
        assert!(granted(&mut queue, id));
        assert!(!queue.cancel(id));
        assert_eq!(queue.used(), (1, 0));
    }

    fn stand(queue: &mut Queue, limits: &ResourceLimits, request: ResourceRequest) -> u64 {
        let id = queue.enqueue_standing(request, limits.undeclared_memory_bytes());
        queue.dispatch(limits);
        id
    }

    #[test]
    fn a_standing_grant_and_the_next_one_waiting_leave_room_for_other_work() {
        let limits = ResourceLimits::new(4, 100).with_default_action_memory_bytes(10);
        let mut queue = Queue::default();
        let too_large = stand(&mut queue, &limits, request(3, 91));
        assert!(!granted(&mut queue, too_large));
        let no_cpu_left = stand(&mut queue, &limits, request(4, 10));
        assert!(!granted(&mut queue, no_cpu_left));
        let first = stand(&mut queue, &limits, request(3, 90));
        assert!(granted(&mut queue, first));
        let second = stand(&mut queue, &limits, request(3, 90));

        let work = admit(&mut queue, &limits, request(1, 10));
        assert!(granted(&mut queue, work));
        queue.release(&request(1, 10));
        queue.dispatch(&limits);
        assert!(!granted(&mut queue, second));

        queue.release_standing(&request(3, 90));
        queue.dispatch(&limits);
        assert!(granted(&mut queue, second));
    }

    #[test]
    fn standing_grants_together_leave_the_room_each_asked_for() {
        let limits = ResourceLimits::new(8, 100).with_default_action_memory_bytes(10);
        let mut queue = Queue::default();
        let first = queue.enqueue_standing(request(2, 35), 30);
        let second = queue.enqueue_standing(request(2, 36), 30);
        queue.dispatch(&limits);
        assert!(granted(&mut queue, first));
        assert!(!granted(&mut queue, second));
        let work = admit(&mut queue, &limits, request(1, 30));
        assert!(granted(&mut queue, work));
    }

    #[test]
    fn work_that_waits_for_a_standing_grant_to_end_does_not_hold_back_smaller_work() {
        let limits = ResourceLimits::new(4, 100).with_default_action_memory_bytes(10);
        for large in [request(1, 50), request(3, 5)] {
            let mut queue = Queue::default();
            let machine = stand(&mut queue, &limits, request(2, 60));
            assert!(granted(&mut queue, machine));
            let large = admit(&mut queue, &limits, large);
            let small = admit(&mut queue, &limits, request(1, 10));
            assert!(!granted(&mut queue, large));
            assert!(granted(&mut queue, small));

            queue.release(&request(1, 10));
            queue.release_standing(&request(2, 60));
            queue.dispatch(&limits);
            assert!(granted(&mut queue, large));
        }
    }

    #[test]
    fn a_standing_request_never_takes_capacity_an_earlier_waiter_needs() {
        let limits = ResourceLimits::new(4, 100).with_default_action_memory_bytes(10);
        let mut queue = Queue::default();
        let running = admit(&mut queue, &limits, request(1, 50));
        assert!(granted(&mut queue, running));
        let earlier = admit(&mut queue, &limits, request(1, 80));
        let machine = stand(&mut queue, &limits, request(1, 20));
        assert!(!granted(&mut queue, earlier));
        assert!(!granted(&mut queue, machine));

        queue.release(&request(1, 50));
        queue.dispatch(&limits);
        assert!(granted(&mut queue, earlier));
        assert!(!granted(&mut queue, machine));
    }

    #[test]
    fn a_standing_grant_nobody_observed_returns_its_capacity() {
        let limits = ResourceLimits::new(4, 100).with_default_action_memory_bytes(10);
        let mut queue = Queue::default();
        let abandoned = stand(&mut queue, &limits, request(3, 90));
        assert!(queue.cancel(abandoned));
        assert!(queue.is_idle());
        let whole_pool = admit(&mut queue, &limits, request(4, 100));
        assert!(granted(&mut queue, whole_pool));
    }

    #[test]
    fn a_disabled_memory_axis_never_blocks() {
        let limits = ResourceLimits::new(1, 0);
        let mut queue = Queue::default();
        let id = admit(&mut queue, &limits, request(1, u64::MAX));
        assert!(granted(&mut queue, id));
    }

    #[test]
    fn grants_wake_only_their_own_waiters() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::task::Wake;

        struct Count(AtomicUsize);
        impl Wake for Count {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }

        let limits = ResourceLimits::new(1, 0);
        let mut queue = Queue::default();
        let running = admit(&mut queue, &limits, request(1, 0));
        assert!(granted(&mut queue, running));
        let counts: Vec<_> = (0..3)
            .map(|_| Arc::new(Count(AtomicUsize::new(0))))
            .collect();
        let ids: Vec<_> = counts
            .iter()
            .map(|count| {
                let id = queue.enqueue(request(1, 0));
                assert!(queue.poll(id, &Waker::from(Arc::clone(count))).is_pending());
                id
            })
            .collect();

        queue.release(&request(1, 0));
        for waker in queue.dispatch(&limits) {
            waker.wake();
        }
        let woken: Vec<_> = counts
            .iter()
            .map(|count| count.0.load(Ordering::SeqCst))
            .collect();
        assert_eq!(woken, vec![1, 0, 0]);
        assert!(granted(&mut queue, ids[0]));
        assert_eq!(queue.waiting(), 2);
    }

    #[test]
    fn higher_priority_waiters_admit_ahead_of_lower_priority_waiters() {
        let limits = ResourceLimits::new(1, 0);
        let mut queue = Queue::default();
        let running = admit(&mut queue, &limits, request(1, 0));
        assert!(granted(&mut queue, running));

        let low = queue.enqueue_with_priority(request(1, 0), 2);
        let high_first = queue.enqueue_with_priority(request(1, 0), 10);
        let high_second = queue.enqueue_with_priority(request(1, 0), 10);
        let mid = queue.enqueue_with_priority(request(1, 0), 5);
        queue.dispatch(&limits);

        queue.release(&request(1, 0));
        queue.dispatch(&limits);
        assert!(granted(&mut queue, high_first));
        assert!(!granted(&mut queue, high_second));
        assert!(!granted(&mut queue, mid));
        assert!(!granted(&mut queue, low));

        queue.release(&request(1, 0));
        queue.dispatch(&limits);
        assert!(granted(&mut queue, high_second));

        queue.release(&request(1, 0));
        queue.dispatch(&limits);
        assert!(granted(&mut queue, mid));

        queue.release(&request(1, 0));
        queue.dispatch(&limits);
        assert!(granted(&mut queue, low));
    }

    #[test]
    fn cpu_blocked_waiters_do_not_starve_zero_cpu_memory_work_while_keeping_headroom() {
        let limits = ResourceLimits::new(1, 1000);
        let mut queue = Queue::default();
        let running = admit(&mut queue, &limits, request(1, 200));
        assert!(granted(&mut queue, running));

        // Three 1-CPU waiters (300 each) would exhaust the remaining 800 bytes
        // if each reserved memory independently, even though none can run until
        // the CPU slot frees up.
        let cpu1 = queue.enqueue_with_priority(request(1, 300), 10);
        let cpu2 = queue.enqueue_with_priority(request(1, 300), 10);
        let cpu3 = queue.enqueue_with_priority(request(1, 300), 10);
        // A 0-CPU request fitting above the 300-byte headroom floor (800 - 300 = 500)
        // is admitted, while a request that would dip below the floor waits.
        let mem_fits = queue.enqueue_with_priority(request(0, 400), 1);
        let mem_over = queue.enqueue_with_priority(request(0, 200), 1);
        queue.dispatch(&limits);

        assert!(!granted(&mut queue, cpu1));
        assert!(!granted(&mut queue, cpu2));
        assert!(!granted(&mut queue, cpu3));
        assert!(granted(&mut queue, mem_fits));
        assert!(!granted(&mut queue, mem_over));
    }
}
