//! Placeholders for paths inside a toolchain root.
//!
//! Analysis spells a path inside a toolchain installation as
//! `{{struo.toolchain:<instance>:<root>}}/<path>`, because where the
//! installation lives differs between machines. Only the guard that checks
//! the installation on the executing host may resolve the root.

pub use struo_toolchain_guard::{
    placeholder as toolchain_root_marker, PLACEHOLDER_PREFIX as TOOLCHAIN_PLACEHOLDER_PREFIX,
};

/// Whether `name` may appear in a placeholder as an instance or root name.
#[must_use]
pub fn is_toolchain_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Every `(instance, root)` pair whose marker appears in `value`, in order.
///
/// # Errors
///
/// Returns a message when a marker is unterminated or names an invalid
/// instance or root.
pub fn toolchain_roots(value: &str) -> Result<Vec<(String, String)>, String> {
    let mut found = Vec::new();
    let mut rest = value;
    while let Some(start) = rest.find(TOOLCHAIN_PLACEHOLDER_PREFIX) {
        rest = &rest[start + TOOLCHAIN_PLACEHOLDER_PREFIX.len()..];
        let end = rest
            .find("}}")
            .ok_or("unterminated toolchain path placeholder")?;
        let (instance, root) = rest[..end]
            .split_once(':')
            .filter(|(instance, root)| is_toolchain_name(instance) && is_toolchain_name(root))
            .ok_or_else(|| format!("invalid toolchain path placeholder `{}`", &rest[..end]))?;
        found.push((instance.to_string(), root.to_string()));
        rest = &rest[end + 2..];
    }
    Ok(found)
}

/// Whether any value carries a toolchain placeholder.
pub fn contains_toolchain_placeholder<'a>(values: impl IntoIterator<Item = &'a str>) -> bool {
    values
        .into_iter()
        .any(|value| value.contains(TOOLCHAIN_PLACEHOLDER_PREFIX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_root_marker_in_a_value() {
        let value = format!(
            "--map-file={}/include/module.map:{}",
            toolchain_root_marker("compiler-12", "install"),
            toolchain_root_marker("runtime-3", "toolchain"),
        );
        assert_eq!(
            toolchain_roots(&value).unwrap(),
            [
                ("compiler-12".to_string(), "install".to_string()),
                ("runtime-3".to_string(), "toolchain".to_string()),
            ]
        );
        assert!(toolchain_roots("{{struo.toolchain:compiler").is_err());
        assert!(toolchain_roots("{{struo.toolchain:compiler}}").is_err());
        assert!(toolchain_roots("{{struo.toolchain:a/b:root}}").is_err());
        assert!(toolchain_roots("plain").unwrap().is_empty());
    }
}
