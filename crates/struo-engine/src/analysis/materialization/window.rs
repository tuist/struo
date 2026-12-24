use std::collections::BTreeMap;
#[cfg(test)]
use std::future::Future;
#[cfg(test)]
use std::path::Path;
#[cfg(test)]
use std::sync::Arc;

use anyhow::Result;
#[cfg(test)]
use futures::stream::FuturesUnordered;
#[cfg(test)]
use futures::FutureExt;
#[cfg(test)]
use futures::StreamExt;
use struo_cas::ActionResult;
#[cfg(test)]
use struo_cas::CacheProvider;
#[cfg(test)]
use struo_core::{ResourcePermit, ResourcePool, ResourceRequest};
use tokio::task::JoinSet;

use super::paths;
#[cfg(test)]
use super::{admission, SourceDigestCache};

pub(super) async fn restore_recovering(
    results: &[ActionResult],
    repair: super::Repair<'_>,
) -> Result<()> {
    let limit = repair.resources.max_parallel_actions().max(1);
    let mut running = JoinSet::new();
    let mut active = BTreeMap::new();
    let mut next = 0;
    let mut failure = None;
    let spawn_one = |running: &mut JoinSet<(usize, Result<()>)>,
                     index: usize,
                     result: &ActionResult,
                     repair: &super::Repair<'_>| {
        let env = repair.owned();
        let result = result.clone();
        running.spawn(async move { (index, env.repair().restore(&result).await) });
    };
    while !running.is_empty() || (failure.is_none() && next < results.len()) {
        if active.is_empty() && failure.is_none() {
            let count = paths::batch_len(&results[next..], repair.workspace, limit);
            for (index, result) in results.iter().enumerate().skip(next).take(count) {
                active.insert(index, paths::result_footprint(repair.workspace, result));
                spawn_one(&mut running, index, result, &repair);
            }
            next += count;
        }
        if failure.is_none() && next < results.len() && active.len() < limit {
            let candidate = paths::result_footprint(repair.workspace, &results[next]);
            if paths::disjoint_from_active(&candidate, active.values()) {
                active.insert(next, candidate);
                spawn_one(&mut running, next, &results[next], &repair);
                next += 1;
                continue;
            }
        }
        let joined = running
            .join_next()
            .await
            .expect("scheduled restoration window");
        let (index, outcome) = match joined {
            Ok(pair) => pair,
            Err(error) => {
                failure.get_or_insert_with(|| anyhow::Error::new(error));
                continue;
            }
        };
        active.remove(&index);
        if let Err(error) = outcome {
            failure.get_or_insert(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

#[cfg(test)]
pub(super) async fn restore(
    results: &[ActionResult],
    workspace: &Path,
    cache: &CacheProvider,
    digests: Option<&SourceDigestCache>,
    resources: &Arc<ResourcePool>,
) -> Result<()> {
    run(results, workspace, resources, |index, permit| {
        struo_core::with_resource_permit(
            permit,
            super::restore_one(&results[index], workspace, cache, digests),
        )
    })
    .await
}

#[cfg(test)]
async fn run<F, W>(
    results: &[ActionResult],
    workspace: &Path,
    resources: &Arc<ResourcePool>,
    execute: F,
) -> Result<()>
where
    F: Fn(usize, ResourcePermit) -> W,
    W: Future<Output = Result<()>>,
{
    let mut running = FuturesUnordered::new();
    let mut active = BTreeMap::new();
    let mut next = 0;
    let mut failure = None;
    while !running.is_empty() || (failure.is_none() && next < results.len()) {
        if active.is_empty() && failure.is_none() {
            let batch = admission::acquire(&results[next..], workspace, resources).await;
            for (index, permit) in (next..next + batch.count).zip(batch.permits) {
                active.insert(index, paths::result_footprint(workspace, &results[index]));
                running.push(indexed(index, execute(index, permit)));
            }
            next += batch.count;
        }
        if failure.is_none() && next < results.len() {
            if let Some(permit) = resources.acquire(ResourceRequest::default()).now_or_never() {
                let candidate = paths::result_footprint(workspace, &results[next]);
                if paths::disjoint_from_active(&candidate, active.values()) {
                    active.insert(next, candidate);
                    running.push(indexed(next, execute(next, permit)));
                    next += 1;
                    continue;
                }
            }
        }
        let (index, outcome) = running.next().await.expect("admitted restoration window");
        active.remove(&index);
        if let Err(error) = outcome {
            failure.get_or_insert(error);
        }
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[cfg(test)]
async fn indexed<F: Future>(index: usize, future: F) -> (usize, F::Output) {
    (index, future.await)
}

#[cfg(all(test, not(windows)))]
#[path = "window_tests.rs"]
mod tests;
