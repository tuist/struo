/// An action budget no harness wait can outlast (they give up after five
/// seconds) and shorter than every transport bound (the shortest is
/// reconciliation's twenty seconds), so spending it fires the action
/// deadline and nothing else.
pub const BUDGET_MS: u64 = 10_000;

/// Spend the whole budget at once. The clock is paused only while the
/// timers already due fire; sockets keep real time throughout. Timers round up
/// to the next millisecond, so go slightly past the deadline to reach it.
pub async fn spend_budget() {
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_millis(BUDGET_MS + 10)).await;
    tokio::time::resume();
}
