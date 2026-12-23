//! `declared_targets`: what `struo.star` declares beside a target, for a
//! resolver that builds on targets the author wrote.

use anyhow::anyhow;
use serde_json::Value as JsonValue;
use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::Value;

use super::toolchain_facts::read_observed;
use crate::analysis::store::with_store;
use crate::analysis::values::json_to_value;

#[starlark_module]
pub(super) fn declared_targets_globals(builder: &mut GlobalsBuilder) {
    /// The targets `struo.star` declares in `package`, each a dict with its
    /// `name`, `kind`, fields, and `attrs`, before any resolver runs.
    fn declared_targets<'v>(
        package: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let root = with_store(|store| {
            store
                .map(|store| store.workspace_root.clone())
                .ok_or_else(|| anyhow!("declared_targets called outside analysis"))
        })?;
        let targets = if read_observed(&root.join(crate::STARLARK_BUILD_FILE_NAME))?.is_some() {
            for file in crate::starlark_manifest::loaded_files(&root, None)?.1 {
                read_observed(&root.join(file))?;
            }
            let mut manifests =
                crate::starlark_manifest::read_manifests_unrecorded(&root)?.unwrap_or_default();
            let mut document: toml::Table =
                toml::from_str(&manifests.remove(package).unwrap_or_default())?;
            document
                .remove("target")
                .map(serde_json::to_value)
                .transpose()?
        } else {
            None
        };
        let targets = targets.unwrap_or_else(|| JsonValue::Array(Vec::new()));
        Ok(json_to_value(eval.heap(), &targets))
    }
}
