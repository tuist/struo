//! Bounding the cost of infrastructure failures across one invocation.
//!
//! Every retry an executor makes after an infrastructure failure, whether it
//! resends a request or claims a new worker, spends from one budget of
//! attempts and wall time that the whole invocation shares. A flapping
//! service therefore costs a bounded amount, however many actions the build
//! has. Each worker identity also has a circuit breaker: after
//! `BREAKER_THRESHOLD` infrastructure failures in a row, no new work is placed
//! on it until `BREAKER_COOLDOWN` passes, and then one claim probes it. A
//! success closes the breaker; a failure opens it for another cooldown.
//! Refusals do not count, since a busy provider did none of the work.
//!
//! A process that serves several invocations calls `start_invocation`
//! before each one.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::{Error, Result};

/// Retries the whole process may make after infrastructure failures.
const RETRY_ATTEMPTS: u32 = 32;
/// Wall time the whole process may spend on failed attempts and the waits
/// before retrying them.
const RETRY_TIME: Duration = Duration::from_mins(10);
/// Infrastructure failures in a row that stop placements on a worker.
const BREAKER_THRESHOLD: u32 = 5;
/// How long an open breaker refuses work before it lets one claim probe.
const BREAKER_COOLDOWN: Duration = Duration::from_mins(1);
/// Workers one action claims before its failure stands.
const CLAIMS_PER_ACTION: u32 = 3;

/// The invocation's budget and breakers.
pub(super) fn supervision() -> &'static Supervision {
    static SUPERVISION: OnceLock<Supervision> = OnceLock::new();
    SUPERVISION.get_or_init(|| Supervision::new(RETRY_ATTEMPTS, RETRY_TIME, BREAKER_COOLDOWN))
}

pub(super) struct Supervision {
    /// Retries and wall time left.
    budget: Mutex<(u32, Duration)>,
    breakers: Mutex<HashMap<String, Breaker>>,
    cooldown: Duration,
    limits: (u32, Duration),
}

/// Infrastructure failures in a row on one worker identity, and until when
/// its breaker refuses work once they reach the threshold.
#[derive(Default)]
struct Breaker {
    failures: u32,
    open_until: Option<Instant>,
}

impl Supervision {
    fn new(attempts: u32, time: Duration, cooldown: Duration) -> Self {
        Self {
            budget: Mutex::new((attempts, time)),
            breakers: Mutex::default(),
            cooldown,
            limits: (attempts, time),
        }
    }

    /// Restore the full budget and close every breaker.
    pub(super) fn reset(&self) {
        *self.budget.lock().unwrap_or_else(PoisonError::into_inner) = self.limits;
        self.breakers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Spend one retry of an attempt that took `cost`, including the wait
    /// before it. False, spending nothing, once the budget is gone.
    pub(super) fn spend_retry(&self, cost: Duration) -> bool {
        let mut budget = self.budget.lock().unwrap_or_else(PoisonError::into_inner);
        let (attempts, time) = &mut *budget;
        if *attempts == 0 || time.is_zero() {
            tracing::warn!("the invocation's infrastructure retry budget is spent");
            return false;
        }
        *attempts -= 1;
        *time = time.saturating_sub(cost);
        true
    }

    /// Fail while `worker`'s breaker is open. Once its cooldown has passed,
    /// admit one probe and keep refusing others for another cooldown, so a
    /// probe that never reports back cannot hold the breaker half open.
    /// `executor` and `label` name the worker in the error.
    pub(super) fn admit(&self, worker: &str, executor: &str, label: &str) -> Result<()> {
        self.admit_at(worker, executor, label, Instant::now())
    }

    fn admit_at(&self, worker: &str, executor: &str, label: &str, now: Instant) -> Result<()> {
        let mut breakers = self.breakers.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(breaker) = breakers.get_mut(worker) else {
            return Ok(());
        };
        match breaker.open_until {
            Some(until) if now < until => Err(Error::ExecutorUnavailable {
                executor: executor.into(),
                reason: format!(
                    "{label} failed {} times in a row from infrastructure errors, so Struo places no work on it for {}s; check the provider's status",
                    breaker.failures,
                    until.saturating_duration_since(now).as_secs().max(1)
                ),
            }),
            Some(_) => {
                breaker.open_until = Some(now + self.cooldown);
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// Record how an attempt on `worker` ended. An infrastructure failure
    /// counts toward its breaker and opens it at the threshold; any other
    /// outcome closes it.
    pub(super) fn record(&self, worker: &str, infrastructure_failure: bool) {
        self.record_at(worker, infrastructure_failure, Instant::now());
    }

    fn record_at(&self, worker: &str, infrastructure_failure: bool, now: Instant) {
        let mut breakers = self.breakers.lock().unwrap_or_else(PoisonError::into_inner);
        let breaker = breakers.entry(worker.to_string()).or_default();
        if infrastructure_failure {
            breaker.failures += 1;
            if breaker.failures >= BREAKER_THRESHOLD {
                breaker.open_until = Some(now + self.cooldown);
            }
        } else {
            *breaker = Breaker::default();
        }
    }

    /// Claim a worker and prepare it, claiming a new one after an
    /// infrastructure failure that left nothing running: `create` was refused,
    /// or `prepare` failed and the worker was discarded. Any other failure,
    /// including a `create` whose outcome is unknown, stands. Each new claim
    /// spends from the budget, and the worker's breaker is checked before
    /// every claim.
    pub(super) async fn claim<W, C, CF, P, PF, D, DF>(
        &self,
        worker: (&str, &str, &str),
        mut create: C,
        mut prepare: P,
        mut discard: D,
    ) -> Result<W>
    where
        W: Clone,
        C: FnMut() -> CF,
        CF: Future<Output = Result<W>>,
        P: FnMut(W) -> PF,
        PF: Future<Output = Result<()>>,
        D: FnMut(W) -> DF,
        DF: Future<Output = ()>,
    {
        let (key, executor, label) = worker;
        let mut claims = 0;
        loop {
            self.admit(key, executor, label)?;
            claims += 1;
            let started = Instant::now();
            let error = match create().await {
                Err(error) => {
                    let retry = error.is_refused();
                    (error, retry)
                }
                Ok(claimed) => match prepare(claimed.clone()).await {
                    Ok(()) => return Ok(claimed),
                    Err(error) => {
                        discard(claimed).await;
                        let retry = error.is_infrastructure();
                        (error, retry)
                    }
                },
            };
            let (error, retry) = error;
            self.record(key, error.is_infrastructure() && !error.is_refused());
            let wait = Duration::from_secs(1 << claims.min(4));
            if !retry || claims >= CLAIMS_PER_ACTION || !self.spend_retry(started.elapsed() + wait)
            {
                return Err(error);
            }
            tracing::debug!(executor, worker = label, claims, %error, "claiming a new worker after an infrastructure failure");
            tokio::time::sleep(wait).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    const WORKER: (&str, &str, &str) = ("pool", "example", "infrastructure `pool`");

    fn unavailable(status: u16) -> Error {
        Error::RemoteProviderUnavailable {
            provider: "example".into(),
            status,
            message: "busy".into(),
        }
    }

    const COOLDOWN: Duration = Duration::from_secs(60);

    #[test]
    fn the_budget_runs_out_of_attempts_or_time_until_the_next_invocation() {
        let supervision = Supervision::new(2, Duration::from_secs(60), COOLDOWN);
        assert!(supervision.spend_retry(Duration::from_secs(1)));
        assert!(supervision.spend_retry(Duration::from_secs(1)));
        assert!(!supervision.spend_retry(Duration::ZERO));
        supervision.reset();
        assert!(supervision.spend_retry(Duration::ZERO));

        let supervision = Supervision::new(10, Duration::from_secs(60), COOLDOWN);
        assert!(supervision.spend_retry(Duration::from_secs(61)));
        assert!(!supervision.spend_retry(Duration::ZERO));
    }

    #[test]
    fn the_breaker_opens_after_failures_in_a_row_and_probes_after_its_cooldown() {
        let supervision = Supervision::new(0, Duration::ZERO, COOLDOWN);
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let admit = |seconds| supervision.admit_at("pool", "example", "pool", at(seconds));
        for _ in 0..BREAKER_THRESHOLD - 1 {
            supervision.record_at("pool", true, at(0));
        }
        supervision.record_at("pool", false, at(0));
        for _ in 0..BREAKER_THRESHOLD - 1 {
            supervision.record_at("pool", true, at(0));
        }
        assert!(admit(0).is_ok());
        supervision.record_at("pool", true, at(0));
        let error = admit(59).unwrap_err();
        assert!(error.to_string().contains("5 times in a row"), "{error}");
        assert!(supervision
            .admit_at("other", "example", "other", at(0))
            .is_ok());

        assert!(admit(60).is_ok(), "one probe after the cooldown");
        assert!(admit(61).is_err(), "only one probe at a time");
        supervision.record_at("pool", true, at(62));
        assert!(admit(121).is_err(), "a failed probe opens it again");
        assert!(admit(122).is_ok());
        supervision.record_at("pool", false, at(123));
        assert!(
            admit(123).is_ok() && admit(123).is_ok(),
            "a success closes it"
        );

        for _ in 0..BREAKER_THRESHOLD {
            supervision.record_at("pool", true, at(200));
        }
        supervision.reset();
        assert!(admit(200).is_ok(), "a new invocation starts closed");
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_claim_and_a_failed_preparation_claim_again() {
        let supervision = Supervision::new(10, Duration::from_mins(10), COOLDOWN);
        let (creates, discards) = (AtomicU32::new(0), AtomicU32::new(0));
        let claimed = supervision
            .claim(
                WORKER,
                || async {
                    match creates.fetch_add(1, Ordering::SeqCst) {
                        0 => Err(unavailable(503)),
                        n => Ok(n),
                    }
                },
                |worker| async move {
                    if worker == 1 {
                        Err(Error::RemoteProviderStatus {
                            provider: "example".into(),
                            status: 502,
                        })
                    } else {
                        Ok(())
                    }
                },
                |_| async {
                    discards.fetch_add(1, Ordering::SeqCst);
                },
            )
            .await
            .unwrap();
        assert_eq!(claimed, 2);
        assert_eq!(discards.load(Ordering::SeqCst), 1);
        assert_eq!(supervision.budget.lock().unwrap().0, 8);
    }

    #[tokio::test(start_paused = true)]
    async fn unknown_creations_and_action_failures_are_not_claimed_again() {
        let supervision = Supervision::new(10, Duration::from_mins(10), COOLDOWN);
        for error in [
            unavailable(502),
            Error::RemoteProviderApi {
                provider: "example".into(),
                message: "staging failed".into(),
            },
        ] {
            let error = std::sync::Mutex::new(Some(error));
            let creates = AtomicU32::new(0);
            let outcome = supervision
                .claim(
                    WORKER,
                    || async {
                        creates.fetch_add(1, Ordering::SeqCst);
                        Err::<u32, _>(error.lock().unwrap().take().unwrap())
                    },
                    |_| async { Ok(()) },
                    |_| async {},
                )
                .await;
            assert!(outcome.is_err());
            assert_eq!(creates.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn claims_stop_at_the_per_action_limit_and_when_the_budget_is_spent() {
        let supervision = Supervision::new(10, Duration::from_mins(10), COOLDOWN);
        let creates = AtomicU32::new(0);
        let refuse = || async {
            creates.fetch_add(1, Ordering::SeqCst);
            Err::<u32, _>(unavailable(429))
        };
        assert!(supervision
            .claim(WORKER, refuse, |_| async { Ok(()) }, |_| async {})
            .await
            .is_err());
        assert_eq!(creates.load(Ordering::SeqCst), CLAIMS_PER_ACTION);
        assert!(
            supervision.admit(WORKER.0, WORKER.1, WORKER.2).is_ok(),
            "refusals do not open the breaker"
        );
        assert!(supervision
            .claim(WORKER, refuse, |_| async { Ok(()) }, |_| async {})
            .await
            .is_err());
        assert_eq!(creates.load(Ordering::SeqCst), 2 * CLAIMS_PER_ACTION);

        let spent = Supervision::new(0, Duration::from_mins(10), COOLDOWN);
        creates.store(0, Ordering::SeqCst);
        assert!(spent
            .claim(
                ("other", "example", "other"),
                refuse,
                |_| async { Ok(()) },
                |_| async {}
            )
            .await
            .is_err());
        assert_eq!(creates.load(Ordering::SeqCst), 1);
    }
}
