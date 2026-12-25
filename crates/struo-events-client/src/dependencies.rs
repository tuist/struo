use std::collections::BTreeMap;

use prost::Message;

use crate::proto::{
    run_event::Payload, DependencyInventoryChunk, DependencyInventoryCompleted,
    DependencyInventoryCoverage, InventoryState, OsvCoordinate, ResolvedDependency,
};
use crate::EventSession;

#[derive(Default)]
pub(crate) struct InventoryScope {
    chunks: u32,
    valid: bool,
}

impl EventSession {
    pub(crate) fn push_dependency(
        &mut self,
        scope_id: &str,
        dependency: &struo_foundation::ResolvedDependency,
        epoch_ms: i64,
    ) {
        if !self.dependency_inventory_enabled || scope_id.len() > 1024 {
            return;
        }
        // Producers stream one root at a time. Bound malformed/interleaved
        // producers too, independently of the transport ring's byte budget.
        if self.dependency_scopes.len() >= 1024 && !self.dependency_scopes.contains_key(scope_id) {
            self.record_producer_loss(1);
            return;
        }
        let scope = self
            .dependency_scopes
            .entry(scope_id.to_owned())
            .or_insert(InventoryScope {
                chunks: 0,
                valid: true,
            });
        let chunk_index = scope.chunks;
        scope.chunks = scope.chunks.saturating_add(1);
        scope.valid &= dependency.is_valid();
        let mut chunk = DependencyInventoryChunk {
            scope_id: scope_id.to_owned(),
            chunk_index,
            dependencies: vec![ResolvedDependency {
                namespace: dependency.namespace.clone(),
                name: dependency.name.clone(),
                version: dependency.version.clone(),
                source_id: hex::decode(&dependency.source_id).unwrap_or_default(),
                revision: dependency.revision.clone(),
                osv: dependency.osv.as_ref().map(|osv| OsvCoordinate {
                    ecosystem: osv.ecosystem.clone(),
                    name: osv.name.clone(),
                    version: osv.version.clone(),
                }),
                declared_license: dependency
                    .declared_license
                    .as_ref()
                    .filter(|license| self.declared_license_enabled && license.is_valid())
                    .map(|license| crate::proto::DeclaredLicense {
                        declaration: license.declaration.clone(),
                        provenance: license.provenance.clone(),
                    }),
            }],
        };
        // One bounded record per chunk keeps publication incremental and lets
        // normal transport backpressure drain arbitrarily large inventories.
        if chunk.encoded_len().saturating_add(64) > self.max_event_bytes() {
            chunk.dependencies[0].declared_license = None;
        }
        let fits = chunk.encoded_len().saturating_add(64) <= self.max_event_bytes();
        self.dependency_scopes.get_mut(scope_id).unwrap().valid &= fits;
        self.push_ordinary(Payload::DependencyInventoryChunk(chunk), epoch_ms, 0);
    }

    pub(crate) fn complete_dependency_inventory(
        &mut self,
        scope_id: &str,
        dependency_count: u64,
        complete: bool,
        coverage: &BTreeMap<String, String>,
        epoch_ms: i64,
    ) {
        if !self.dependency_inventory_enabled || scope_id.len() > 1024 {
            return;
        }
        let scope = self
            .dependency_scopes
            .remove(scope_id)
            .unwrap_or(InventoryScope {
                chunks: 0,
                valid: dependency_count == 0,
            });
        let complete = complete
            && scope.valid
            && u64::from(scope.chunks) == dependency_count
            && !coverage.is_empty()
            && self.producer_dropped_events() == 0;
        self.push_ordinary(
            Payload::DependencyInventoryCompleted(DependencyInventoryCompleted {
                scope_id: scope_id.to_owned(),
                chunk_count: scope.chunks,
                dependency_count,
                state: if complete {
                    InventoryState::Complete
                } else {
                    InventoryState::Incomplete
                } as i32,
                coverage: coverage
                    .iter()
                    .map(|(id, family)| DependencyInventoryCoverage {
                        resolver_id: id.clone(),
                        resolver_family: family.clone(),
                    })
                    .collect(),
            }),
            epoch_ms,
            0,
        );
    }
}
