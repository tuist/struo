use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use struo_core::RemoteExecution;
pub(crate) use struo_session::discovery_handoff::DiscoveryHandoff;
use struo_session::discovery_handoff::{BoundedWriter, MAX_SNAPSHOT_BYTES};

mod schedule;
pub(super) use schedule::ScheduleAdmission;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Configuration {
    pub overrides: Vec<String>,
    pub execution: Option<RemoteExecution>,
    pub path_suffix: String,
    #[serde(default)]
    pub discovery: DiscoveryHandoff,
    /// The plan's test units come from a discovery run against the current
    /// inputs, so workers don't look them up in the stored manifest, which a
    /// clean checkout lacks and an added test is missing from.
    #[serde(default)]
    pub units_discovered: bool,
}

impl Configuration {
    pub(super) fn read_path_suffix(path: &Path) -> Result<String> {
        #[derive(Deserialize)]
        struct Header {
            path_suffix: String,
        }
        let file = std::fs::File::open(path)?;
        anyhow::ensure!(
            file.metadata()?.len() <= MAX_SNAPSHOT_BYTES,
            "internal test snapshot exceeds size limit"
        );
        let header: Header = serde_json::from_reader(file.take(MAX_SNAPSHOT_BYTES + 1))
            .context("reading internal test configuration header")?;
        Ok(header.path_suffix)
    }

    pub fn read(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path)?;
        anyhow::ensure!(
            file.metadata()?.len() <= MAX_SNAPSHOT_BYTES,
            "internal test snapshot exceeds size limit"
        );
        serde_json::from_reader(file.take(MAX_SNAPSHOT_BYTES + 1))
            .context("reading internal test configuration")
    }

    pub fn snapshot(&self) -> Result<tempfile::NamedTempFile> {
        let file = tempfile::NamedTempFile::new()?;
        serde_json::to_writer(
            BoundedWriter {
                inner: file.as_file(),
                remaining: MAX_SNAPSHOT_BYTES,
            },
            self,
        )?;
        Ok(file)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    #[test]
    fn worker_headers_do_not_decode_or_reserve_the_handoff() {
        let snapshot = tempfile::NamedTempFile::new().unwrap();
        serde_json::to_writer(
            snapshot.as_file(),
            &serde_json::json!({
                "overrides": [], "execution": null, "path_suffix": "/cfg-example",
                "discovery": {"payload": "x".repeat(1024 * 1024)},
            }),
        )
        .unwrap();
        let resources = std::sync::Arc::new(struo_core::ResourcePool::new(
            struo_core::ResourceLimits::new(1, 1024),
        ));
        struo_frontend::analysis::with_analysis_resources_blocking(resources, || {
            assert_eq!(
                Configuration::read_path_suffix(snapshot.path()).unwrap(),
                "/cfg-example"
            );
            assert!(Configuration::read(snapshot.path()).is_err());
        });
    }

    #[test]
    fn large_workspace_discovery_reaches_a_worker_with_modest_memory() {
        let resources = std::sync::Arc::new(struo_core::ResourcePool::new(
            struo_core::ResourceLimits::new(1, 256 << 20),
        ));
        struo_frontend::analysis::with_analysis_resources_blocking(resources, || {
            let graph = "x".repeat(20 << 20);
            let snapshot = Configuration {
                discovery: DiscoveryHandoff::capture_with(|writer| {
                    Ok(serde_json::to_writer(writer, &graph)?)
                })
                .unwrap(),
                ..Default::default()
            }
            .snapshot()
            .unwrap();
            let worker = Configuration::read(snapshot.path()).unwrap();
            let received = serde_json::to_vec(&worker.discovery).unwrap();
            assert_eq!(received.len(), graph.len() + 2);
        });
    }

    #[test]
    fn snapshot_and_handoff_writes_are_bounded() {
        let mut bytes = Vec::new();
        let mut writer = BoundedWriter {
            inner: &mut bytes,
            remaining: 3,
        };
        writer.write_all(b"abc").unwrap();
        assert!(writer.write_all(b"d").is_err());
        assert_eq!(bytes, b"abc");
        let snapshot = tempfile::NamedTempFile::new().unwrap();
        snapshot.as_file().set_len(MAX_SNAPSHOT_BYTES + 1).unwrap();
        assert!(Configuration::read(snapshot.path()).is_err());
    }

    #[test]
    fn snapshot_preserves_resolved_execution_and_configuration_identity() {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("struo.star"), "").unwrap();
        let overrides = vec!["os=linux".into(), "token=release".into()];
        let mut execution = RemoteExecution::provider("workers");
        execution.executor = Some("docker".into());
        execution.environment = Some(format!("sha256:{}", "a".repeat(64)));
        execution
            .properties
            .insert("version".into(), serde_json::json!(2));
        let parent =
            crate::commands::graph::resolve_invocation_configuration(workspace.path(), &overrides)
                .unwrap()
                .with_execution(execution.clone())
                .unwrap();
        let configuration = Configuration {
            overrides,
            execution: Some(execution),
            path_suffix: parent.path_suffix.clone(),
            ..Default::default()
        };
        let snapshot = configuration.snapshot().unwrap();
        let child = Configuration::read(snapshot.path()).unwrap();
        assert_eq!(child.overrides, configuration.overrides);
        assert_eq!(child.execution, configuration.execution);
        let resolved = crate::commands::graph::resolve_invocation_configuration(
            workspace.path(),
            &child.overrides,
        )
        .unwrap()
        .with_execution(child.execution.unwrap())
        .unwrap();
        assert_eq!(resolved.digest, parent.digest);
        assert_eq!(resolved.path_suffix, child.path_suffix);
        assert_eq!(resolved.path_suffix, parent.path_suffix);
    }
}
