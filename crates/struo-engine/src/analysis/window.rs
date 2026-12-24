//! The scheduler's window of target tasks in flight.
//!
//! The window keeps ready targets queued in priority order instead of all
//! waiting in the resource pool, whose queue is first come first served. A
//! task that turns to a network fetch hands its place back: the fetch
//! reserves no CPU slot, and the pool still bounds its memory, so the next
//! ready target can start while it waits on the network. So does a task that
//! waits for a shared machine, which starts only once others have finished.

use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use tokio::sync::Notify;

#[derive(Default)]
pub(super) struct Window {
    yielded: AtomicUsize,
    notify: Notify,
}

struct Place {
    window: Arc<Window>,
    yielded: AtomicBool,
}

tokio::task_local! {
    static PLACE: Arc<Place>;
}

impl Window {
    /// Tasks of `running` that still hold a place in the window.
    pub(super) fn holding(&self, running: usize) -> usize {
        running.saturating_sub(self.yielded.load(Ordering::Acquire))
    }

    /// Resolves after a task hands its place back.
    pub(super) async fn yielded(&self) {
        self.notify.notified().await;
    }

    /// Run `task` holding one place, returned when the task ends at the
    /// latest.
    pub(super) fn hold<F: Future>(self: &Arc<Self>, task: F) -> impl Future<Output = F::Output> {
        let place = Arc::new(Place {
            window: Arc::clone(self),
            yielded: AtomicBool::new(false),
        });
        let guard = Arc::clone(&place);
        PLACE.scope(place, async move {
            let output = task.await;
            // Counted until the scheduler joins the task, which only delays
            // the next spawn.
            if guard.yielded.load(Ordering::Acquire) {
                guard.window.yielded.fetch_sub(1, Ordering::AcqRel);
            }
            output
        })
    }
}

/// Hand the current task's place back before a wait that needs no CPU slot.
/// Does nothing outside a scheduled task or after the first call.
pub(super) fn yield_place() {
    let _ = PLACE.try_with(|place| {
        if !place.yielded.swap(true, Ordering::AcqRel) {
            place.window.yielded.fetch_add(1, Ordering::AcqRel);
            place.window.notify.notify_one();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_fetching_task_frees_its_place_until_it_ends() {
        let window = Arc::new(Window::default());
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(window.hold(async move {
            yield_place();
            yield_place();
            wait.await.unwrap();
        }));
        tokio::time::timeout(std::time::Duration::from_secs(5), window.yielded())
            .await
            .expect("the scheduler hears that a place came back");
        assert_eq!(window.holding(2), 1, "only the first yield counts");
        release.send(()).unwrap();
        task.await.unwrap();
        assert_eq!(window.holding(1), 1, "an ended task returns its count");
        yield_place();
        assert_eq!(window.holding(1), 1, "outside a task nothing changes");
    }
}
