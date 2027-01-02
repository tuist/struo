use super::{
    check_execution_attributes, materialize_cached_outputs, BuildSession, BuiltRoots, Context,
    HashSet, Result,
};

impl BuildSession {
    /// Build several roots through one scheduler run, so the closure they
    /// share is analyzed and looked up once instead of once per root.
    /// A root whose kind has no impl yields `None`, like
    /// [`BuildSession::build_with_analysis`].
    pub fn build_roots<'a>(
        &'a self,
        run_id: &'a str,
        selected: &'a [String],
    ) -> futures::future::BoxFuture<'a, Result<BuiltRoots>> {
        Box::pin(async move {
            let mut roots = Vec::with_capacity(selected.len());
            let mut retained = HashSet::new();
            for id in selected {
                let target = self.select_compatible_target(id).await?;
                let has_impl = self.analyzer.target_kind_has_impl(&target.kind);
                let target = if target.deferred.is_some() && has_impl {
                    target
                } else {
                    self.resolve_definition(&target).await?
                };
                if self.analyzer.target_kind_has_impl(&target.kind) {
                    retained.insert(target.label.id.clone());
                } else {
                    check_execution_attributes(&self.analyzer, &self.workspace, &target)?;
                    anyhow::ensure!(
                    self.producers.execution().is_none(),
                    "provider execution requires declared actions; target `{}` has no implementation",
                    target.label.id,
                );
                }
                roots.push(target);
            }
            let mut outcomes = if retained.is_empty() {
                std::collections::HashMap::new()
            } else {
                let reachable = self.reachable_analysis_targets_from(retained.iter().cloned())?;
                tracing::debug!(
                    roots = retained.len(),
                    reachable = reachable.len(),
                    "building graph roots through one Starlark analysis run"
                );
                self.build_reachable_retaining(run_id, &reachable, &retained, false)
                    .await?
            };
            let mut built = Vec::with_capacity(roots.len());
            for target in roots {
                let outcome = if retained.contains(&target.label.id) {
                    let outcome = outcomes.remove(&target.label.id).with_context(|| {
                        format!("missing build outcome for `{}`", target.label.id)
                    })?;
                    materialize_cached_outputs(&outcome, self.repair())
                        .await
                        .with_context(|| {
                            format!("materializing outputs for {}", target.label.id)
                        })?;
                    Some(outcome)
                } else {
                    None
                };
                built.push((target, outcome));
            }
            self.persist_graph_tool_cache();
            Ok(built)
        })
    }
}
