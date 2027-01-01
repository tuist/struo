use super::*;

// Bind after evaluation: resolvers can construct and edit request dictionaries.
pub(super) fn bind_callbacks(output: &mut JsonValue, path: &str) -> Result<()> {
    if let Some(requests) = output.get_mut("deferred").and_then(JsonValue::as_array_mut) {
        for request in requests {
            anyhow::ensure!(
                request.is_object(),
                "deferred requests must be dictionaries"
            );
            for field in ["implementation", "fallback"] {
                if let Some(JsonValue::String(name)) = request.get_mut(field) {
                    *name = crate::modules::local_callback(path, name)?;
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug)]
pub struct ExpandedGraph {
    pub targets: Vec<GraphTarget>,
    pub observations: AnalysisObservations,
}

impl AnalysisEngine {
    pub fn validate_graph(&self, workspace: &Path, graph: &[GraphTarget]) -> Vec<Diagnostic> {
        let schemas = match self.target_kind_schemas() {
            Ok(schemas) => schemas,
            Err(error) => return vec![Diagnostic::new("invalid_prelude", format!("{error:#}"))],
        };
        crate::workspace_validator::validate_graph(workspace, graph, schemas)
    }

    /// [`Self::validate_graph`] for a graph whose producers have not all run
    /// in this workspace: a source pattern `awaited` accepts names files one of
    /// them writes, so matching none yet is not a diagnostic.
    pub fn validate_graph_awaiting(
        &self,
        workspace: &Path,
        graph: &[GraphTarget],
        awaited: &dyn Fn(&str) -> bool,
    ) -> Vec<Diagnostic> {
        self.validate_graph_awaiting_changes(workspace, graph, awaited, None)
    }

    pub fn validate_graph_awaiting_changes(
        &self,
        workspace: &Path,
        graph: &[GraphTarget],
        awaited: &dyn Fn(&str) -> bool,
        changed_paths: Option<&std::collections::BTreeSet<String>>,
    ) -> Vec<Diagnostic> {
        let schemas = match self.target_kind_schemas() {
            Ok(schemas) => schemas,
            Err(error) => return vec![Diagnostic::new("invalid_prelude", format!("{error:#}"))],
        };
        crate::workspace_validator::validate_graph_awaiting_changes(
            workspace,
            graph,
            schemas,
            awaited,
            changed_paths,
        )
    }

    pub fn validate_graph_refs_awaiting(
        &self,
        workspace: &Path,
        graph: &[&GraphTarget],
        awaited: &dyn Fn(&str) -> bool,
    ) -> Vec<Diagnostic> {
        let schemas = match self.target_kind_schemas() {
            Ok(schemas) => schemas,
            Err(error) => return vec![Diagnostic::new("invalid_prelude", format!("{error:#}"))],
        };
        crate::workspace_validator::validate_graph_refs_awaiting(workspace, graph, schemas, awaited)
    }

    /// Check only source patterns affected by `changed_paths` when the caller
    /// already verified this exact graph and its untouched sources under the
    /// same prelude schemas.
    #[must_use]
    pub fn validate_graph_sources_awaiting_changes(
        &self,
        workspace: &Path,
        graph: &[GraphTarget],
        awaited: &dyn Fn(&str) -> bool,
        changed_paths: &std::collections::BTreeSet<String>,
    ) -> Vec<Diagnostic> {
        crate::workspace_validator::validate_graph_sources_awaiting_changes(
            workspace,
            graph,
            awaited,
            changed_paths,
        )
    }

    /// Validate only `checked`, resolving its references against `targets`,
    /// so a caller that knows the rest of a graph already holds pays for what
    /// changed rather than for the whole graph.
    pub fn validate_targets(
        &self,
        workspace: &Path,
        targets: &std::collections::BTreeMap<&str, &GraphTarget>,
        checked: &[&GraphTarget],
    ) -> Vec<Diagnostic> {
        let schemas = match self.target_kind_schemas() {
            Ok(schemas) => schemas,
            Err(error) => return vec![Diagnostic::new("invalid_prelude", format!("{error:#}"))],
        };
        crate::workspace_validator::validate_targets(workspace, targets, checked, schemas)
    }

    /// Validate newly added, replaced, or newly reachable targets (`direct`)
    /// along with already-validated `dependents` whose edges touch them.
    pub fn validate_expansion_targets(
        &self,
        workspace: &Path,
        targets: &impl crate::workspace_validator::TargetIndex,
        direct: &[&GraphTarget],
        dependents: &[&GraphTarget],
        known_acyclic: &dyn Fn(&str) -> bool,
    ) -> Vec<Diagnostic> {
        let schemas = match self.target_kind_schemas() {
            Ok(schemas) => schemas,
            Err(error) => return vec![Diagnostic::new("invalid_prelude", format!("{error:#}"))],
        };
        crate::workspace_validator::validate_expansion_targets(
            workspace,
            targets,
            direct,
            dependents,
            schemas,
            known_acyclic,
        )
    }

    pub fn expand_graph(
        &self,
        workspace: &Path,
        target: &GraphTarget,
        inputs: &JsonValue,
    ) -> Result<ExpandedGraph> {
        self.expand_graph_owned(workspace, target, inputs.clone())
    }

    pub fn expand_graph_owned(
        &self,
        workspace: &Path,
        target: &GraphTarget,
        inputs: JsonValue,
    ) -> Result<ExpandedGraph> {
        self.validate_loading_resource_pool()?;
        let expansion = target.deferred.as_ref().context("target is not deferred")?;
        let implementation = &expansion.request.implementation;
        let mut store = AnalysisStore::with_host_cache(
            workspace.to_path_buf(),
            expansion.owner.package.clone(),
            String::new(),
            self.host_cache.clone(),
        );
        let execution = self.options.execution_for(target);
        store.execution.clone_from(&execution);
        store.graph_expansion = true;
        let (store, result) = with_active_store(store, || {
            Module::with_temp_heap(|module| {
                let callback = self
                    .compiled()?
                    .module
                    .get(implementation)
                    .with_context(|| format!("reading graph expander `{implementation}`"))?;
                let callback = module.heap().access_owned_frozen_value(&callback);
                let mut eval = Evaluator::new(&module);
                let heap = eval.heap();
                let mut context = crate::analysis::values::deferred_inputs_to_context(heap, inputs);
                let expanded_args = crate::analysis::values::canonical_json_to_value(
                    heap,
                    &expansion.request.args.canonical_json(),
                );
                for (key, member) in [
                    ("args", expanded_args),
                    (
                        "after",
                        json_to_value(heap, &serde_json::to_value(&expansion.request.after)?),
                    ),
                    (
                        "label",
                        json_to_value(heap, &serde_json::to_value(&expansion.owner)?),
                    ),
                    (
                        "execution",
                        json_to_value(heap, &serde_json::to_value(&execution)?),
                    ),
                    (
                        "configuration",
                        json_to_value(heap, &serde_json::to_value(&self.configuration)?),
                    ),
                ] {
                    match context.iter_mut().find(|(known, _)| known == key) {
                        Some(entry) => entry.1 = member,
                        None => context.push((key.to_owned(), member)),
                    }
                }
                let callback_context = heap.alloc(AllocDict(
                    context
                        .iter()
                        .map(|(k, v)| (k.as_str(), *v))
                        .collect::<Vec<_>>(),
                ));
                drop(context);
                let returned = eval
                    .eval_function(callback, &[callback_context], &[])
                    .map_err(|error| analysis_failure(target, "deferred", &error.to_string()))?;
                let captured = crate::analysis::store::with_store_mut(|store| {
                    store.map(|store| std::mem::take(&mut store.captured_arguments))
                })
                .unwrap_or_default();
                let split = crate::analysis::values::split_captured_arguments(returned, &captured);
                drop(captured);
                anyhow::Ok(split)
            })
        });
        let (mut raw, arguments) = result?;
        if let Some((path, _)) = implementation.rsplit_once(':') {
            bind_callbacks(&mut raw, path)?;
        }
        let targets = crate::resolution::deferred_output(
            expansion,
            &target.exec_properties,
            raw,
            arguments,
            &self.compiled()?.target_kind_schemas,
        )
        .map_err(anyhow::Error::new)?;
        anyhow::ensure!(
            store.actions.is_empty(),
            "graph expanders return targets instead of declaring actions"
        );
        crate::deferred_graph::validate_promises(expansion, &targets)?;
        Ok(ExpandedGraph {
            targets,
            observations: store.observations,
        })
    }
}
