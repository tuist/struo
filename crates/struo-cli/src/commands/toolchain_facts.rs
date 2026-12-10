//! `struo query toolchain-facts`, `struo query check-toolchain-facts`,
//! `struo edit refresh-toolchain-facts` and `struo edit toolchain`, shared by
//! the CLI and the matching MCP tools.
//!
//! Nothing here knows what a toolchain family means. Families own their
//! `select` fields, components and record schema; these commands only handle
//! `[toolchains.<name>]` entries and the records they reference.

use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use struo_frontend::{
    FamilyRefresh, InstallationProbe, ProducerRunner, ToolchainEdit, ToolchainInstance,
};

use sources::{Opened, Source};

mod actions;
mod commit;
mod executor;
mod sources;
#[cfg(test)]
mod tests;

/// One instance's outcome, in the shared diagnostic shape.
#[derive(Debug, Serialize)]
struct InstanceResult {
    instance: String,
    /// `committed`, `unchanged` or `failed`.
    outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    repairs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    digest: Option<String>,
    /// The two sources a verification compared, for a reviewer.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sources: Vec<SourceReport>,
}

/// What one source of a verification is and the record digest it produced.
#[derive(Debug, Clone, Serialize)]
struct SourceReport {
    place: String,
    identity: String,
    digest: String,
}

impl InstanceResult {
    fn succeeded(instance: &str, outcome: &'static str, digest: String) -> Self {
        Self {
            instance: instance.to_string(),
            outcome,
            code: None,
            message: None,
            repairs: Vec::new(),
            digest: Some(digest),
            sources: Vec::new(),
        }
    }

    fn failed(instance: &str, code: &str, message: String, repairs: Vec<String>) -> Self {
        Self {
            instance: instance.to_string(),
            outcome: "failed",
            code: Some(code.to_string()),
            message: Some(message),
            repairs,
            digest: None,
            sources: Vec::new(),
        }
    }
}

/// Options for `struo edit refresh-toolchain-facts`.
#[derive(Debug, Default, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct RefreshOptions {
    #[serde(default)]
    pub instances: Vec<String>,
    /// Infrastructures whose workers measure the installation: one, or two
    /// with `verify`. Empty means this host.
    #[serde(default)]
    pub executors: Vec<String>,
    /// Measure and produce on two sources with different image identities,
    /// bypassing caches, and commit only when their records agree.
    #[serde(default)]
    pub verify: bool,
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub add_set: bool,
    #[serde(default)]
    pub prune_sets: bool,
}

/// The facts a producer measured for one instance, before commit fills in the
/// fields that come from the instance itself.
#[derive(Clone)]
pub(crate) struct Produced {
    /// Producer fields such as `schema`, `variants` and `depends_on`.
    pub record: serde_json::Map<String, Value>,
    /// Sidecar contents by name.
    pub sidecars: Vec<(String, Value)>,
}

/// Print `value` and exit non-zero when it reports a failure.
pub(crate) async fn write(
    output: crate::cli::Output,
    value: &Value,
) -> Result<std::process::ExitCode> {
    crate::commands::query::write_body(output, || render_human(value), value).await?;
    Ok(
        if value.get("ok").and_then(Value::as_bool).unwrap_or(true) {
            std::process::ExitCode::SUCCESS
        } else {
            std::process::ExitCode::FAILURE
        },
    )
}

/// Build an edit from `struo edit toolchain` flags. Lists left empty keep
/// their current value.
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
pub(crate) fn cli_edit(
    instance: String,
    family: Option<String>,
    select: &[String],
    platforms: Vec<String>,
    components: Vec<String>,
    clear_components: bool,
    facts: Option<String>,
    default: bool,
    no_default: bool,
    remove: bool,
) -> Result<ToolchainEdit> {
    let select = if select.is_empty() {
        None
    } else {
        Some(
            select
                .iter()
                .map(|pair| {
                    let (key, value) = pair.split_once('=').ok_or_else(|| {
                        anyhow::anyhow!("--select expects KEY=VALUE, got `{pair}`")
                    })?;
                    Ok((key.to_string(), Value::String(value.to_string())))
                })
                .collect::<Result<_>>()?,
        )
    };
    Ok(ToolchainEdit {
        instance,
        remove,
        family,
        select,
        platforms: (!platforms.is_empty()).then_some(platforms),
        components: (!components.is_empty()).then_some(components),
        clear_components,
        facts,
        default: if default {
            Some(true)
        } else if no_default {
            Some(false)
        } else {
            None
        },
    })
}

/// `struo query toolchain-facts`: the state of each instance's committed facts.
pub(crate) fn status_value(workspace: &Path, instance: Option<&str>) -> Result<Value> {
    let instances = struo_frontend::toolchain_facts_status(workspace, instance)?;
    let ok = instances.iter().all(|status| status.state == "valid");
    Ok(json!({
        "schema": "struo.toolchain_facts.v1",
        "ok": ok,
        "instances": instances,
    }))
}

/// `struo edit toolchain`: add, change or remove one `[toolchains.<name>]`.
pub(crate) fn edit_value(workspace: &Path, edit: &ToolchainEdit) -> Result<Value> {
    let path = workspace.join(struo_frontend::TOML_BUILD_FILE_NAME);
    let existing = match std::fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).with_context(|| format!("reading `{}`", path.display())),
    };
    Ok(
        match struo_frontend::apply_toolchain_edit(&existing, edit) {
            Ok(updated) => {
                let changed = updated != existing;
                if changed {
                    commit::write_atomically(&path, updated.as_bytes())?;
                }
                json!({"ok": true, "applied": true, "changed": changed, "path": path})
            }
            Err(diagnostics) => json!({"ok": false, "applied": false, "diagnostics": diagnostics}),
        },
    )
}

/// `struo query check-toolchain-facts`: measure each installation again on
/// two sources, bypassing caches, and compare the record they agree on with
/// the committed one, writing nothing. `executors` names up to two
/// infrastructures; this host is the second source when fewer are named.
pub(crate) fn check_value(
    workspace: &Path,
    instance: Option<&str>,
    executors: &[String],
) -> Result<Value> {
    let selected = selected_instances(
        workspace,
        &instance.into_iter().map(str::to_string).collect::<Vec<_>>(),
    )?;
    anyhow::ensure!(
        executors.len() <= 2,
        "check-toolchain-facts compares two sources; name at most two --executor infrastructures"
    );
    let opened = match Opened::open(workspace, executors, executors.len() < 2, true) {
        Ok(opened) => opened,
        Err(error) => return Ok(unopened(&selected, &error)),
    };
    let value = check_with(workspace, &selected, &opened.sources());
    opened.close();
    value
}

fn check_with(
    workspace: &Path,
    selected: &[ToolchainInstance],
    sources: &[Source<'_>],
) -> Result<Value> {
    let session = commit::RefreshSession::start(workspace)?;
    let outcomes: Vec<InstanceResult> = selected
        .iter()
        .map(|instance| {
            let verified = match verify(workspace, instance, sources, &session) {
                Ok(verified) => verified,
                Err(outcome) => return *outcome,
            };
            let committed = std::fs::read(workspace.join(&instance.facts))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|record| record.get("digest").and_then(Value::as_str).map(str::to_string));
            let mut outcome = if committed.as_deref() == Some(verified.digest.as_str()) {
                InstanceResult::succeeded(&instance.name, "unchanged", verified.digest)
            } else {
                let mut failed = InstanceResult::failed(
                    &instance.name,
                    "toolchain_facts_stale",
                    format!(
                        "`{}` does not match the measured toolchain: it has {}, and both sources produce {}",
                        instance.facts,
                        committed.as_deref().unwrap_or("no record"),
                        verified.digest
                    ),
                    vec![format!("struo edit refresh-toolchain-facts {}", instance.name)],
                );
                failed.digest = Some(verified.digest);
                failed
            };
            outcome.sources = verified.sources;
            outcome
        })
        .collect();
    let ok = outcomes.iter().all(|outcome| outcome.outcome != "failed");
    Ok(json!({"ok": ok, "instances": outcomes}))
}

/// `struo edit refresh-toolchain-facts`: produce and commit each instance's
/// record independently, reporting each outcome.
pub(crate) fn refresh_value(workspace: &Path, options: &RefreshOptions) -> Result<Value> {
    let selected = selected_instances(workspace, &options.instances)?;
    let limit = if options.verify { 2 } else { 1 };
    anyhow::ensure!(
        options.executors.len() <= limit,
        "refresh-toolchain-facts measures on one --executor, or two with --verify; {} were named",
        options.executors.len()
    );
    tracing::debug!(
        force = options.force,
        add_set = options.add_set,
        prune_sets = options.prune_sets,
        verify = options.verify,
        executors = ?options.executors,
        "refreshing toolchain facts"
    );
    let with_host = options.executors.len() < limit;
    let opened = match Opened::open(workspace, &options.executors, with_host, options.verify) {
        Ok(opened) => opened,
        Err(error) => return Ok(unopened(&selected, &error)),
    };
    let value = refresh_with(workspace, &selected, &opened.sources(), options.verify);
    opened.close();
    value
}

fn refresh_with(
    workspace: &Path,
    selected: &[ToolchainInstance],
    sources: &[Source<'_>],
    verify_sources: bool,
) -> Result<Value> {
    let session = commit::RefreshSession::start(workspace)?;
    let mut outcomes = Vec::with_capacity(selected.len());
    for instance in selected {
        let measured = if verify_sources {
            verify(workspace, instance, sources, &session)
                .map(|verified| (verified.produced, verified.sources))
        } else {
            produce(workspace, instance, sources[0].probe, sources[0].runner)
                .map(|produced| (produced, Vec::new()))
        };
        let outcome = match session.preflight(instance) {
            Err(failure) => failure.into_outcome(&instance.name),
            Ok(start) => match measured {
                Err(outcome) => *outcome,
                Ok((produced, reports)) => {
                    let mut outcome = match session.commit(instance, &start, produced) {
                        Ok(commit::Committed { digest, changed }) => InstanceResult::succeeded(
                            &instance.name,
                            if changed { "committed" } else { "unchanged" },
                            digest,
                        ),
                        Err(failure) => failure.into_outcome(&instance.name),
                    };
                    outcome.sources = reports;
                    outcome
                }
            },
        };
        tracing::info!(
            instance = %instance.name,
            family = %instance.family,
            outcome = outcome.outcome,
            code = outcome.code.as_deref().unwrap_or(""),
            "toolchain facts refresh"
        );
        outcomes.push(outcome);
    }
    let ok = outcomes.iter().all(|outcome| outcome.outcome != "failed");
    Ok(json!({"ok": ok, "instances": outcomes}))
}

/// Every selected instance fails the same way when an executor could not
/// be opened.
fn unopened(selected: &[ToolchainInstance], error: &anyhow::Error) -> Value {
    let outcomes: Vec<_> = selected
        .iter()
        .map(|instance| {
            InstanceResult::failed(
                &instance.name,
                "toolchain_guard_unavailable",
                format!("{error:#}"),
                vec![format!(
                    "name only infrastructures whose executors Struo supervises in --executor, or run without --executor on a host that has `{}`",
                    instance.name
                )],
            )
        })
        .collect();
    json!({"ok": false, "instances": outcomes})
}

/// A record two independent sources agree on.
struct Verified {
    produced: Produced,
    digest: String,
    sources: Vec<SourceReport>,
}

/// Measure and produce `instance` on the first eligible source and on the
/// first one after it with a different image identity, at the same time,
/// and fail unless their records have the same digest.
fn verify(
    workspace: &Path,
    instance: &ToolchainInstance,
    sources: &[Source<'_>],
    session: &commit::RefreshSession,
) -> std::result::Result<Verified, Box<InstanceResult>> {
    let eligible: Vec<&Source<'_>> = sources
        .iter()
        .filter(|source| {
            source
                .probe
                .platform()
                .is_some_and(|platform| instance.platforms == [platform])
        })
        .collect();
    let pair = eligible.first().and_then(|first| {
        eligible
            .iter()
            .find(|other| other.identity != first.identity)
            .map(|second| (*first, *second))
    });
    let Some((first, second)) = pair else {
        let seen: Vec<_> = sources
            .iter()
            .map(|source| {
                format!(
                    "{} on `{}`, {}",
                    source.probe.place(),
                    source.probe.platform().unwrap_or("unknown"),
                    source.identity
                )
            })
            .collect();
        return Err(Box::new(InstanceResult::failed(
            &instance.name,
            "toolchain_facts_unverifiable",
            format!(
                "verifying `{}` needs two sources on [{}] with different image identities, and only these were available: {}",
                instance.name,
                instance.platforms.join(", "),
                seen.join("; ")
            ),
            vec![format!(
                "pass --executor naming an infrastructure whose workers run [{}] on another image, or run on a host with the toolchain",
                instance.platforms.join(", ")
            )],
        )));
    };
    let (first_produced, second_produced) = std::thread::scope(|scope| {
        let second = scope.spawn(|| produce(workspace, instance, second.probe, second.runner));
        let first = produce(workspace, instance, first.probe, first.runner);
        (
            first,
            second
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        )
    });
    let (first_produced, second_produced) = (first_produced?, second_produced?);
    let digest = |produced: &Produced| {
        session
            .digest(instance, produced.clone())
            .map_err(|failure| Box::new(failure.into_outcome(&instance.name)))
    };
    let (first_digest, second_digest) = (digest(&first_produced)?, digest(&second_produced)?);
    tracing::info!(
        instance = %instance.name,
        first = %first.identity,
        first_digest = %first_digest,
        second = %second.identity,
        second_digest = %second_digest,
        "verified toolchain facts on two sources"
    );
    let report = |source: &Source<'_>, digest: &str| SourceReport {
        place: source.probe.place(),
        identity: source.identity.clone(),
        digest: digest.to_string(),
    };
    let reports = vec![report(first, &first_digest), report(second, &second_digest)];
    if first_digest != second_digest {
        let mut failed = InstanceResult::failed(
            &instance.name,
            "toolchain_facts_disagree",
            format!(
                "{} produces {first_digest} and {} produces {second_digest} for `{}`; the installations differ in something the evidence does not cover, or the family's producer is not deterministic",
                first.probe.place(),
                second.probe.place(),
                instance.name
            ),
            vec![
                "compare the two records' fields and add what differs to the family's evidence, or make its producer deterministic".into(),
            ],
        );
        failed.sources = reports;
        return Err(Box::new(failed));
    }
    Ok(Verified {
        produced: first_produced,
        digest: first_digest,
        sources: reports,
    })
}

/// Measure the installations `probe` sees, run the family's producer
/// actions with `runner`, and evaluate its producer over the installation
/// it accepts.
fn produce(
    workspace: &Path,
    instance: &ToolchainInstance,
    probe: &dyn InstallationProbe,
    runner: &dyn ProducerRunner,
) -> std::result::Result<Produced, Box<InstanceResult>> {
    let fail = |code: &str, message: String, repairs: Vec<String>| {
        Box::new(InstanceResult::failed(
            &instance.name,
            code,
            message,
            repairs,
        ))
    };
    let family = |failure: struo_frontend::FamilyFailure| {
        fail(failure.code, failure.message, failure.repairs)
    };
    tracing::debug!(instance = %instance.name, place = %probe.place(), "measuring toolchain installations");
    let produced = FamilyRefresh::load(workspace, instance)
        .and_then(|refresh| refresh.produce(probe, runner))
        .map_err(family)?;
    Ok(Produced {
        record: produced.record,
        sidecars: produced.sidecars,
    })
}

fn selected_instances(workspace: &Path, names: &[String]) -> Result<Vec<ToolchainInstance>> {
    let path = workspace.join(struo_frontend::TOML_BUILD_FILE_NAME);
    let source = match std::fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).with_context(|| format!("reading `{}`", path.display())),
    };
    let instances =
        struo_frontend::load_toolchains_toml_str(struo_frontend::TOML_BUILD_FILE_NAME, &source)?;
    if names.is_empty() {
        anyhow::ensure!(
            !instances.is_empty(),
            "the root struo.toml declares no [toolchains.<name>] instances; add one with `struo edit toolchain <name> --family <family> --facts <path>`"
        );
        return Ok(instances);
    }
    names
        .iter()
        .map(|name| {
            instances
                .iter()
                .find(|instance| &instance.name == name)
                .cloned()
                .ok_or_else(|| {
                    let known: Vec<_> = instances.iter().map(|i| i.name.as_str()).collect();
                    anyhow::anyhow!(
                        "no [toolchains.{name}] in the root struo.toml; declared instances: {}",
                        if known.is_empty() {
                            "none".to_string()
                        } else {
                            known.join(", ")
                        }
                    )
                })
        })
        .collect()
}

pub(crate) fn render_human(value: &Value) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    if let Some(path) = value.get("path").and_then(Value::as_str) {
        let changed = value.get("changed").and_then(Value::as_bool) == Some(true);
        let _ = writeln!(
            out,
            "{}: {path}",
            if changed { "updated" } else { "unchanged" }
        );
    }
    for diagnostic in value
        .get("diagnostics")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let _ = writeln!(
            out,
            "{}: {}",
            diagnostic["code"].as_str().unwrap_or(""),
            diagnostic["message"].as_str().unwrap_or("")
        );
    }
    for entry in value
        .get("instances")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = entry
            .get("instance")
            .and_then(|i| i.get("name").or(Some(i)))
            .and_then(Value::as_str)
            .unwrap_or("");
        let state = entry
            .get("state")
            .or_else(|| entry.get("outcome"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let _ = writeln!(out, "{name}: {state}");
        if let Some(message) = entry.get("message").and_then(Value::as_str) {
            let _ = writeln!(out, "  {message}");
        }
        for repair in entry
            .get("repairs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let _ = writeln!(out, "  - {}", repair.as_str().unwrap_or(""));
        }
    }
    out
}
