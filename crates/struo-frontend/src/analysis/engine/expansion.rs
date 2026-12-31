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
        anyhow::ensure!(
            artifacts.len() == read_artifacts.len()
                && artifacts.iter().all(|(path, (_, text))| {
                    read_artifacts
                        .get(path)
                        .is_some_and(|limit| text.len() <= *limit as usize)
                }),
            "action planner artifacts do not match declared paths and limits"
        );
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
                let mut context = serde_json::json!({
                    "args": args,
                    "inputs": action.inputs.to_vec(),
                    "outputs": action.outputs,
                    "build_dir": build_dir,
                    "label": {"id": target.label.id, "package": target.label.package},
                    "execution": execution,
                });
                if !artifacts.is_empty() {
                    context["artifacts"] = artifact_context(artifacts);
                }
                let context = json_to_value(eval.heap(), &context);
                let returned = eval
                    .eval_function(callback, &[context], &[])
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
        if store.actions.iter().any(|action| {
            matches!(
                action.operation,
                Some(super::super::DeclaredActionOperation::ExpandActions { .. })
            )
        }) {
            anyhow::bail!("action planners cannot recursively expand actions");
        }
        for output in &action.outputs {
            if !store
                .actions
                .iter()
                .any(|action| action.outputs.contains(output))
            {
                anyhow::bail!(
                    "action planner `{implementation}` did not declare promised output `{output}`"
                );
            }
        }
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

fn artifact_context(artifacts: &BTreeMap<String, (String, String)>) -> JsonValue {
    JsonValue::Object(
        artifacts
            .iter()
            .map(|(path, (digest, text))| {
                (
                    path.clone(),
                    serde_json::json!({"digest": digest, "text": text}),
                )
            })
            .collect(),
    )
}
