use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use super::AvailableInput;

/// What one target's inputs hold beyond the inputs of the targets below it.
///
/// A target's available inputs are those of its whole dependency closure. A
/// dependent that merges each dependency's complete map reads every entry
/// once per dependency that reaches it. Layers share what dependencies have in
/// common, so flattening reads each entry once.
pub(super) struct InputLayer {
    /// Sorted by path, without duplicates, with `same_target` cleared.
    entries: Vec<(String, AvailableInput)>,
    below: InputLayers,
}

/// Layers in precedence order: an entry of a later layer replaces the same
/// path in an earlier one.
#[derive(Clone, Default)]
pub(super) struct InputLayers(Vec<Arc<InputLayer>>);

pub(super) fn added_inputs<'a, 'b>(
    before: &'b [(&'b str, AvailableInput)],
    after: &'a BTreeMap<String, AvailableInput>,
) -> impl Iterator<Item = (&'a String, &'a AvailableInput)> + use<'a, 'b> {
    let mut inherited = before.iter().peekable();
    after.iter().filter(move |(path, input)| {
        while inherited.next_if(|(old, _)| *old < path.as_str()).is_some() {}
        inherited
            .next_if(|(old, _)| *old == path.as_str())
            .is_none_or(|(_, base)| {
                base.blob_digest != input.blob_digest || base.same_target != input.same_target
            })
    })
}

impl InputLayer {
    /// Share a dependency group when its members are unchanged. Keeping the
    /// group itself shared lets traversal skip all its edges after one visit.
    pub fn group(layers: Vec<Arc<Self>>, previous: Option<&Arc<Self>>) -> Arc<Self> {
        let below = InputLayers::new(layers);
        if let Some(previous) = previous {
            if previous.entries.is_empty()
                && previous.below.0.len() == below.0.len()
                && previous
                    .below
                    .0
                    .iter()
                    .zip(&below.0)
                    .all(|(left, right)| Arc::ptr_eq(left, right))
            {
                return Arc::clone(previous);
            }
        }
        Arc::new(Self {
            entries: Vec::new(),
            below,
        })
    }

    /// A layer that holds all of `inputs` and stands on nothing.
    pub fn whole(inputs: &BTreeMap<String, AvailableInput>) -> Arc<Self> {
        Self::above(
            &InputLayers::default(),
            inputs.iter().map(|(path, input)| (path.clone(), *input)),
        )
    }

    /// Look up one path in this layer or the layers below it, matching the
    /// value [`InputLayers::flatten`] would produce for `path`.
    pub fn lookup(&self, path: &str) -> Option<AvailableInput> {
        let mut visited = FxHashSet::default();
        let mut pending: Vec<&InputLayer> = vec![self];
        while let Some(layer) = pending.pop() {
            if !visited.insert(std::ptr::from_ref(layer)) {
                continue;
            }
            if let Ok(index) = layer
                .entries
                .binary_search_by(|(entry, _)| entry.as_str().cmp(path))
            {
                return Some(layer.entries[index].1);
            }
            pending.extend(layer.below.0.iter().map(Arc::as_ref));
        }
        None
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.below.0.is_empty()
    }

    /// The layer that adds or replaces `changes` on top of `below`. A path
    /// that appears more than once keeps its last value.
    pub fn above(
        below: &InputLayers,
        changes: impl IntoIterator<Item = (String, AvailableInput)>,
    ) -> Arc<Self> {
        let mut entries: Vec<_> = changes
            .into_iter()
            .map(|(path, input)| {
                (
                    path,
                    AvailableInput {
                        same_target: false,
                        ..input
                    },
                )
            })
            .collect();
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        entries.dedup_by(|later, kept| {
            let repeated = later.0 == kept.0;
            if repeated {
                kept.1 = later.1;
            }
            repeated
        });
        Arc::new(Self {
            entries,
            below: below.clone(),
        })
    }

    /// The layer that turns `before`, which `below` flattens to, into
    /// `after`. `None` when `after` lost a path of `before`: a layer cannot
    /// take a path away from the layers below it.
    pub fn between(
        below: &InputLayers,
        before: &[(&str, AvailableInput)],
        after: &BTreeMap<String, AvailableInput>,
    ) -> Option<Arc<Self>> {
        let mut inherited = before.iter().peekable();
        let mut changes = Vec::new();
        for (path, input) in after {
            match inherited.peek() {
                Some((earlier, _)) if *earlier < path.as_str() => return None,
                Some((same, previous)) if *same == path.as_str() => {
                    if previous.blob_digest != input.blob_digest
                        || previous.materialized != input.materialized
                    {
                        changes.push((path.clone(), *input));
                    }
                    inherited.next();
                }
                _ => changes.push((path.clone(), *input)),
            }
        }
        if inherited.next().is_some() {
            return None;
        }
        Some(Self::above(below, changes))
    }
}

impl InputLayers {
    pub fn new(mut layers: Vec<Arc<InputLayer>>) -> Self {
        layers.retain(|layer| !layer.is_empty());
        Self(layers)
    }

    /// The inputs these layers make available as sorted borrowed path slices,
    /// with `same_target` cleared.
    ///
    /// Walks from the last layer down, depth first, and keeps the first value
    /// found for a path. That is the value merging each layer's complete
    /// inputs in order gives: a layer's own entry precedes the layers below
    /// it, and a layer already visited lies below a later layer, whose value
    /// for any of its paths was found first.
    pub fn flatten_borrowed(&self) -> Vec<(&str, AvailableInput)> {
        if let [only] = self.0.as_slice() {
            if only.below.0.is_empty() {
                return only
                    .entries
                    .iter()
                    .map(|(path, input)| (path.as_str(), *input))
                    .collect();
            }
        }
        let mut visited = FxHashSet::default();
        let mut pending: Vec<&Arc<InputLayer>> = self.0.iter().collect();
        let mut found: Vec<(&str, AvailableInput)> = Vec::new();
        while let Some(layer) = pending.pop() {
            if !visited.insert(Arc::as_ptr(layer)) {
                continue;
            }
            found.extend(
                layer
                    .entries
                    .iter()
                    .map(|(path, input)| (path.as_str(), *input)),
            );
            pending.extend(&layer.below.0);
        }
        found.sort_by(|left, right| left.0.cmp(right.0));
        found.dedup_by(|later, first| later.0 == first.0);
        found
    }

    /// The inputs these layers make available, with `same_target` cleared.
    pub fn flatten(&self) -> BTreeMap<String, AvailableInput> {
        self.flatten_borrowed()
            .into_iter()
            .map(|(path, input)| (path.to_owned(), input))
            .collect()
    }
}

/// Layers written once each, however many targets stand on them. A layer
/// follows every layer below it and names those by position.
#[derive(Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(super) struct StoredLayers<'a> {
    layers: Vec<StoredLayer<'a>>,
    #[serde(skip)]
    positions: FxHashMap<*const InputLayer, usize>,
}

#[derive(Deserialize, Serialize)]
struct StoredLayer<'a> {
    entries: Cow<'a, [(String, AvailableInput)]>,
    below: Vec<usize>,
}

impl<'a> StoredLayers<'a> {
    /// Add `layer` and the layers below it, and return its position.
    pub fn store(&mut self, layer: &'a Arc<InputLayer>) -> usize {
        let mut pending = vec![(layer, false)];
        while let Some((layer, below_stored)) = pending.pop() {
            if self.positions.contains_key(&Arc::as_ptr(layer)) {
                continue;
            }
            if !below_stored {
                pending.push((layer, true));
                pending.extend(layer.below.0.iter().map(|below| (below, false)));
                continue;
            }
            let below = layer
                .below
                .0
                .iter()
                .map(|below| self.positions[&Arc::as_ptr(below)])
                .collect();
            self.positions.insert(Arc::as_ptr(layer), self.layers.len());
            self.layers.push(StoredLayer {
                entries: Cow::Borrowed(&layer.entries),
                below,
            });
        }
        self.positions[&Arc::as_ptr(layer)]
    }

    /// The layers by position, sharing what the stored ones shared. `None`
    /// when a layer names one that does not precede it.
    pub fn restore(self) -> Option<Vec<Arc<InputLayer>>> {
        let mut layers: Vec<Arc<InputLayer>> = Vec::with_capacity(self.layers.len());
        for stored in self.layers {
            let below = stored
                .below
                .into_iter()
                .map(|position| layers.get(position).cloned())
                .collect::<Option<_>>()?;
            layers.push(Arc::new(InputLayer {
                entries: stored.entries.into_owned(),
                below: InputLayers(below),
            }));
        }
        Some(layers)
    }
}

impl Drop for InputLayer {
    /// Layers chain as deep as the dependency graph. Releasing them in a loop
    /// keeps a long chain from overflowing the stack.
    fn drop(&mut self) {
        let mut pending = std::mem::take(&mut self.below.0);
        while let Some(layer) = pending.pop() {
            if let Some(mut layer) = Arc::into_inner(layer) {
                pending.append(&mut layer.below.0);
            }
        }
    }
}

impl std::fmt::Debug for InputLayer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("InputLayer")
            .field("entries", &self.entries.len())
            .field("below", &self.below.0.len())
            .finish()
    }
}

impl std::fmt::Debug for InputLayers {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_list().entries(&self.0).finish()
    }
}

#[cfg(test)]
mod tests {
    use struo_cas::Digest;

    use super::*;

    fn input(value: u64, materialized: bool) -> AvailableInput {
        AvailableInput {
            blob_digest: Digest::of_bytes(&value.to_le_bytes()),
            same_target: true,
            materialized,
        }
    }

    /// What dependents merged before layers: each dependency's complete
    /// inputs in order, a later one replacing an earlier one.
    fn merged(
        dependencies: &[usize],
        outcomes: &[BTreeMap<String, AvailableInput>],
    ) -> BTreeMap<String, AvailableInput> {
        let mut inputs = BTreeMap::new();
        for dependency in dependencies {
            for (path, input) in &outcomes[*dependency] {
                inputs.insert(
                    path.clone(),
                    AvailableInput {
                        same_target: false,
                        ..*input
                    },
                );
            }
        }
        inputs
    }

    fn comparable(inputs: &BTreeMap<String, AvailableInput>) -> Vec<(&str, Digest, bool, bool)> {
        inputs
            .iter()
            .map(|(path, input)| {
                (
                    path.as_str(),
                    input.blob_digest,
                    input.same_target,
                    input.materialized,
                )
            })
            .collect()
    }

    #[test]
    fn flattening_matches_merging_complete_inputs_in_dependency_order() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % bound as u64).unwrap()
        };
        for _ in 0..200 {
            let mut outcomes: Vec<BTreeMap<String, AvailableInput>> = Vec::new();
            let mut layers: Vec<Arc<InputLayer>> = Vec::new();
            let mut layered = 0;
            for target in 0..24_usize {
                let dependencies: Vec<usize> =
                    (0..next(5).min(target)).map(|_| next(target)).collect();
                let mut below = InputLayers::new(
                    dependencies
                        .iter()
                        .map(|dependency| Arc::clone(&layers[*dependency]))
                        .collect(),
                );
                if next(2) == 0 {
                    below = InputLayers::new(vec![InputLayer::group(below.0, None)]);
                }
                let before = below.flatten();
                assert_eq!(
                    comparable(&before),
                    comparable(&merged(&dependencies, &outcomes))
                );

                // Outputs of its own, some at a path another target also
                // writes, then a changed and sometimes a removed inherited
                // path, as an action that restores or replaces inputs does.
                let mut after = before.clone();
                for output in 0..next(3) {
                    let path = if next(4) == 0 {
                        format!("shared/{}", next(3))
                    } else {
                        format!("out/{target}/{output}")
                    };
                    after.insert(path, input(next(1 << 20) as u64, next(2) == 0));
                }
                let inherited: Vec<String> = before.keys().cloned().collect();
                if !inherited.is_empty() && next(3) == 0 {
                    let path = &inherited[next(inherited.len())];
                    let changed = after.get_mut(path).unwrap();
                    changed.materialized = !changed.materialized;
                }
                if !inherited.is_empty() && next(6) == 0 {
                    after.remove(&inherited[next(inherited.len())]);
                }
                let removed = before.keys().any(|path| !after.contains_key(path));
                let layer = InputLayer::between(&below, &below.flatten_borrowed(), &after);
                assert_eq!(layer.is_none(), removed);
                layered += usize::from(layer.is_some());
                layers.push(layer.unwrap_or_else(|| InputLayer::whole(&after)));
                outcomes.push(after);
            }
            assert!(layered > 12);
        }
    }

    #[test]
    fn a_layer_keeps_only_what_changed_above_the_layers_below() {
        let base = InputLayer::whole(&BTreeMap::from([
            ("a".to_string(), input(1, false)),
            ("b".to_string(), input(2, false)),
        ]));
        let below = InputLayers::new(vec![base]);
        let before = below.flatten();
        let mut after = before.clone();
        after.get_mut("a").unwrap().materialized = true;
        after.get_mut("b").unwrap().same_target = true;
        after.insert("c".to_string(), input(3, true));

        let layer = InputLayer::between(&below, &below.flatten_borrowed(), &after).unwrap();

        assert_eq!(
            layer
                .entries
                .iter()
                .map(|(path, _)| path.as_str())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );
        let flat = InputLayers::new(vec![layer]).flatten();
        assert!(flat["a"].materialized);
        assert!(!flat["b"].materialized);
        assert!(flat.values().all(|input| !input.same_target));
    }

    #[test]
    fn stored_layers_keep_shared_inputs_once_and_restore_the_same_values() {
        let base = InputLayer::whole(&BTreeMap::from([
            ("base".to_string(), input(1, false)),
            ("both".to_string(), input(2, false)),
        ]));
        let on = |below: &[&Arc<InputLayer>], path: &str, value| {
            InputLayer::above(
                &InputLayers::new(below.iter().map(|layer| Arc::clone(layer)).collect()),
                [(path.to_string(), input(value, true))],
            )
        };
        let left = on(&[&base], "both", 3);
        let right = on(&[&base], "right", 4);
        // `left` replaces a path of `base`, so the order of the two decides
        // which value `top` and `swapped` see.
        let top = on(&[&base, &left], "top", 5);
        let swapped = on(&[&left, &right, &base], "top", 6);
        let roots = [&top, &swapped, &base];

        let mut stored = StoredLayers::default();
        let positions = roots.map(|layer| stored.store(layer));
        let text = serde_json::to_string(&stored).unwrap();
        assert_eq!(text.matches("\"base\"").count(), 1);

        let restored = serde_json::from_str::<StoredLayers>(&text)
            .unwrap()
            .restore()
            .unwrap();
        for (layer, position) in roots.into_iter().zip(positions) {
            let expected = InputLayers::new(vec![Arc::clone(layer)]).flatten();
            let actual = InputLayers::new(vec![Arc::clone(&restored[position])]).flatten();
            assert_eq!(comparable(&actual), comparable(&expected));
        }
        let shared = &restored[positions[2]];
        assert!(Arc::ptr_eq(shared, &restored[positions[0]].below.0[0]));
        assert!(Arc::ptr_eq(shared, &restored[positions[1]].below.0[2]));

        let forward = r#"[{"entries": [], "below": [1]}, {"entries": [], "below": []}]"#;
        assert!(serde_json::from_str::<StoredLayers>(forward)
            .unwrap()
            .restore()
            .is_none());
    }

    #[test]
    fn repeated_changes_keep_the_last_value() {
        let layer = InputLayer::above(
            &InputLayers::default(),
            [
                ("path".to_string(), input(1, true)),
                ("other".to_string(), input(2, false)),
                ("path".to_string(), input(3, false)),
            ],
        );
        let flat = InputLayers::new(vec![layer]).flatten();
        assert_eq!(flat.len(), 2);
        assert_eq!(flat["path"].blob_digest, input(3, false).blob_digest);
        assert!(!flat["path"].materialized);
    }

    #[test]
    fn shared_groups_follow_member_order_and_updated_inputs() {
        let first = InputLayer::whole(&BTreeMap::from([("path".to_string(), input(1, false))]));
        let second = InputLayer::whole(&BTreeMap::from([("path".to_string(), input(2, true))]));
        let updated = InputLayer::whole(&BTreeMap::from([("path".to_string(), input(2, false))]));
        let mut previous = None;
        for (members, expected) in [
            (
                vec![Arc::clone(&first), Arc::clone(&second)],
                Some((2, true)),
            ),
            (
                vec![Arc::clone(&first), Arc::clone(&second)],
                Some((2, true)),
            ),
            (vec![second, Arc::clone(&first)], Some((1, false))),
            (vec![first, updated], Some((2, false))),
            (Vec::new(), None),
        ] {
            let group = InputLayer::group(members, previous.as_ref());
            let flat = InputLayers::new(vec![Arc::clone(&group)]).flatten();
            if let Some((value, materialized)) = expected {
                assert_eq!(flat.len(), 1);
                assert_eq!(
                    flat["path"].blob_digest,
                    input(value, materialized).blob_digest
                );
                assert_eq!(flat["path"].materialized, materialized);
                assert!(!flat["path"].same_target);
            } else {
                assert!(flat.is_empty());
            }
            previous = Some(group);
        }
    }

    #[test]
    fn a_chain_as_deep_as_a_large_graph_flattens_and_drops() {
        let mut layers = InputLayers::default();
        for depth in 0..300_000_u64 {
            layers = InputLayers::new(vec![InputLayer::above(
                &layers,
                [(format!("out/{depth}"), input(depth, false))],
            )]);
        }
        assert_eq!(layers.flatten().len(), 300_000);
        drop(layers);
    }

    #[test]
    fn lookup_and_flatten_borrowed_match_flatten_across_empty_and_overridden_layers() {
        let empty = InputLayer::above(&InputLayers::default(), []);
        let base = InputLayer::above(
            &InputLayers::default(),
            [
                ("a".to_string(), input(1, true)),
                ("shared".to_string(), input(2, false)),
            ],
        );
        let top = InputLayer::above(
            &InputLayers::new(vec![Arc::clone(&empty), Arc::clone(&base)]),
            [
                ("shared".to_string(), input(3, true)),
                ("z".to_string(), input(4, false)),
            ],
        );
        let layers = InputLayers::new(vec![empty, base, Arc::clone(&top)]);
        let flat = layers.flatten();
        let borrowed = layers.flatten_borrowed();

        assert_eq!(borrowed.len(), flat.len());
        for ((borrowed_path, borrowed_input), (owned_path, owned_input)) in
            borrowed.iter().zip(flat.iter())
        {
            assert_eq!(*borrowed_path, owned_path.as_str());
            assert_eq!(borrowed_input.blob_digest, owned_input.blob_digest);
            assert_eq!(borrowed_input.materialized, owned_input.materialized);
            assert_eq!(borrowed_input.same_target, owned_input.same_target);
            let looked_up = top
                .lookup(borrowed_path)
                .expect("path visible in top layer");
            assert_eq!(looked_up.blob_digest, owned_input.blob_digest);
            assert_eq!(looked_up.materialized, owned_input.materialized);
        }
        assert!(top.lookup("missing").is_none());
    }
}
