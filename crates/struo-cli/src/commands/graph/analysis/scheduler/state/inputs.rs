use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use anyhow::{Context, Result};
use struo_cas::Digest;
use struo_frontend::analysis::SharedProvider;
use struo_frontend::GraphTarget;

use super::{BuildState, DependencyInputs, InputLayer, InputLayers};

#[derive(Default)]
pub(super) struct DefinitionGroups(rustc_hash::FxHashMap<u64, Arc<InputLayer>>);

impl DefinitionGroups {
    // Anchor boundaries to dependency digests so inserting one definition
    // doesn't prevent sharing all the groups that follow it.
    pub(super) fn push_chunk(
        &mut self,
        chunk: &mut Vec<Arc<InputLayer>>,
        digest: Digest,
        layers: &mut Vec<Arc<InputLayer>>,
    ) {
        if digest.as_bytes()[0].trailing_zeros() >= 5 || chunk.len() >= 128 {
            self.finish(std::mem::take(chunk), layers);
        }
    }

    pub(super) fn finish(
        &mut self,
        chunk: Vec<Arc<InputLayer>>,
        layers: &mut Vec<Arc<InputLayer>>,
    ) {
        use std::hash::Hasher;
        if chunk.len() < 2 {
            layers.extend(chunk);
            return;
        }
        let mut hash = rustc_hash::FxHasher::default();
        for layer in &chunk {
            hash.write_usize(Arc::as_ptr(layer) as usize);
        }
        let key = hash.finish();
        let group = InputLayer::group(chunk, self.0.get(&key));
        self.0.insert(key, Arc::clone(&group));
        layers.push(group);
    }
}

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
            if !early_dependencies {
                action_digests.push((dep_id.clone(), digest));
            }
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
                if !early_dependencies {
                    action_digests.push((dep_id.clone(), digest));
                }
            }
            providers_by_role.insert(role.clone(), role_providers);
        }
        let mut definition_layers = Vec::new();
        // Pipelined targets get their final key in flush_pending_outcomes.
        if !early_dependencies {
            action_digests.reserve_exact(target.definition_deps.len());
        }
        for dep_id in target
            .definition_ids()
            .filter(|dep_id| reachable.contains(*dep_id))
        {
            let (_, digest) =
                self.read_dependency(dep_id, &mut definition_layers, early_dependencies)?;
            self.definition_inputs
                .push_chunk(&mut definition_layers, digest, &mut layers);
            if !early_dependencies {
                action_digests.push((dep_id.clone(), digest));
            }
        }
        self.definition_inputs
            .finish(definition_layers, &mut layers);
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
            self.outcomes.remove(dep_id);
            if !self.pending_dep_refs.contains(dep_id) {
                let (provider, digest, layer) = self
                    .completed_dep_meta
                    .remove(dep_id)
                    .with_context(|| format!("missing build outcome for dependency `{dep_id}`"))?;
                layers.push(layer);
                return Ok((provider, digest));
            }
        }
        let (provider, digest, layer) = self
            .completed_dep_meta
            .get(dep_id)
            .with_context(|| format!("missing build outcome for dependency `{dep_id}`"))?;
        layers.push(Arc::clone(layer));
        Ok((provider.clone(), *digest))
    }
}
