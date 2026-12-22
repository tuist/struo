use super::{
    Arc, BTreeSet, BuildScheduler, BuildSession, Context, GraphTarget, HashMap, HashSet, Result,
};

impl BuildSession {
    pub(in crate::commands::graph) async fn resolve_definitions(
        &self,
        scope: super::super::definitions::DefinitionScope<'_>,
    ) -> Result<Vec<GraphTarget>> {
        use super::super::definitions::DefinitionScope;
        let mut pending = std::collections::VecDeque::new();
        match scope {
            DefinitionScope::All => return self.resolve_all_definitions().await,
            DefinitionScope::Explicit(id) => {
                self.select_target(id).await?;
                pending.push_back((id.to_owned(), false));
            }
            DefinitionScope::Default => {
                let kinds = struo_frontend::target_kind_schemas_for_workspace(&self.workspace)?
                    .into_iter()
                    .filter(struo_frontend::TargetKindSchema::expands_graph)
                    .map(|schema| schema.kind)
                    .collect::<BTreeSet<_>>();
                for target in self.graph_targets().values() {
                    if kinds.contains(&target.kind)
                        && crate::commands::query::test_plan::catalog_roots(target)?.is_some()
                    {
                        pending.push_back((target.label.id.clone(), true));
                    }
                }
                if pending.is_empty() {
                    return self.resolve_all_definitions().await;
                }
            }
        }
        let mut visited = BTreeSet::new();
        while let Some((id, catalog)) = pending.pop_front() {
            if !visited.insert((id.clone(), catalog)) {
                continue;
            }
            let targets = self.graph_targets();
            let target = targets.get(&id).ok_or_else(|| {
                crate::commands::suggest::unknown_target(&id, targets.keys().map(AsRef::as_ref))
            })?;
            let target = self.resolve_definition(target).await?;
            if catalog {
                if let Some(roots) = crate::commands::query::test_plan::catalog_roots(&target)? {
                    pending.extend(roots.into_iter().map(|id| (id, true)));
                    if self.analyzer.target_kind_expands_graph(&target.kind) {
                        pending.extend(target.definition_ids().cloned().map(|id| (id, false)));
                    } else {
                        pending.extend(target.dependency_ids().cloned().map(|id| (id, false)));
                    }
                    continue;
                }
            }
            pending.extend(target.dependency_ids().cloned().map(|id| (id, false)));
        }
        Ok(self.sorted_graph())
    }

    pub(in crate::commands::graph) async fn select_target(
        &self,
        id: &str,
    ) -> Result<Arc<GraphTarget>> {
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
    }

    /// [`Self::select_target`] for a target the user named to build, lint,
    /// run, or test: an incompatible one fails with a diagnostic that lists
    /// its unmet tokens and the `--config` that would satisfy them.
    pub(in crate::commands::graph) async fn select_compatible_target(
        &self,
        id: &str,
    ) -> Result<Arc<GraphTarget>> {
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
    }

    async fn resolve_all_definitions(&self) -> Result<Vec<GraphTarget>> {
        loop {
            let targets = self.graph_targets();
            let next = targets
                .values()
                .filter(|target| target.deferred.is_some())
                .min_by(|a, b| a.label.id.cmp(&b.label.id));
            let Some(target) = next else {
                return Ok(self.sorted_graph());
            };
            self.resolve_definition(target).await?;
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
    pub(in crate::commands::graph) fn graph_target_list(&self) -> Vec<GraphTarget> {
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
        let mut targets = self.graph_targets();
        let current = targets
            .get(&target.label.id)
            .cloned()
            .context("missing target definition")?;
        if current.deferred.is_none() {
            return Ok(current);
        }
        let reachable = self.reachable_analysis_targets(&current)?;
        let retained = HashSet::from([target.label.id.clone()]);
        let scheduler = BuildScheduler::new(
            &target.label.id,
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
        .resolve_only();
        let outcomes = scheduler.run().await?;
        self.discovery_outcomes
            .lock()
            .expect("discovery outcomes lock")
            .extend(outcomes);
        targets.extend(
            self.resolved_targets
                .lock()
                .expect("resolved graph lock")
                .clone(),
        );
        let resolved = targets
            .remove(&target.label.id)
            .context("missing resolved definition")?;
        anyhow::ensure!(
            resolved.deferred.is_none(),
            "unfulfilled promise `{}`",
            target.label.id
        );
        Ok(resolved)
    }
}
