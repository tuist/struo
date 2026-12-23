//! `toolchain_facts`: read the committed facts record of a root
//! `toolchain(...)` instance during analysis.
//!
//! Graph loading only reads committed files here. It never runs the
//! toolchain, so a client that cannot run it loads the same graph as one that
//! can. Every file read becomes an observation, so replay revalidates it.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use serde_json::{Map, Value as JsonValue};
use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::Value;

use super::observation::observe_host_path;
use super::{read_bounded_host_file, sha256_hex};
use crate::analysis::store::{analysis_active, observe, with_store, Observation};
use crate::analysis::values::{json_to_value, unpack_string_list};
use crate::toolchain_record::{read_instances, read_record, read_sidecars, stale_error};

#[starlark_module]
pub(super) fn toolchain_facts_globals(builder: &mut GlobalsBuilder) {
    /// Return the committed facts record for the target's `family` instance,
    /// or `None` when the root manifest declares no instance of the family.
    ///
    /// `schema` is the record schema the calling family writes, and `reads`
    /// lists older schemas it still accepts. Sidecars listed by the record are
    /// read and verified eagerly and returned under `sidecars`, by name.
    fn toolchain_facts<'v>(
        family: &str,
        #[starlark(require = named)] schema: &str,
        #[starlark(require = named)] reads: Option<Value<'v>>,
        #[starlark(require = named)] instance: Option<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        if !analysis_active() {
            return Ok(Value::new_none());
        }
        let reads = reads
            .map(|value| unpack_string_list(value, "reads"))
            .transpose()?
            .unwrap_or_default();
        let root = with_store(|store| {
            store
                .map(|store| store.workspace_root.clone())
                .ok_or_else(|| anyhow!("toolchain_facts called outside analysis"))
        })?;
        Ok(match load(&root, family, schema, &reads, instance)? {
            Some(record) => json_to_value(eval.heap(), &record),
            None => Value::new_none(),
        })
    }
}

fn load(
    root: &Path,
    family: &str,
    schema: &str,
    reads: &[String],
    requested: Option<&str>,
) -> Result<Option<JsonValue>> {
    let mut read = read_observed;
    let Some(instances) = read_instances(root, &mut read)? else {
        if requested.is_some() {
            bail!("toolchain_facts_unselected: the target names toolchain `{}`, but the workspace has no struo.star", requested.unwrap_or_default());
        }
        return Ok(None);
    };
    let Some(instance) = crate::select_instance(&instances, family, requested)
        .map_err(|message| anyhow!("toolchain_facts_unselected: {message}"))?
    else {
        return Ok(None);
    };
    let (facts_path, mut record) = read_record(root, instance, &mut read)?;
    let stale = stale_error(instance);
    let record_schema = record.get("schema").cloned().unwrap_or(JsonValue::Null);
    let schema_ok = record_schema
        .as_str()
        .is_some_and(|value| value == schema || reads.iter().any(|read| read == value));
    if !schema_ok {
        return Err(stale(format!(
            "has schema {record_schema}; this Struo expects `{schema}`"
        )));
    }
    if record_schema.as_str() != Some(schema) && analysis_active() {
        eprintln!(
            "warning: `{}` uses older schema {record_schema}; run `{}` to update it",
            instance.facts,
            crate::toolchain_record::refresh_command(&instance.name)
        );
    }
    let listed = record.get("sidecars").cloned().unwrap_or(JsonValue::Null);
    let sidecars =
        read_sidecars(&facts_path, &listed, &mut read).map_err(|error| stale(error.to_string()))?;
    record.insert("sidecars".into(), JsonValue::Object(sidecars));
    record.insert("instance".into(), JsonValue::String(instance.name.clone()));
    record.remove("digest");
    Ok(Some(JsonValue::Object(record)))
}

/// The record of the instance named `name`, checked against its instance
/// but not against a family schema, for globals that only need its roots,
/// evidence and environment.
pub(crate) fn instance_record(root: &Path, name: &str) -> Result<Map<String, JsonValue>> {
    let mut read = read_observed;
    let instances = read_instances(root, &mut read)?.unwrap_or_default();
    let instance = instances
        .iter()
        .find(|instance| instance.name == name)
        .ok_or_else(|| {
            let known: Vec<_> = instances.iter().map(|instance| instance.name.as_str()).collect();
            anyhow!(
                "toolchain_facts_unselected: no `toolchain(name = \"{name}\")` in struo.star; declared instances: {}",
                if known.is_empty() { "none".to_string() } else { known.join(", ") }
            )
        })?;
    Ok(read_record(root, instance, &mut read)?.1)
}

/// Read one file and record the answer, including its absence.
pub(super) fn read_observed(path: &Path) -> Result<Option<Vec<u8>>> {
    observe_host_path(path)?;
    let display = path.to_string_lossy().into_owned();
    if !path.is_file() {
        observe(Observation::FileExists {
            path: display,
            exists: false,
            no_follow: false,
        });
        return Ok(None);
    }
    let bytes = read_bounded_host_file(&display, None)?;
    observe(Observation::FileText {
        path: display,
        sha256: sha256_hex(&bytes),
    });
    Ok(Some(bytes))
}
