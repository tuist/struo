use std::sync::Arc;

use anyhow::Result;
use rustc_hash::FxHashMap;

pub(super) struct DefGroupRank<'a> {
    pub(super) deps: &'a Arc<Vec<Arc<String>>>,
    pub(super) consumers: usize,
}

pub(super) fn critical_depths<'a, I: Iterator<Item = &'a String>>(
    readers: &'a FxHashMap<String, usize>,
    direct_dependencies: impl Fn(&str) -> I,
    target_def_group: impl Fn(&str) -> Option<usize>,
    def_groups: &[DefGroupRank<'a>],
) -> Result<FxHashMap<String, usize>> {
    let mut remaining = readers
        .iter()
        .map(|(id, &n)| (id.as_str(), n))
        .collect::<FxHashMap<_, _>>();
    let mut ready = remaining
        .iter()
        .filter_map(|(&id, &n)| (n == 0).then_some(id))
        .collect::<Vec<_>>();
    let mut group_remaining: Vec<usize> = def_groups.iter().map(|g| g.consumers).collect();
    let mut group_max_depth: Vec<usize> = vec![1; def_groups.len()];

    let mut depths = FxHashMap::with_capacity_and_hasher(readers.len(), rustc_hash::FxBuildHasher);
    let mut pending_depths: FxHashMap<&str, usize> = FxHashMap::default();
    while let Some(target_id) = ready.pop() {
        let depth = pending_depths.remove(target_id).unwrap_or(1);
        depths.insert(target_id.to_string(), depth);
        let next_depth = depth.saturating_add(1);
        for previous in direct_dependencies(target_id) {
            if let Some(count) = remaining.get_mut(previous.as_str()) {
                let previous_depth = pending_depths.entry(previous).or_insert(1);
                *previous_depth = (*previous_depth).max(next_depth);
                *count -= 1;
                if *count == 0 {
                    ready.push(previous);
                }
            }
        }
        if let Some(group_id) = target_def_group(target_id) {
            group_max_depth[group_id] = group_max_depth[group_id].max(next_depth);
            group_remaining[group_id] -= 1;
            if group_remaining[group_id] == 0 {
                let propagated = group_max_depth[group_id];
                for previous in def_groups[group_id].deps.iter() {
                    if let Some(count) = remaining.get_mut(previous.as_str()) {
                        let previous_depth = pending_depths.entry(previous.as_str()).or_insert(1);
                        *previous_depth = (*previous_depth).max(propagated);
                        *count -= 1;
                        if *count == 0 {
                            ready.push(previous.as_str());
                        }
                    }
                }
            }
        }
    }
    if depths.len() != readers.len() {
        let target_id = readers
            .keys()
            .filter(|target| !depths.contains_key(target.as_str()))
            .min()
            .expect("an unranked target remains");
        anyhow::bail!("cycle detected while ranking graph target `{target_id}`");
    }
    Ok(depths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Arc;

    fn rank(
        reachable: &HashSet<String>,
        dependents: &FxHashMap<String, Vec<Arc<str>>>,
    ) -> Result<FxHashMap<String, usize>> {
        let mut dependencies = FxHashMap::<&str, Vec<String>>::default();
        let mut readers = FxHashMap::default();
        for id in reachable {
            let mut count = 0;
            for next in dependents
                .get(id)
                .into_iter()
                .flatten()
                .filter(|next| reachable.contains(next.as_ref()))
            {
                dependencies.entry(next).or_default().push(id.clone());
                count += 1;
            }
            readers.insert(id.clone(), count);
        }
        critical_depths(
            &readers,
            |id| dependencies.get(id).into_iter().flatten(),
            |_| None,
            &[],
        )
    }

    #[test]
    fn critical_depth_prioritizes_the_longest_remaining_chain() {
        let reachable = ["root", "short", "long-a", "long-b"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let dependents = [
            ("short", vec!["root"]),
            ("long-a", vec!["long-b"]),
            ("long-b", vec!["root"]),
        ]
        .into_iter()
        .map(|(id, deps)| (id.to_string(), deps.into_iter().map(Arc::from).collect()))
        .collect();

        let depths = rank(&reachable, &dependents).unwrap();

        assert_eq!(depths["root"], 1);
        assert_eq!(depths["short"], 2);
        assert_eq!(depths["long-b"], 2);
        assert_eq!(depths["long-a"], 3);
    }

    #[test]
    fn critical_depth_rejects_cycles() {
        let reachable = ["a", "b", "leaf"].into_iter().map(str::to_string).collect();
        let dependents = [("a", vec!["b"]), ("b", vec!["a"])]
            .into_iter()
            .map(|(id, deps)| (id.to_string(), deps.into_iter().map(Arc::from).collect()))
            .collect();
        let error = rank(&reachable, &dependents).unwrap_err();
        assert_eq!(
            error.to_string(),
            "cycle detected while ranking graph target `a`"
        );
    }

    #[test]
    fn critical_depth_handles_duplicate_and_unreachable_dependents() {
        let reachable = ["a", "b", "isolated"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let dependents = [("a", vec!["b", "b", "outside"]), ("outside", vec!["a"])]
            .into_iter()
            .map(|(id, deps)| (id.to_string(), deps.into_iter().map(Arc::from).collect()))
            .collect();
        let depths = rank(&reachable, &dependents).unwrap();
        assert_eq!(depths["a"], 2);
        assert_eq!(depths["b"], 1);
        assert_eq!(depths["isolated"], 1);
    }

    #[test]
    fn critical_depth_handles_deep_graphs_without_recursion() {
        let labels: Vec<_> = (0..20_000).map(|index| index.to_string()).collect();
        let reachable = labels.iter().cloned().collect();
        let dependents = labels
            .windows(2)
            .map(|pair| (pair[0].clone(), vec![Arc::from(pair[1].as_str())]))
            .collect();
        let depths = rank(&reachable, &dependents).unwrap();
        for (index, label) in labels.iter().enumerate() {
            assert_eq!(depths[label.as_str()], labels.len() - index);
        }
    }
}
