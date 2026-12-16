use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use anyhow::{Context, Result};
use struo_cas::Digest;
use struo_frontend::analysis::SharedProvider;
use struo_frontend::GraphTarget;

use super::{BuildState, DependencyInputs, InputLayer, InputLayers};

impl BuildState {
    /// Read `target`'s dependencies, in the order their inputs take
    /// precedence: ordinary dependencies, then roles, then definition
    /// dependencies, a later one replacing an earlier one's path.
    pub(in super::super) fn dependency_inputs(
        &mut self,
        target: &GraphTarget,
        reachable: &HashSet<String>,
    ) -> Result<DependencyInputs> {
        let early_dependencies = self
            .waits
            .dependency_ids(target)
            .any(|id| self.early.contains_key(id) || self.incomplete_dependencies.contains(id));
        if early_dependencies {
            self.incomplete_dependencies.insert(target.label.id.clone());
        }
        let mut providers = Vec::new();
        let mut providers_by_role = BTreeMap::new();
        let mut action_digests = Vec::new();
        let mut layers = Vec::new();
        for dep_id in target
            .deps
            .iter()
            .filter(|dep_id| reachable.contains(*dep_id))
        {
            let (provider, digest) =
                self.read_dependency(dep_id, &mut layers, early_dependencies)?;
            providers.push(provider);
            action_digests.push((dep_id.clone(), digest));
        }
        for (role, dep_ids) in &target.dependency_edges {
            if !self.waits.on_role(target, role) {
                continue;
            }
            let mut role_providers = Vec::new();
            for dep_id in dep_ids.iter().filter(|dep_id| reachable.contains(*dep_id)) {
                let (provider, digest) =
                    self.read_dependency(dep_id, &mut layers, early_dependencies)?;
                role_providers.push(provider);
                action_digests.push((dep_id.clone(), digest));
            }
            providers_by_role.insert(role.clone(), role_providers);
        }
        let mut definition_layers = Vec::new();
        for dep_id in target
            .definition_deps
            .iter()
            .filter(|dep_id| reachable.contains(*dep_id))
        {
            let (_, digest) =
                self.read_dependency(dep_id, &mut definition_layers, early_dependencies)?;
            action_digests.push((dep_id.clone(), digest));
        }
        if !definition_layers.is_empty() {
            let identity = Arc::as_ptr(&target.definition_deps) as usize;
            let previous = self
                .definition_inputs
                .get(&identity)
                .map(|(_, layer)| layer);
            let group = InputLayer::group(definition_layers, previous);
            self.definition_inputs.insert(
                identity,
                (Arc::clone(&target.definition_deps), Arc::clone(&group)),
            );
            layers.push(group);
        }
        let input_layers = InputLayers::new(layers);
        self.scheduled
            .insert(target.label.id.clone(), input_layers.clone());
        Ok(DependencyInputs {
            providers,
            providers_by_role,
            action_digests,
            input_layers,
            early_dependencies,
        })
    }

    fn read_dependency(
        &mut self,
        dep_id: &str,
        layers: &mut Vec<Arc<InputLayer>>,
        early_consumer: bool,
    ) -> Result<(SharedProvider, Digest)> {
        if early_consumer {
            self.pending_dep_refs.insert(dep_id.to_owned());
        }
        let remaining = self
            .remaining_readers
            .get_mut(dep_id)
            .with_context(|| format!("missing reader count for `{dep_id}`"))?;
        *remaining = remaining
            .checked_sub(1)
            .with_context(|| format!("dependency `{dep_id}` had no remaining readers"))?;

        if let Some(early) = self.early.get(dep_id) {
            layers.push(Arc::clone(&early.layer));
            return Ok((early.provider.clone(), Digest::of_bytes(dep_id.as_bytes())));
        }
        if *remaining == 0 {
            if !self.pending_dep_refs.contains(dep_id) {
                self.completed_dep_meta.remove(dep_id);
            }
            let outcome = self
                .outcomes
                .remove(dep_id)
                .with_context(|| format!("missing build outcome for dependency `{dep_id}`"))?;
            layers.push(match outcome.input_layer {
                Some(layer) => layer,
                None => InputLayer::above(&InputLayers::default(), outcome.available_inputs),
            });
            return Ok((outcome.provider, outcome.action_digest));
        }
        let outcome = self
            .outcomes
            .get_mut(dep_id)
            .with_context(|| format!("missing build outcome for dependency `{dep_id}`"))?;
        // An outcome that did not come from building the target here, such as
        // one a snapshot restored, names no layers below it.
        let layer = outcome
            .input_layer
            .get_or_insert_with(|| InputLayer::whole(&outcome.available_inputs));
        layers.push(Arc::clone(layer));
        Ok((outcome.provider.clone(), outcome.action_digest))
    }
}
