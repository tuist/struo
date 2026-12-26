use std::sync::Arc;

use anyhow::Result;
use rustc_hash::FxHashMap;

pub(super) struct DefGroupRank<'a> {
    pub(super) deps: &'a Arc<Vec<Arc<String>>>,
    pub(super) consumers: usize,
    pub(super) has_readers: bool,
}

pub(super) fn critical_depths<'a, I: Iterator<Item = &'a String>>(
    labels: &[Arc<str>],
    label_ids: &FxHashMap<Arc<str>, u32>,
    readers: &FxHashMap<String, usize>,
    dependencies: impl Fn(usize) -> (I, Option<usize>),
    def_groups: &[DefGroupRank<'a>],
) -> Result<Vec<usize>> {
    let mut remaining: Vec<_> = labels.iter().map(|id| readers[id.as_ref()]).collect();
    // Completed groups still contribute to rank, but no longer hold a reader slot.
    for group in def_groups.iter().filter(|group| !group.has_readers) {
        for dep in group.deps.iter() {
            if let Some(&index) = label_ids.get(dep.as_str()) {
                remaining[index as usize] += 1;
            }
        }
    }
    let mut ready = remaining
        .iter()
        .enumerate()
        .filter_map(|(index, &n)| (n == 0).then_some(index))
        .collect::<Vec<_>>();
    let mut group_remaining: Vec<usize> = def_groups.iter().map(|g| g.consumers).collect();
    let mut group_max_depth: Vec<usize> = vec![1; def_groups.len()];

    let mut depths = vec![1usize; labels.len()];
    while let Some(index) = ready.pop() {
        let next_depth = depths[index].saturating_add(1);
        let mut propagate = |previous: &str, depth| {
            let Some(&id) = label_ids.get(previous) else {
                return;
            };
            let i = id as usize;
            depths[i] = depths[i].max(depth);
            remaining[i] -= 1;
            if remaining[i] == 0 {
                ready.push(i);
            }
        };
        let (direct, group) = dependencies(index);
        for previous in direct {
            propagate(previous, next_depth);
        }
        if let Some(group_id) = group {
            group_max_depth[group_id] = group_max_depth[group_id].max(next_depth);
            group_remaining[group_id] -= 1;
            if group_remaining[group_id] == 0 {
                for previous in def_groups[group_id].deps.iter() {
                    propagate(previous, group_max_depth[group_id]);
                }
            }
        }
    }
    if let Some(target_id) = labels
        .iter()
        .zip(remaining)
        .filter_map(|(id, n)| (n != 0).then_some(id))
        .min()
    {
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
        let labels: Vec<Arc<str>> = reachable.iter().map(|id| Arc::from(id.as_str())).collect();
        let label_ids = labels.iter().cloned().zip(0u32..).collect();
        let depths = critical_depths(
            &labels,
            &label_ids,
            &readers,
            |index| {
                (
                    dependencies
                        .get(labels[index].as_ref())
                        .into_iter()
                        .flatten(),
                    None,
                )
            },
            &[],
        )?;
        Ok(labels.iter().map(ToString::to_string).zip(depths).collect())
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
