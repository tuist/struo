use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

use anyhow::{ensure, Context, Result};
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use struo_core::{ResourceLimits, ResourcePool, ResourceRequest};

use crate::commands::test_coverage::ImpactRuns;

pub(super) const MAX_ARTIFACT_BYTES: u64 = 96_000_000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Artifact {
    schema: String,
    #[serde(rename = "shardPlanID")]
    shard_plan_id: String,
    portable_plan: String,
    /// The impact run of each planned target selection decided, by target,
    /// which the shard that runs it reports it under. Absent without any.
    #[serde(default)]
    impact_runs: ImpactRuns,
}

pub(super) fn write(path: &Path, id: &str, bytes: &[u8], impact_runs: &ImpactRuns) -> Result<()> {
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    write!(
        file,
        "{{\"schema\":\"tuist.struo_shard_plan.v1\",\"shardPlanID\":{},\"portablePlan\":\"",
        serde_json::to_string(id)?
    )?;
    let mut encoder = base64::write::EncoderWriter::new(&mut file, &STANDARD);
    encoder.write_all(bytes)?;
    encoder.finish()?;
    drop(encoder);
    file.write_all(b"\"")?;
    if !impact_runs.is_empty() {
        write!(
            file,
            ",\"impactRuns\":{}",
            serde_json::to_string(impact_runs)?
        )?;
    }
    file.write_all(b"}")?;
    file.flush()?;
    ensure!(
        std::fs::metadata(path)?.len() <= MAX_ARTIFACT_BYTES,
        "portable plan exceeds hosted artifact limit"
    );
    Ok(())
}

pub(super) async fn unpack(
    path: &Path,
    id: &str,
    destination: &Path,
    limits: ResourceLimits,
) -> Result<ImpactRuns> {
    let size = std::fs::metadata(path)?.len();
    ensure!(
        size <= MAX_ARTIFACT_BYTES,
        "hosted artifact exceeds size limit"
    );
    let pool = Arc::new(ResourcePool::new(limits));
    let _permit = pool
        .acquire_required(ResourceRequest::new(1, size.saturating_mul(4)))
        .await?;
    let artifact: Artifact =
        serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?))
            .context("reading hosted portable plan artifact")?;
    ensure!(
        artifact.schema == "tuist.struo_shard_plan.v1"
            && uuid::Uuid::parse_str(&artifact.shard_plan_id)? == uuid::Uuid::parse_str(id)?,
        "unsupported hosted artifact or mismatched plan UUID"
    );
    let decoder = base64::read::DecoderReader::new(artifact.portable_plan.as_bytes(), &STANDARD);
    let mut bounded = decoder.take(MAX_ARTIFACT_BYTES);
    let mut output = std::fs::File::create(destination)?;
    std::io::copy(&mut bounded, &mut output).context("decoding exact portable plan bytes")?;
    Ok(artifact.impact_runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shards_unpack_the_plan_and_the_decisions_the_plan_job_wrote() {
        let directory = tempfile::tempdir().unwrap();
        let id = "01a29000-0000-7000-8000-000000000000";
        let runs: ImpactRuns = serde_json::from_value(serde_json::json!(
            {"t": {"id": "r", "scope": "s", "record_evidence": true}}
        ))
        .unwrap();
        let unpack = |runs: ImpactRuns| {
            let directory = directory.path().to_owned();
            async move {
                let (artifact, plan) = (directory.join("a.json"), directory.join("p.json"));
                write(&artifact, id, b"{\"plan\":1}", &runs).unwrap();
                let unpacked = unpack(&artifact, id, &plan, ResourceLimits::new(1, 64 << 20))
                    .await
                    .unwrap();
                (unpacked, std::fs::read(&plan).unwrap())
            }
        };
        assert_eq!(unpack(runs.clone()).await, (runs, b"{\"plan\":1}".to_vec()));
        let (without, plan) = unpack(ImpactRuns::new()).await;
        assert!(without.is_empty());
        assert_eq!(plan, b"{\"plan\":1}");
        let bytes = std::fs::read(directory.path().join("a.json")).unwrap();
        assert!(!String::from_utf8(bytes).unwrap().contains("impactRuns"));
    }
}
