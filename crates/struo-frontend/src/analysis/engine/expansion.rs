use super::*;

impl AnalysisEngine {
    pub fn expand_actions(
        &self,
        target: &GraphTarget,
        workspace: &Path,
        action: &DeclaredAction,
    ) -> Result<AnalysisResult> {
        self.expand_actions_with_artifacts(target, workspace, action, &BTreeMap::new())
    }

    pub fn expand_actions_with_artifacts(
        &self,
        target: &GraphTarget,
        workspace: &Path,
        action: &DeclaredAction,
        artifacts: &BTreeMap<String, (String, String)>,
    ) -> Result<AnalysisResult> {
        let super::super::DeclaredActionOperation::ExpandActions {
            implementation,
            args,
            build_dir,
            read_artifacts,
        } = action
            .operation
            .as_ref()
            .context("missing action expansion")?
        else {
            anyhow::bail!("expected an action expansion");
        };
        planner::check_artifacts(read_artifacts, artifacts)?;
        let mut store = AnalysisStore::with_host_cache(
            workspace.to_path_buf(),
            target.label.package.clone(),
            build_dir.clone(),
            self.host_cache.clone(),
        );
        let execution = self.options.execution_for(target);
        store.execution.clone_from(&execution);
        store.local_execution_state = self.options.local_execution_state;
        let (mut store, result) = with_active_store(store, || {
            Module::with_temp_heap(|module| {
                let callback = self
                    .compiled()?
                    .module
                    .get(implementation)
                    .with_context(|| format!("reading action planner `{implementation}`"))?;
                let callback = module.heap().access_owned_frozen_value(&callback);
                let mut eval = Evaluator::new(&module);
                let context = serde_json::json!({
                    "args": args,
                    "inputs": action.inputs.to_vec(),
                    "outputs": action.outputs,
                    "build_dir": build_dir,
                    "label": {"id": target.label.id, "package": target.label.package},
                    "execution": execution,
                });
                let returned =
                    planner::invoke(&mut eval, callback, context, artifacts, json_to_value)
                        .map_err(|error| {
                            analysis_failure(target, "implementation", &error.to_string())
                        })?;
                if !returned.is_none() {
                    let diagnostic: Diagnostic = serde_json::from_value(value_to_json(returned))
                        .context("action planner must return None or a structured diagnostic")?;
                    return Err(AnalysisFailure { diagnostic }.into());
                }
                Ok::<_, anyhow::Error>(())
            })
        });
        result?;
        super::super::local_state::validate_actions(&store)?;
        let nested = store.actions.iter().any(|action| {
            matches!(
                action.operation,
                Some(super::super::DeclaredActionOperation::ExpandActions { .. })
            )
        });
        planner::check_outputs(implementation, &action.outputs, nested, |output| {
            store
                .actions
                .iter()
                .any(|action| action.outputs.contains(output))
        })?;
        for expanded in &mut store.actions {
            if expanded.presentation.is_none() {
                expanded.presentation = action.presentation.clone().and_then(|mut inherited| {
                    inherited.package = None;
                    inherited.normalized()
                });
            }
        }
        Ok(AnalysisResult {
            actions: store.actions,
            provider: JsonValue::Null,
            declared_outputs: store.declared_outputs,
            observations: store.observations,
        })
    }
}
