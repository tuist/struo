//! Provider-neutral resolved package inventory, separate from action identity.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Optional package/version coordinate for advisory lookups.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct OsvCoordinate {
    pub ecosystem: String,
    pub name: String,
    pub version: String,
}

/// Verbatim package declaration, not a license inferred from source files.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct DeclaredLicense {
    pub declaration: String,
    /// Resolver-owned metadata locator, without source URLs or absolute paths.
    pub provenance: String,
}

impl DeclaredLicense {
    #[must_use]
    pub fn is_valid(&self) -> bool {
        [&self.declaration, &self.provenance].iter().all(|field| {
            !field.trim().is_empty() && field.len() <= 1024 && !field.chars().any(char::is_control)
        })
    }
}

/// One selected package. Source identities are fingerprints, never locators.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct ResolvedDependency {
    pub namespace: String,
    pub name: String,
    pub version: String,
    /// Lowercase hexadecimal SHA-256 of the resolver's canonical source.
    pub source_id: String,
    #[serde(default)]
    pub revision: String,
    pub osv: Option<OsvCoordinate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_license: Option<DeclaredLicense>,
}

impl ResolvedDependency {
    /// Conservative heap accounting, including collection and wire overhead.
    #[must_use]
    pub fn accounted_bytes(&self) -> usize {
        512 + self.namespace.len()
            + self.name.len()
            + self.version.len()
            + self.source_id.len()
            + self.revision.len()
            + self.osv.as_ref().map_or(0, |osv| {
                osv.ecosystem.len() + osv.name.len() + osv.version.len()
            })
            + self.declared_license.as_ref().map_or(0, |license| {
                license.declaration.len() + license.provenance.len()
            })
    }

    /// Reject malformed identity rather than truncating it into another package.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let mut fields = vec![
            self.namespace.as_str(),
            self.name.as_str(),
            self.version.as_str(),
            self.revision.as_str(),
        ];
        if let Some(osv) = &self.osv {
            if osv.ecosystem.is_empty() || osv.name.is_empty() || osv.version.is_empty() {
                return false;
            }
            fields.extend([
                osv.ecosystem.as_str(),
                osv.name.as_str(),
                osv.version.as_str(),
            ]);
        }
        !self.namespace.is_empty()
            && !self.name.is_empty()
            && self.source_id.len() == 64
            && self
                .source_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            && fields
                .iter()
                .all(|field| field.len() <= 1024 && !field.chars().any(char::is_control))
    }
}

/// Root-scoped selection evidence retained with whole-build receipts.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct DependencyInventory {
    /// Unknown versions must not replay as complete inventories.
    pub schema: u32,
    pub complete: bool,
    /// Resolver-instance fingerprint to versioned resolver family.
    pub coverage: BTreeMap<String, String>,
    pub dependencies: Vec<ResolvedDependency>,
    /// Keep collection memory admitted until the retained snapshot is released.
    #[serde(skip)]
    pub reservation: Option<crate::ResourcePermit>,
}

/// Optional event-service capability. An absent advertisement disables reporting.
pub const DEPENDENCY_INVENTORY_FEATURE: &str = "dependency_inventory.v1";

/// Optional inventory metadata, negotiated independently of base inventories.
pub const DECLARED_LICENSE_FEATURE: &str = "dependency_inventory.declared_license.v1";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declarations_preserve_expressions_and_validate_utf8_byte_limits() {
        let expression = " MIT OR (Apache-2.0 AND GPL-2.0-only WITH Classpath-exception-2.0) ";
        let license = DeclaredLicense {
            declaration: expression.into(),
            provenance: "manifest#license".into(),
        };
        let encoded = serde_json::to_vec(&license).unwrap();
        let decoded: DeclaredLicense = serde_json::from_slice(&encoded).unwrap();
        assert!(decoded.is_valid());
        assert_eq!(decoded.declaration, expression);
        for (value, valid) in [
            ("é".repeat(512), true),
            ("é".repeat(513), false),
            (String::new(), false),
            (" \u{2003}".into(), false),
            ("MIT\nOR Apache-2.0".into(), false),
            ("MIT\u{0085}".into(), false),
        ] {
            assert_eq!(
                DeclaredLicense {
                    declaration: value.clone(),
                    ..license.clone()
                }
                .is_valid(),
                valid
            );
            assert_eq!(
                DeclaredLicense {
                    provenance: value,
                    ..license.clone()
                }
                .is_valid(),
                valid
            );
        }
        let legacy: ResolvedDependency = serde_json::from_value(serde_json::json!({
            "namespace": "fixture", "name": "library", "version": "1", "source_id": "ab".repeat(32)
        }))
        .unwrap();
        assert!(legacy.declared_license.is_none());
    }
}
