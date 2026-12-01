use super::*;

#[derive(Debug)]
pub struct ExpandedGraph {
    pub targets: Vec<GraphTarget>,
    pub observations: AnalysisObservations,
}

impl AnalysisEngine {
    pub fn validate_graph(&self, workspace: &Path, graph: &[GraphTarget]) -> Vec<Diagnostic> {
        crate::workspace_validator::validate_graph(
            workspace,
            graph,
            &self.compiled.target_kind_schemas,
        )
    }

    pub fn expand_graph(
        &self,
        workspace: &Path,
        target: &GraphTarget,
        inputs: &JsonValue,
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
        store.execution.clone_from(&self.options.execution);
        store.graph_expansion = true;
        let (store, result) = with_active_store(store, || {
            Module::with_temp_heap(|module| {
                let callback = self
                    .compiled
                    .module
                    .get(implementation)
                    .with_context(|| format!("reading graph expander `{implementation}`"))?;
                let callback = module.heap().access_owned_frozen_value(&callback);
                let mut eval = Evaluator::new(&module);
                let mut context = inputs.clone();
                context["args"] = expansion.request.args.clone();
                context["after"] = serde_json::to_value(&expansion.request.after)?;
                context["label"] = serde_json::to_value(&expansion.owner)?;
                context["execution"] = serde_json::to_value(&self.options.execution)?;
                context["configuration"] = serde_json::to_value(&self.configuration)?;
                let callback_context = json_to_value(eval.heap(), &context);
                drop(context);
                let returned = eval
                    .eval_function(callback, &[callback_context], &[])
                    .map_err(|error| analysis_failure(target, "deferred", &error.to_string()))?;
                let raw = value_to_json(returned);
                crate::resolution::deferred_output(
                    expansion,
                    raw,
                    &self.compiled.target_kind_schemas,
                )
                .map_err(anyhow::Error::new)
            })
        });
        let targets = result?;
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
