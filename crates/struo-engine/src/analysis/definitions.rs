use super::{
    Arc, BTreeSet, BuildScheduler, BuildSession, Context, GraphTarget, HashMap, HashSet, Result,
};

impl BuildSession {
    pub fn resolve_definitions<'a>(
        &'a self,
        scope: super::super::definitions::DefinitionScope<'a>,
    ) -> futures::future::BoxFuture<'a, Result<Vec<GraphTarget>>> {
        Box::pin(async move {
            use super::super::definitions::DefinitionScope;
            let mut pending = Vec::new();
            match scope {
                DefinitionScope::All => return self.resolve_all_definitions().await,
                DefinitionScope::Explicit(id) => {
                    self.select_target(id).await?;
                    pending.push((id.to_owned(), false));
                }
                DefinitionScope::Default => {
                    let kinds = struo_frontend::target_kind_schemas_for_workspace(&self.workspace)?
                        .into_iter()
                        .filter(struo_frontend::TargetKindSchema::expands_graph)
                        .map(|schema| schema.kind)
                        .collect::<BTreeSet<_>>();
                    for target in self.graph_targets().values() {
                        if kinds.contains(&target.kind)
                            && crate::catalog::catalog_roots(target)?.is_some()
                        {
                            pending.push((target.label.id.clone(), true));
                        }
                    }
                    if pending.is_empty() {
                        return self.resolve_all_definitions().await;
                    }
                }
            }
            let mut visited = BTreeSet::new();
            while !pending.is_empty() {
                let selected = std::mem::take(&mut pending)
                    .into_iter()
                    .filter(|entry| visited.insert(entry.clone()))
                    .collect::<Vec<_>>();
                self.settle_promises(selected.iter().map(|(id, _)| id.as_str()))
                    .await?;
                let targets = self.graph_targets();
                for (id, catalog) in selected {
                    let target = &targets[&id];
                    if catalog {
                        if let Some(roots) = crate::catalog::catalog_roots(target)? {
                            pending.extend(roots.into_iter().map(|id| (id, true)));
                            if self.analyzer.target_kind_expands_graph(&target.kind) {
                                pending
                                    .extend(target.definition_ids().cloned().map(|id| (id, false)));
                            } else {
                                pending
                                    .extend(target.dependency_ids().cloned().map(|id| (id, false)));
                            }
                            continue;
                        }
                    }
                    pending.extend(target.dependency_ids().cloned().map(|id| (id, false)));
                }
            }
            Ok(self.sorted_graph())
        })
    }

    pub fn select_target<'a>(
        &'a self,
        id: &'a str,
    ) -> futures::future::BoxFuture<'a, Result<Arc<GraphTarget>>> {
        Box::pin(async move {
            let targets = self.graph_targets();
            if let Some(target) = targets.get(id) {
                return Ok(target.clone());
            }
            let anchor = struo_frontend::deferred_graph::selector_anchor(
                targets
                    .values()
                    .filter_map(|target| target.deferred.as_deref()),
                id,
            )?;
            if let Some(anchor) = anchor {
                let promised = targets
                    .get(&anchor)
                    .with_context(|| format!("deferred selector anchor `{anchor}` is missing"))?;
                self.resolve_definition(promised).await?;
                if let Some(target) = self.graph_targets().get(id) {
                    return Ok(target.clone());
                }
            }
            self.target(id).cloned().map(Arc::new)
        })
    }

    /// [`Self::select_target`] for a target the user named to build, lint,
    /// run, or test: an incompatible one fails with a diagnostic that lists
    /// its unmet tokens and the `--config` that would satisfy them.
    pub fn select_compatible_target<'a>(
        &'a self,
        id: &'a str,
    ) -> futures::future::BoxFuture<'a, Result<Arc<GraphTarget>>> {
        Box::pin(async move {
            let target = self.select_target(id).await?;
            let targets = self.graph_targets();
            if let Some(incompatibility) =
                struo_frontend::incompatible_targets(targets.values().map(AsRef::as_ref))
                    .remove(&target.label.id)
            {
                return Err(struo_frontend::analysis::AnalysisFailure {
                    diagnostic: incompatibility
                        .diagnostic(&target.label.id, self.analyzer.configuration()),
                }
                .into());
            }
            Ok(target)
        })
    }

    async fn resolve_all_definitions(&self) -> Result<Vec<GraphTarget>> {
        loop {
            let targets = self.graph_targets();
            let promises = targets
                .values()
                .filter(|target| target.deferred.is_some())
                .map(|target| target.label.id.as_str())
                .collect::<Vec<_>>();
            if promises.is_empty() {
                return Ok(self.sorted_graph());
            }
            self.settle_promises(promises).await?;
        }
    }

    fn sorted_graph(&self) -> Vec<GraphTarget> {
        let mut graph = self
            .graph_targets()
            .into_values()
            .map(|target| target.as_ref().clone())
            .collect::<Vec<_>>();
        graph.sort_by(|a, b| a.label.id.cmp(&b.label.id));
        graph
    }

    /// Every target of the session's graph, as loaded so far.
    pub fn graph_target_list(&self) -> Vec<GraphTarget> {
        self.graph_targets()
            .into_values()
            .map(|target| target.as_ref().clone())
            .collect()
    }

    pub(super) fn graph_targets(&self) -> HashMap<String, Arc<GraphTarget>> {
        let mut targets = self.targets.clone();
        targets.extend(
            self.resolved_targets
                .lock()
                .expect("resolved graph lock")
                .clone(),
        );
        targets
    }

    pub(super) async fn resolve_definition(
        &self,
        target: &GraphTarget,
    ) -> Result<Arc<GraphTarget>> {
        self.settle_promises([target.label.id.as_str()]).await?;
        self.graph_targets()
            .remove(&target.label.id)
            .context("missing resolved definition")
    }

    /// Settles the deferred targets among `ids` through one scheduler run, so
    /// they expand side by side and the resolved graph is checked and stored
    /// once instead of once per target.
    async fn settle_promises<'a>(&self, ids: impl IntoIterator<Item = &'a str>) -> Result<()> {
        let targets = self.graph_targets();
        let mut promises = BTreeSet::new();
        for id in ids {
            let target = targets.get(id).ok_or_else(|| {
                struo_session::commands::suggest::unknown_target(
                    id,
                    targets.keys().map(AsRef::as_ref),
                )
            })?;
            if target.deferred.is_some() {
                promises.insert(id.to_owned());
            }
        }
        let Some(root_id) = promises.first().cloned() else {
            return Ok(());
        };
        let reachable = self.reachable_in(promises.iter().cloned(), &targets)?;
        let retained = promises.iter().cloned().collect::<HashSet<_>>();
        let scheduler = BuildScheduler::new(
            &root_id,
            self.build_context(),
            &targets,
            &reachable,
            &retained,
            &self.uncached_work,
        )
        .with_completed(
            &self
                .discovery_outcomes
                .lock()
                .expect("discovery outcomes lock"),
        )
        .resolving(promises.iter().cloned().collect());
        let outcomes = scheduler.run().await?;
        self.discovery_outcomes
            .lock()
            .expect("discovery outcomes lock")
            .extend(outcomes);
        let targets = self.graph_targets();
        for id in &promises {
            anyhow::ensure!(
                targets
                    .get(id)
                    .is_some_and(|target| target.deferred.is_none()),
                "unfulfilled promise `{id}`"
            );
        }
        Ok(())
    }
}
