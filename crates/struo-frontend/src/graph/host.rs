//! Tools that run during the build, such as a `genrule`'s `tools`, are built
//! for the machine running Struo rather than for the configured platform, as
//! Bazel builds them in its exec configuration.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use super::{
    graph_target_from_owned_schema, BuildConfiguration, GraphTarget, TargetKindSchema, TargetLabel,
};
use crate::error::Result;
use crate::target::Target;
use crate::{target_references, LoadingInputs};

// The workspace scanner skips `.struo`, so no declared target can take an id
// under it. A host variant keeps its declared package and name for
// visibility and providers, and gets its own output directory.
const HOST_PREFIX: &str = ".struo/host/";

impl TargetLabel {
    pub(crate) fn is_host_variant(&self) -> bool {
        self.id.starts_with(HOST_PREFIX) && !self.package.starts_with(HOST_PREFIX)
    }

    pub(crate) fn declared_id(&self) -> &str {
        if self.is_host_variant() {
            &self.id[HOST_PREFIX.len()..]
        } else {
            &self.id
        }
    }
}

/// Adds a host variant of every target a host role reaches and points those
/// roles at it. A tool whose dependencies a resolver generated, or that does
/// not load for the host, stays in the target configuration.
pub(super) fn configure_tools(
    root: &Path,
    graph: &mut Vec<GraphTarget>,
    schemas: &[TargetKindSchema],
    configuration: &BuildConfiguration,
    loading: &mut Option<LoadingInputs>,
) -> Result<()> {
    let host = configuration.for_host();
    if host == *configuration {
        return Ok(());
    }
    let kinds = schemas
        .iter()
        .map(|schema| (schema.kind.as_str(), schema))
        .collect::<HashMap<_, _>>();
    let host_roles = |target: &GraphTarget| {
        kinds
            .get(target.kind.as_str())
            .into_iter()
            .flat_map(|kind| kind.deps.iter().filter(|role| role.host))
            .map(|role| role.name.clone())
            .collect::<Vec<_>>()
    };
    let roots = graph
        .iter()
        .flat_map(|target| {
            host_roles(target)
                .into_iter()
                .filter_map(|role| role_edges(target, &role).cloned())
                .flatten()
                .collect::<Vec<_>>()
        })
        .collect::<BTreeSet<_>>();
    if roots.is_empty() {
        return Ok(());
    }
    let loading = loading.get_or_insert_default();
    let ids = graph
        .iter()
        .map(|target| target.label.id.clone())
        .collect::<HashSet<_>>();
    let mut loader = HostLoader {
        root,
        host: &host,
        kinds: &kinds,
        ids: &ids,
        manifests: None,
        packages: HashMap::new(),
        loaded: BTreeMap::new(),
    };
    let mut hosted = BTreeSet::new();
    let mut closure = BTreeSet::new();
    for tool in roots {
        if let Some(reached) = loader.closure(&tool, loading)? {
            hosted.insert(tool);
            closure.extend(reached);
        }
    }
    if hosted.is_empty() {
        return Ok(());
    }
    for target in graph.iter_mut() {
        for role in host_roles(target) {
            let edges = if role == "deps" {
                Some(&mut target.deps)
            } else {
                target.dependency_edges.get_mut(&role)
            };
            for id in edges.into_iter().flatten() {
                if hosted.contains(id) {
                    id.insert_str(0, HOST_PREFIX);
                }
            }
        }
    }
    let mut targets = closure
        .iter()
        .filter_map(|id| loader.loaded.remove(id).flatten())
        .collect::<Vec<_>>();
    target_references::finish_linking(&mut targets, &kinds)?;
    for target in targets {
        let mut variant = graph_target_from_owned_schema(target, schemas);
        variant.label.id.insert_str(0, HOST_PREFIX);
        for id in variant
            .deps
            .iter_mut()
            .chain(variant.dependency_edges.values_mut().flatten())
        {
            id.insert_str(0, HOST_PREFIX);
        }
        graph.push(variant);
    }
    Ok(())
}

fn role_edges<'a>(target: &'a GraphTarget, role: &str) -> Option<&'a Vec<String>> {
    if role == "deps" {
        Some(&target.deps)
    } else {
        target.dependency_edges.get(role)
    }
}

struct HostLoader<'a> {
    root: &'a Path,
    host: &'a BuildConfiguration,
    kinds: &'a HashMap<&'a str, &'a TargetKindSchema>,
    ids: &'a HashSet<String>,
    manifests: Option<crate::starlark_manifest::Manifests>,
    packages: HashMap<String, BTreeMap<String, Result<Target>>>,
    /// Each target loaded for the host, or `None` when it cannot be.
    loaded: BTreeMap<String, Option<Target>>,
}

impl HostLoader<'_> {
    /// Every target `tool` reaches in the host configuration, or `None` when
    /// one of them cannot be configured for the host.
    fn closure(
        &mut self,
        tool: &str,
        loading: &mut LoadingInputs,
    ) -> Result<Option<BTreeSet<String>>> {
        let mut reached = BTreeSet::new();
        let mut pending = vec![tool.to_owned()];
        while let Some(id) = pending.pop() {
            if !reached.insert(id.clone()) {
                continue;
            }
            if !self.loaded.contains_key(&id) {
                let target = self.load(&id, loading)?;
                self.loaded.insert(id.clone(), target);
            }
            let Some(target) = &self.loaded[&id] else {
                return Ok(None);
            };
            pending.extend(
                target
                    .deps
                    .iter()
                    .chain(target.dependency_edges.values().flatten())
                    .cloned(),
            );
        }
        Ok(Some(reached))
    }

    fn load(&mut self, id: &str, loading: &mut LoadingInputs) -> Result<Option<Target>> {
        if !self.ids.contains(id) {
            return Ok(None);
        }
        let (package, name) = id.rsplit_once('/').unwrap_or(("", id));
        if !self.packages.contains_key(package) {
            if self.manifests.is_none() {
                self.manifests = Some(
                    crate::starlark_manifest::read_manifests(self.root, loading)?
                        .unwrap_or_default(),
                );
            }
            let source = self
                .manifests
                .as_ref()
                .and_then(|manifests| manifests.get(package))
                .map_or("", String::as_str);
            let definitions = crate::manifest::host_targets(package, source, self.host)?;
            self.packages.insert(package.to_owned(), definitions);
        }
        let Some(Ok(mut target)) = self
            .packages
            .get_mut(package)
            .and_then(|definitions| definitions.remove(name))
        else {
            return Ok(None);
        };
        let Some(schema) = self.kinds.get(target.kind.as_str()) else {
            return Ok(None);
        };
        if schema.expands_graph() {
            return Ok(None);
        }
        target_references::link_sources(self.root, &mut target, self.ids, loading)?;
        target_references::link_attribute_roles(&mut target, schema);
        Ok(Some(target))
    }
}

#[cfg(test)]
mod tests {
    use crate::load_graph_workspace_with_configuration;
    use crate::manifest::{load_workspace_configuration, ConfigurationOverrides};

    #[test]
    fn tools_build_for_the_host_unless_they_cannot() {
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(
            tmp.path().join("struo.star"),
            r#"platform(
    name = "cross",
    tokens = ["cross"],
)
"#,
        )
        .unwrap();
        std::fs::create_dir_all(tmp.path().join("app")).unwrap();
        for file in ["host.txt", "target.txt", "dep.txt"] {
            std::fs::write(tmp.path().join("app").join(file), "").unwrap();
        }
        let genrule = |name: &str, attrs: &str| {
            format!("[[target]]\nname = \"{name}\"\nkind = \"genrule\"\n{attrs}\n[target.attrs]\nouts = [\"{name}.out\"]\ncmd = \"touch $@\"\n\n")
        };
        let manifest = [
            genrule("dep", "srcs = [\"dep.txt\"]"),
            genrule(
                "tool",
                "srcs = { select = { cross = [\"target.txt\", \"./dep\"], default = [\"host.txt\", \"./dep\"] } }",
            ),
            // No branch matches the host, so this tool keeps the target configuration.
            genrule("cross_only", "srcs = { select = { cross = [\"target.txt\"] } }"),
            "[[target]]\nname = \"report\"\nkind = \"genrule\"\n[target.attrs]\nouts = [\"report.txt\"]\ncmd = \"touch $@\"\ntools = [\"./tool\", \"./cross_only\"]\n".to_owned(),
        ]
        .concat();
        let root = std::fs::read_to_string(tmp.path().join("struo.star")).unwrap();
        crate::starlark_manifest::write_declaring(tmp.path(), "app", &manifest);
        let app = std::fs::read_to_string(tmp.path().join("struo.star")).unwrap();
        std::fs::write(tmp.path().join("struo.star"), format!("{root}\n{app}")).unwrap();
        let configuration = load_workspace_configuration(tmp.path())
            .unwrap()
            .merged_with(&ConfigurationOverrides {
                platform: Some("cross".to_owned()),
                tokens: vec!["loud".to_owned()],
                ..ConfigurationOverrides::default()
            })
            .unwrap();
        let graph = load_graph_workspace_with_configuration(tmp.path(), &configuration).unwrap();
        let target = |id: &str| {
            graph
                .iter()
                .find(|target| target.label.id == id)
                .unwrap_or_else(|| panic!("no `{id}` in the graph"))
        };
        assert_eq!(
            target("app/report").dependency_edges["tools"],
            [".struo/host/app/tool", "app/cross_only"]
        );
        assert_eq!(target("app/tool").srcs, ["target.txt"]);
        let host_tool = target(".struo/host/app/tool");
        assert_eq!(host_tool.srcs, ["host.txt"]);
        assert_eq!(host_tool.label.declared_id(), "app/tool");
        assert_eq!(host_tool.dependency_edges["srcs"], [".struo/host/app/dep"]);
        target(".struo/host/app/dep");
        assert!(!graph
            .iter()
            .any(|target| target.label.id == ".struo/host/app/cross_only"));

        // The platform's tokens stay with the target; a `--config token=`
        // value reaches tools, as `--define` does in Bazel.
        let host = configuration.for_host();
        assert!(!host.tokens.iter().any(|token| token == "cross"));
        assert!(host.tokens.iter().any(|token| token == "loud"));
    }
}
