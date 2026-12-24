//! Overlapping an action's remote cache lookup with its remote execution.

use anyhow::Result;
use struo_frontend::analysis::DeclaredAction;

use super::{enclosing_available_output, DeclaredActionContext};

/// Whether a Remote Execution API service runs the action. Such a service
/// checks its own action cache before it runs anything.
pub(super) fn is_remote_execution_api(executor: struo_core::Executor) -> bool {
    matches!(
        executor,
        struo_core::Executor::Tuist | struo_core::Executor::Reapi
    )
}

/// Whether to look the action up in the remote tier while it is already being
/// sent to a Remote Execution API service, instead of before.
///
/// Only an action that reads what this build just put on disk qualifies: its
/// producer ran, so its own key is almost certainly new too. A hit still wins
/// over the execution, which costs the service at most one duplicate run.
pub(super) fn overlaps(context: &DeclaredActionContext<'_>, declared: &DeclaredAction) -> bool {
    let mut generated = declared
        .inputs
        .iter()
        .filter_map(|input| enclosing_available_output(context.available_inputs, input))
        .peekable();
    context.cache.has_remote()
        && context.input_discovery.is_none()
        && generated.peek().is_some()
        && generated.all(|(_, input)| input.materialized)
}

/// The cached outcome when `lookup` finds one before `execution` finishes,
/// otherwise the executed one. A failed execution still waits for the lookup,
/// which a sequential lookup would have answered first.
pub(super) async fn first_result(
    lookup: impl std::future::Future<Output = Result<Option<struo_core::Outcome>>>,
    execution: impl std::future::Future<Output = Result<struo_core::Outcome>>,
) -> Result<struo_core::Outcome> {
    tokio::pin!(lookup, execution);
    tokio::select! {
        biased;
        cached = &mut lookup => match cached? {
            Some(outcome) => Ok(outcome),
            None => execution.await,
        },
        executed = &mut execution => {
            if executed.as_ref().is_ok_and(|outcome| outcome.result.exit_code == 0) {
                return executed;
            }
            match lookup.await {
                Ok(Some(outcome)) => Ok(outcome),
                _ => executed,
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use struo_cas::{ActionResult, Digest};

    use super::*;

    #[tokio::test]
    async fn an_overlapped_lookup_wins_only_with_a_hit() {
        let outcome = |cache, exit_code| struo_core::Outcome {
            action: Digest::of_bytes(b"action"),
            result: ActionResult {
                exit_code,
                stdout: None,
                stderr: None,
                outputs: BTreeMap::new(),
            },
            cache,
        };
        let (hit, miss) = (struo_core::CacheState::Hit, struo_core::CacheState::Miss);
        let after = |yields: usize| async move {
            for _ in 0..yields {
                tokio::task::yield_now().await;
            }
        };
        // (lookup finishes, finds a result), (execution finishes, its exit code)
        for ((looked_up, found), (ran, exit_code), expected) in [
            ((1, true), (5, 0), hit),
            ((1, false), (5, 0), miss),
            ((5, true), (1, 0), miss),
            ((5, true), (1, 3), hit),
            ((5, false), (1, 3), miss),
        ] {
            let first = first_result(
                async {
                    after(looked_up).await;
                    Ok(found.then(|| outcome(hit, 0)))
                },
                async {
                    after(ran).await;
                    Ok(outcome(miss, exit_code))
                },
            )
            .await
            .unwrap();
            assert_eq!(
                first.cache, expected,
                "{looked_up} {found} {ran} {exit_code}"
            );
        }
    }
}
