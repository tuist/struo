//! Reports the graph a scheduler is about to build on the run event bus.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use struo_core::{PlannedTarget, RunEventBus};
use struo_frontend::GraphTarget;

/// Half the smallest event size a server negotiates by default.
const MAX_EVENT_BYTES: usize = 32 * 1024;
/// A scheduler reports at most this much, nearest its roots first, so a very
/// large graph cannot push other events out of the bus or the send buffer.
const MAX_PLAN_BYTES: usize = 1024 * 1024;

/// Publish `root`, `retained` and what they reach through `reachable`, nearest
/// first. `root` need not be reachable: a test reports itself and builds only
/// its dependencies here.
pub(super) fn publish(
    bus: &RunEventBus,
    targets: &HashMap<String, Arc<GraphTarget>>,
    reachable: &HashSet<String>,
    root: &str,
    retained: &HashSet<String>,
) {
    let mut retained = retained.iter().map(String::as_str).collect::<Vec<_>>();
    retained.sort_unstable();
    let roots = std::iter::once(root).chain(retained);
    publish_from(bus, targets, reachable, roots, true);
}

/// Publish the targets an expansion added or replaced.
pub(super) fn publish_changed(
    bus: &RunEventBus,
    targets: &HashMap<String, Arc<GraphTarget>>,
    reachable: &HashSet<String>,
    changed: &[String],
) {
    let changed = changed.iter().map(String::as_str);
    publish_from(bus, targets, reachable, changed, false);
}

fn publish_from<'a>(
    bus: &RunEventBus,
    targets: &'a HashMap<String, Arc<GraphTarget>>,
    reachable: &HashSet<String>,
    roots: impl IntoIterator<Item = &'a str>,
    follow: bool,
) {
    let mut seen = HashSet::new();
    let mut queue = roots
        .into_iter()
        .filter(|id| seen.insert(*id))
        .collect::<VecDeque<_>>();
    let mut planned = Vec::new();
    let mut event_bytes = 0;
    let mut plan_bytes = 0;
    while let Some(id) = queue.pop_front() {
        let Some(target) = targets.get(id) else {
            continue;
        };
        let generated_by = declared_owner(targets, target).map(str::to_owned);
        let mut bytes = id.len() + target.kind.len() + generated_by.as_ref().map_or(0, String::len);
        let mut known = HashSet::new();
        let mut deps = Vec::new();
        for dep in target.dependency_ids() {
            if !reachable.contains(dep) || !known.insert(dep) {
                continue;
            }
            if follow && seen.insert(dep.as_str()) {
                queue.push_back(dep);
            }
            if bytes + dep.len() <= MAX_EVENT_BYTES {
                bytes += dep.len();
                deps.push(dep.clone());
            }
        }
        plan_bytes += bytes;
        if plan_bytes > MAX_PLAN_BYTES {
            break;
        }
        if event_bytes + bytes > MAX_EVENT_BYTES {
            struo_session::bus_events::graph_planned(bus, std::mem::take(&mut planned));
            event_bytes = 0;
        }
        event_bytes += bytes;
        planned.push(PlannedTarget {
            target_id: id.to_owned(),
            kind: target.kind.clone(),
            deps,
            generated_by,
        });
    }
    struo_session::bus_events::graph_planned(bus, planned);
}

/// The declared target a generated one comes from. Its generator can itself be
/// generated.
fn declared_owner<'a>(
    targets: &'a HashMap<String, Arc<GraphTarget>>,
    target: &'a GraphTarget,
) -> Option<&'a str> {
    let mut owner = target.generated_by.as_deref()?;
    let mut seen = HashSet::from([owner]);
    while let Some(next) = targets
        .get(owner)
        .and_then(|target| target.generated_by.as_deref())
    {
        if !seen.insert(next) {
            break;
        }
        owner = next;
    }
    Some(owner)
}
