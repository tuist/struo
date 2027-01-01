use super::{AnalysisEngine, Result};
#[cfg(test)]
use super::{AnalysisFailure, Arc, BTreeMap, GraphTarget};

impl AnalysisEngine {
    pub(super) fn validate_loading_resource_pool(&self) -> Result<()> {
        for loading in [self.constructor_loading.as_ref(), self.loading.as_ref()]
            .into_iter()
            .flatten()
        {
            loading.validate_resource_pool(&self.host_cache.resources)?;
        }
        Ok(())
    }

    pub(super) fn graph_loading_inputs(
        &self,
        supplied_targets: bool,
    ) -> Result<Option<crate::LoadingInputs>> {
        self.validate_loading_resource_pool()?;
        if let Some(constructor) = &self.constructor_loading {
            constructor.validate_current()?;
        }
        let Some(mut loading) = self.loading.clone() else {
            return Ok(if supplied_targets {
                None
            } else {
                self.constructor_loading.clone()
            });
        };
        if let Some(constructor) = &self.constructor_loading {
            loading.merge(constructor)?;
        }
        Ok(Some(loading))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_analysis_and_graph_expansion_reject_loading_pool_replacement() {
        for constructor_record in [true, false] {
            let pool = Arc::new(struo_foundation::ResourcePool::new(
                struo_foundation::ResourceLimits::new(1, 1024 * 1024 * 1024),
            ));
            super::super::super::with_analysis_resources_blocking(Arc::clone(&pool), || {
                let temp = tempfile::tempdir().unwrap();
                let source = "def _impl(ctx):\n    return {}\ndef expand_fixture(ctx):\n    return {\"targets\": []}\ncustom = target_kind(impl = _impl)\n";
                let manifest = temp.path().join("struo.star");
                std::fs::write(&manifest, "modules(paths = [\"defs.star\"])\n").unwrap();
                std::fs::write(temp.path().join("defs.star"), source).unwrap();
                let engine = if constructor_record {
                    AnalysisEngine::for_workspace(temp.path()).unwrap()
                } else {
                    let mut loading = crate::LoadingInputs::default();
                    loading.read_configuration(&manifest).unwrap();
                    AnalysisEngine::from_source(format!(
                        "{}\n{source}",
                        crate::modules::common_module_source()
                    ))
                    .unwrap()
                    .with_loading_inputs(Some(loading))
                };
                let mut target: GraphTarget = serde_json::from_value(serde_json::json!({
                    "label": {"id": "target", "package": "", "name": "target"},
                    "kind": "custom", "verbs": []
                }))
                .unwrap();
                target.deferred = Some(Arc::new(crate::deferred_graph::DeferredExpansion {
                    owner: target.label.clone(),
                    request: crate::deferred_graph::DeferredGraph {
                        key: "expansion".into(),
                        after: Vec::new(),
                        after_any: false,
                        fallback: None,
                        implementation: if constructor_record {
                            "workspace//defs.star:expand_fixture"
                        } else {
                            "expand_fixture"
                        }
                        .into(),
                        promises: BTreeMap::new(),
                        build_deps: BTreeMap::new(),
                        selectors: BTreeMap::new(),
                        args: crate::deferred_graph::DeferredArgs::default(),
                        read: BTreeMap::new(),
                        read_if_contains: BTreeMap::new(),
                        follow_directory_links: false,
                    },
                }));
                std::fs::remove_file(&manifest).unwrap();
                engine.analyze_target(&target, temp.path(), &[]).unwrap();
                assert!(engine
                    .expand_graph(temp.path(), &target, &serde_json::json!({}))
                    .unwrap()
                    .targets
                    .is_empty());
                let replacement =
                    Arc::new(struo_foundation::ResourcePool::new(pool.limits().clone()));
                let engine = engine.with_resource_pool(replacement);
                for error in [
                    engine
                        .analyze_target(&target, temp.path(), &[])
                        .unwrap_err(),
                    engine
                        .analyze_target_verb(&target, temp.path(), &[], "build")
                        .unwrap_err(),
                    engine
                        .analyze_target_verb_with_dependency_roles(
                            &target,
                            temp.path(),
                            &[],
                            &BTreeMap::new(),
                            "build",
                        )
                        .unwrap_err(),
                    engine
                        .analyze_target_verb_with_shared_dependency_roles(
                            &target,
                            temp.path(),
                            &[],
                            &BTreeMap::new(),
                            "build",
                        )
                        .unwrap_err(),
                    engine
                        .expand_graph(temp.path(), &target, &serde_json::json!({}))
                        .unwrap_err(),
                ] {
                    assert_eq!(
                        AnalysisFailure::find(&error).unwrap().diagnostic.code,
                        "loading_snapshot_changed"
                    );
                }
            });
        }
    }
}
