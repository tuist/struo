#[derive(Default)]
pub(in super::super) struct ExpansionBudget {
    full: usize,
    partial: usize,
}

impl ExpansionBudget {
    pub(super) fn partial_available(&self) -> bool {
        self.partial < 1024
    }

    pub(super) fn try_reserve(&mut self, partial: bool) -> anyhow::Result<bool> {
        if partial {
            if self.partial == 1024 {
                return Ok(false);
            }
            self.partial += 1;
        } else {
            anyhow::ensure!(
                self.full < 1024,
                "deferred graph exceeds its budget of 1024 full-snapshot expansion requests, not recursion depth"
            );
            self.full += 1;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_progress_does_not_consume_full_discovery_capacity() {
        let mut budget = ExpansionBudget::default();
        for _ in 0..1024 {
            assert!(budget.try_reserve(true).unwrap());
        }
        assert!(!budget.try_reserve(true).unwrap());
        for _ in 0..1024 {
            assert!(budget.try_reserve(false).unwrap());
        }
        assert!(!budget.try_reserve(true).unwrap());
        assert!(budget
            .try_reserve(false)
            .unwrap_err()
            .to_string()
            .contains("1024 full-snapshot"));
    }

    #[test]
    fn failed_partial_admission_does_not_change_the_budget() {
        let mut budget = ExpansionBudget::default();
        for _ in 0..1024 {
            assert!(budget.try_reserve(true).unwrap());
        }
        for _ in 0..10 {
            assert!(!budget.try_reserve(true).unwrap());
        }
        assert_eq!(budget.partial, 1024);
        assert_eq!(budget.full, 0);
        assert!(budget.try_reserve(false).unwrap());
        assert_eq!(budget.full, 1);
    }

    #[tokio::test]
    async fn exhausted_progress_waits_for_a_full_snapshot_and_survives_definition_passes() {
        use crate::commands::graph::analysis::BuildSession;
        use struo_cas::CacheProvider;
        use struo_frontend::analysis::AnalysisOptions;

        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("module.star"), r#"
def _seed(ctx):
    return {
        "targets": [{"name": "left", "kind": "record"}, {"name": "right", "kind": "record"}],
        "deferred": [
            defer_graph(key = "shared", after = ["./left", "./right"], after_any = True, implementation = "complete", promises = {"first": "product", "alias": "product"}),
            defer_graph(key = "last", after = [], implementation = "last", promises = {"second": "product"}),
        ],
    }
def _record(ctx):
    write_path(declare_output("metadata"), ctx["label"]["name"])
    return {}
def complete(ctx):
    if sorted(ctx["inputs"].keys()) != ["left", "right"]:
        fail("partial allowance was exhausted")
    return {"targets": [{"name": "first", "kind": "product"}, {"name": "alias", "kind": "product"}]}
def last(ctx):
    return {"targets": [{"name": "second", "kind": "product"}]}
record = target_kind(verbs = [verb("build", [])], impl = _record)
product = target_kind()
project = target_kind(resolver = _seed)
"#).unwrap();
        std::fs::write(
            workspace.path().join("struo.star"),
            r#"load("module.star", "project")

modules(
    paths = ["module.star"],
)

project(
    name = "root",
)
"#,
        )
        .unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
        let session = BuildSession::new_with_options(
            workspace.path(),
            &cache,
            graph.clone(),
            AnalysisOptions::default(),
            struo_core::SandboxMode::default(),
        )
        .await
        .unwrap();
        *session.expansion_budget.lock().unwrap() = ExpansionBudget {
            full: 1023,
            partial: 1024,
        };
        for name in ["first", "alias", "first"] {
            let target = graph.iter().find(|target| target.label.id == name).unwrap();
            let resolved = session.resolve_definition(target).await.unwrap();
            assert!(resolved.deferred.is_none());
        }
        let second = graph
            .iter()
            .find(|target| target.label.id == "second")
            .unwrap();
        let error = session.resolve_definition(second).await.unwrap_err();
        assert!(format!("{error:#}").contains("1024 full-snapshot"));
        let budget = session.expansion_budget.lock().unwrap();
        assert_eq!((budget.full, budget.partial), (1024, 1024));
    }
}
