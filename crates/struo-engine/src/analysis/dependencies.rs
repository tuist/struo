use std::collections::{BTreeMap, HashSet};

use struo_core::{
    DeclaredLicense, DependencyInventory, OsvCoordinate, ResolvedDependency, RunEvent,
};
use struo_frontend::AttrValue;

use super::BuildSession;
use crate::verb::VerbRunRecord;

impl BuildSession {
    #[allow(clippy::too_many_lines)]
    pub fn collect_dependencies(&self, root: &str) -> DependencyInventory {
        let budget = (self.resources.limits().memory_bytes / 64).min(8 * 1024 * 1024);
        let mut inventory = DependencyInventory {
            schema: 1,
            ..Default::default()
        };
        let Some(permit) = self.resources.try_reserve_memory(budget) else {
            return inventory;
        };
        inventory.reservation = Some(permit);
        let resolved = self.resolved_targets.lock().expect("resolved graph lock");
        let mut stack = vec![root];
        let mut seen = HashSet::from([root]);
        let mut packages: BTreeMap<_, (Option<OsvCoordinate>, Option<DeclaredLicense>)> =
            BTreeMap::new();
        let mut used = 128_u64;
        inventory.complete = true;
        while let Some(id) = stack.pop() {
            if used > budget {
                inventory.complete = false;
                break;
            }
            let Some(target) = resolved.get(id).or_else(|| self.targets.get(id)) else {
                inventory.complete = false;
                continue;
            };
            inventory.complete &= target.deferred.is_none() && target.diagnostics.is_empty();
            // Definition/acquisition gates can prefetch unselected packages.
            for dependency in target
                .deps
                .iter()
                .chain(target.dependency_edges.values().flatten())
            {
                if seen.contains(dependency.as_str()) {
                    continue;
                }
                used += 128;
                if used > budget {
                    inventory.complete = false;
                    break;
                }
                seen.insert(dependency.as_str());
                stack.push(dependency.as_str());
            }
            let additional = match target.attrs.get("_dependency_inventories") {
                None => &[][..],
                Some(AttrValue::List(values)) => values.as_slice(),
                Some(_) => {
                    inventory.complete = false;
                    &[][..]
                }
            };
            for value in target
                .attrs
                .get("_dependency_inventory")
                .into_iter()
                .chain(additional)
            {
                if used > budget {
                    inventory.complete = false;
                    break;
                }
                let AttrValue::Map(fields) = value else {
                    inventory.complete = false;
                    continue;
                };
                if fields.len() > 16
                    || fields.iter().any(|(key, value)| {
                        !matches!(key.as_str(), "license_declaration" | "license_provenance")
                            && value.as_str().is_none_or(|text| {
                                text.len() > 1024 || text.chars().any(char::is_control)
                            })
                    })
                {
                    inventory.complete = false;
                    continue;
                }
                let get = |key: &str| fields.get(key).and_then(AttrValue::as_str).unwrap_or("");
                let resolver_id = get("resolver_id");
                let family = get("resolver_family");
                if resolver_id.len() != 64
                    || hex::decode(resolver_id).is_err()
                    || family.is_empty()
                    || family.len() > 128
                {
                    inventory.complete = false;
                    continue;
                }
                if !inventory.coverage.contains_key(resolver_id) {
                    used += (resolver_id.len() + family.len() + 128) as u64;
                    if used > budget {
                        inventory.complete = false;
                        break;
                    }
                    inventory
                        .coverage
                        .insert(resolver_id.to_owned(), family.to_owned());
                } else if inventory.coverage[resolver_id] != family {
                    inventory.complete = false;
                }
                inventory.complete &= matches!(get("complete"), "" | "true");
                if get("name").is_empty() {
                    continue;
                }
                let osv = ["osv_ecosystem", "osv_name", "osv_version"]
                    .iter()
                    .any(|key| !get(key).is_empty())
                    .then(|| OsvCoordinate {
                        ecosystem: get("osv_ecosystem").to_owned(),
                        name: get("osv_name").to_owned(),
                        version: get("osv_version").to_owned(),
                    });
                let mut package = ResolvedDependency {
                    namespace: get("namespace").to_owned(),
                    name: get("name").to_owned(),
                    version: get("version").to_owned(),
                    source_id: get("source_id").to_owned(),
                    revision: get("revision").to_owned(),
                    osv,
                    declared_license: (get("license_declaration").len() <= 1024
                        && get("license_provenance").len() <= 1024)
                        .then(|| DeclaredLicense {
                            declaration: get("license_declaration").to_owned(),
                            provenance: get("license_provenance").to_owned(),
                        })
                        .filter(DeclaredLicense::is_valid),
                };
                if !package.is_valid() {
                    inventory.complete = false;
                    continue;
                }
                let bytes = package.accounted_bytes() as u64;
                let metadata = (package.osv.take(), package.declared_license.take());
                match packages.entry(package) {
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        inventory.complete &= entry.get().0 == metadata.0;
                        if entry.get().1 != metadata.1 {
                            entry.get_mut().1 = None;
                        }
                    }
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        used += bytes;
                        if used > budget {
                            inventory.complete = false;
                            break;
                        }
                        entry.insert(metadata);
                    }
                }
            }
        }
        inventory.complete &= !inventory.coverage.is_empty();
        inventory.dependencies = packages
            .into_iter()
            .map(|(mut package, (osv, license))| {
                package.osv = osv;
                package.declared_license = license;
                package
            })
            .collect();
        inventory
    }

    pub fn report_dependencies<'a>(
        &'a self,
        record: &'a mut VerbRunRecord,
    ) -> futures::future::BoxFuture<'a, ()> {
        Box::pin(async move {
            if !self.report_dependencies {
                return;
            }
            let inventory = self.collect_dependencies(&record.target);
            record.dependency_inventory = Some(inventory);
            if let Some(bus) = &self.event_bus {
                report_record(bus, record).await;
            }
        })
    }

    pub fn report_failed_dependencies<'a>(
        &'a self,
        root: &'a str,
    ) -> futures::future::BoxFuture<'a, ()> {
        Box::pin(async move {
            if !self.report_dependencies {
                return;
            }
            if let Some(bus) = &self.event_bus {
                let mut inventory = self.collect_dependencies(root);
                inventory.complete = false;
                report_inventory(bus, format!("build:{root}"), Some(&inventory)).await;
            }
        })
    }
}

pub fn report_record<'a>(
    bus: &'a struo_core::RunEventBus,
    record: &'a VerbRunRecord,
) -> futures::future::BoxFuture<'a, ()> {
    Box::pin(async move {
        let scope_id = format!("{}:{}", record.verb, record.target);
        report_inventory(bus, scope_id, record.dependency_inventory.as_ref()).await;
    })
}

async fn report_inventory(
    bus: &struo_core::RunEventBus,
    scope_id: String,
    inventory: Option<&DependencyInventory>,
) {
    if let Some(inventory) = inventory.filter(|inventory| inventory.schema == 1) {
        let resolved = inventory
            .dependencies
            .iter()
            .map(|dependency| RunEvent::DependencyResolved {
                at_epoch_ms: struo_session::bus_events::now_ms(),
                scope_id: scope_id.clone(),
                dependency: std::sync::Arc::new(dependency.clone()),
            })
            .collect::<Vec<_>>();
        bus.publish_all(resolved).await;
    }
    bus.publish(RunEvent::DependencyInventoryCompleted {
        at_epoch_ms: struo_session::bus_events::now_ms(),
        scope_id,
        dependency_count: inventory.map_or(0, |inventory| inventory.dependencies.len() as u64),
        complete: inventory.is_some_and(|inventory| inventory.schema == 1 && inventory.complete),
        coverage: inventory.map_or_else(BTreeMap::new, |inventory| inventory.coverage.clone()),
    });
}
