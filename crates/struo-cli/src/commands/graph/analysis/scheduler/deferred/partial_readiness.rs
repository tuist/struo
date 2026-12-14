use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use struo_frontend::GraphTarget;

use super::BuildOutcome;

pub(super) struct PartialReadiness {
    requests: BTreeMap<String, (Arc<GraphTarget>, usize)>,
    dependents: HashMap<String, Vec<String>>,
    ready: BTreeSet<String>,
}

impl PartialReadiness {
    pub(super) fn new(
        targets: &HashMap<String, Arc<GraphTarget>>,
        reachable: &HashSet<String>,
        outcomes: &HashMap<String, BuildOutcome>,
    ) -> Self {
        let mut requests: BTreeMap<String, (Arc<GraphTarget>, usize)> = BTreeMap::new();
        for target in targets
            .values()
            .filter(|target| reachable.contains(&target.label.id))
        {
            let Some(expansion) = target
                .deferred
                .as_ref()
                .filter(|value| value.request.after_any)
            else {
                continue;
            };
            requests
                .entry(expansion.id())
                .and_modify(|(previous, _)| {
                    if target.label.id < previous.label.id {
                        *previous = Arc::clone(target);
                    }
                })
                .or_insert_with(|| (Arc::clone(target), 0));
        }
        let mut dependents: HashMap<String, Vec<String>> = HashMap::new();
        let mut ready = BTreeSet::new();
        for (key, (target, remaining)) in &mut requests {
            let expansion = target.deferred.as_ref().expect("deferred request");
            for producer in &expansion.request.after {
                if outcomes.contains_key(producer) {
                    ready.insert(key.clone());
                } else {
                    *remaining += 1;
                    dependents
                        .entry(producer.clone())
                        .or_default()
                        .push(key.clone());
                }
            }
        }
        Self {
            requests,
            dependents,
            ready,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.requests.is_empty()
    }

    pub(super) fn complete(&mut self, producer: &str) -> usize {
        let Some(dependents) = self.dependents.remove(producer) else {
            return 0;
        };
        let visits = dependents.len();
        for key in dependents {
            self.requests.get_mut(&key).expect("indexed request").1 -= 1;
            self.ready.insert(key);
        }
        visits
    }

    pub(super) fn pop(&mut self) -> Option<(Arc<GraphTarget>, bool)> {
        let key = self.ready.pop_first()?;
        let (target, remaining) = &self.requests[&key];
        Some((Arc::clone(target), *remaining != 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_visit_each_indexed_edge_once_per_generation() {
        let request = Arc::new(
            serde_json::from_value(serde_json::json!({
                "owner": {"package": "", "name": "root", "id": "root"},
                "request": {"key": "shared", "implementation": "complete", "after_any": true,
                    "after": (0..1000).map(|index| format!("p{index}")).collect::<Vec<_>>(),
                    "promises": {"first": "product", "alias": "product"}, "args": {}}
            }))
            .unwrap(),
        );
        let targets = ["first", "alias"]
            .into_iter()
            .map(|name| {
                let mut target: GraphTarget = serde_json::from_value(serde_json::json!({
                    "label": {"package": "", "name": name, "id": name},
                    "kind": "product", "capabilities": []
                }))
                .unwrap();
                target.deferred = Some(Arc::clone(&request));
                (name.to_string(), Arc::new(target))
            })
            .collect::<HashMap<_, _>>();
        let reachable = targets.keys().cloned().collect();
        let mut readiness = PartialReadiness::new(&targets, &reachable, &HashMap::new());
        assert!(readiness.pop().is_none());
        for index in 0..1000 {
            assert_eq!(readiness.complete(&format!("unrelated-{index}")), 0);
            assert!(readiness.pop().is_none());
        }
        let mut visits = 0;
        for index in 0..1000 {
            visits += readiness.complete(&format!("p{index}"));
            assert_eq!(readiness.complete(&format!("p{index}")), 0);
            let (target, partial) = readiness.pop().unwrap();
            assert_eq!(target.label.id, "alias");
            assert_eq!(partial, index != 999);
            assert!(readiness.pop().is_none());
        }
        assert_eq!(visits, 1000);
    }
}
