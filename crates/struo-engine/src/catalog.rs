//! Which targets a default test catalog stands for.

use anyhow::Result;
use struo_frontend::{AttrValue, GraphTarget};

pub fn catalog_error(
    target: &GraphTarget,
    code: &str,
    message: String,
    repair: &str,
) -> anyhow::Error {
    struo_frontend::analysis::AnalysisFailure {
        diagnostic: struo_frontend::Diagnostic::new(code, message)
            .with_target(&target.label.id)
            .with_attribute("_default_test_roots")
            .with_repair(repair),
    }
    .into()
}

pub fn catalog_roots(target: &GraphTarget) -> Result<Option<Vec<String>>> {
    let Some(value) = target.attrs.get("_default_test_roots") else {
        return Ok(None);
    };
    let malformed = || {
        catalog_error(
            target,
            "invalid_default_test_catalog",
            format!(
                "target `{}` must declare `_default_test_roots` as a list of nonempty target names",
                target.label.id
            ),
            "Use a list of package-relative test or catalog target names, or [] for an empty catalog.",
        )
    };
    let AttrValue::List(values) = value else {
        return Err(malformed());
    };
    let mut roots = Vec::with_capacity(values.len());
    for value in values {
        let name = value.as_str().ok_or_else(malformed)?;
        let name = name.strip_prefix("./").unwrap_or(name);
        if name.is_empty() {
            return Err(malformed());
        }
        roots.push(if target.label.package.is_empty() {
            name.to_string()
        } else {
            format!("{}/{name}", target.label.package)
        });
    }
    Ok(Some(roots))
}
