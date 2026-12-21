use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::coverage::About;

pub const FINDINGS_SCHEMA: &str = "struo.evidence_findings.v1";
pub const FINDINGS_TYPE: &str = "findings";
/// The largest findings record Struo stores, so one review cannot grow the
/// evidence database without bound.
pub const MAX_FINDINGS_RECORD_BYTES: usize = 256 * 1024;

/// One finding, in the shape `struo.lint_results.v1` uses, plus an optional
/// stable `key` a later record can use to say the finding was fixed. Other
/// lint result fields, such as help links, are accepted and dropped.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analyzer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<FindingLocation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FindingLocation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_column: Option<u64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
    Note,
    /// Informational, as lint results report a passing check.
    None,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FindingsStatus {
    /// Some finding has severity `error` or `warning`.
    Open,
    Clear,
}

impl FindingsStatus {
    pub fn of(findings: &[Finding]) -> Self {
        if findings
            .iter()
            .any(|finding| matches!(finding.severity, Severity::Error | Severity::Warning))
        {
            Self::Open
        } else {
            Self::Clear
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Clear => "clear",
        }
    }
}

/// Who says they reached a conclusion. Records group by `kind` and
/// `identity`; the other fields are shown but never split a group.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ConcludedBy {
    pub kind: ConcluderKind,
    pub identity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub served_model: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConcluderKind {
    Tool,
    Model,
    Person,
}

impl ConcluderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tool => "tool",
            Self::Model => "model",
            Self::Person => "person",
        }
    }
}

impl ConcludedBy {
    /// Parses `kind:identity[@version]`, such as `model:review-bot@3`.
    pub fn parse(raw: &str) -> Result<Self> {
        let Some((kind, rest)) = raw.split_once(':') else {
            bail!("expected `kind:identity[@version]`, such as `model:review-bot@3`, got `{raw}`");
        };
        let kind = match kind {
            "tool" => ConcluderKind::Tool,
            "model" => ConcluderKind::Model,
            "person" => ConcluderKind::Person,
            other => bail!("unknown concluder kind `{other}`; use `tool`, `model`, or `person`"),
        };
        // Identities such as an email address hold `@`, so only a suffix
        // after the last `@` that starts like a version is one.
        let (identity, version) = match rest.rsplit_once('@') {
            Some((identity, version)) if looks_like_version(version) => {
                (identity, Some(version.to_string()))
            }
            _ => (rest, None),
        };
        if identity.trim().is_empty() {
            bail!("concluder identity must not be empty in `{raw}`");
        }
        Ok(Self {
            kind,
            identity: identity.to_string(),
            version,
            model: None,
            served_model: None,
        })
    }

    pub fn group_key(&self) -> String {
        format!("{}:{}", self.kind.as_str(), self.identity)
    }
}

/// A version starts with a digit, optionally after `v`, and does not end in
/// a letters-only label after a dot the way a domain such as `2fa.dev` does.
fn looks_like_version(raw: &str) -> bool {
    let digits = raw.strip_prefix('v').unwrap_or(raw);
    let domain = digits.rsplit_once('.').is_some_and(|(_, last)| {
        !last.is_empty() && last.bytes().all(|byte| byte.is_ascii_alphabetic())
    });
    digits.starts_with(|character: char| character.is_ascii_digit()) && !domain
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RecordedBy {
    /// Struo itself produced the record.
    Struo,
    /// A command supplied the record; it is the recorder's claim.
    Caller,
}

impl RecordedBy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Struo => "struo",
            Self::Caller => "caller",
        }
    }
}

/// A review's findings and what they were about.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FindingsRecord {
    pub schema: String,
    pub id: String,
    #[serde(rename = "type")]
    pub record_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    pub status: FindingsStatus,
    pub findings: Vec<Finding>,
    pub concluded_by: ConcludedBy,
    pub recorded_by: RecordedBy,
    pub about: About,
    pub revision: String,
    pub workspace_prefix: String,
    pub content_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_from: Option<String>,
    pub created_at_unix_ms: i64,
}

impl FindingsRecord {
    pub fn new(
        subject: Option<String>,
        mut findings: Vec<Finding>,
        concluded_by: ConcludedBy,
        about: About,
        revision: String,
        workspace_prefix: String,
    ) -> Result<Self> {
        sort_findings(&mut findings)?;
        let mut record = Self {
            schema: FINDINGS_SCHEMA.to_string(),
            id: uuid::Uuid::now_v7().to_string(),
            record_type: FINDINGS_TYPE.to_string(),
            subject,
            status: FindingsStatus::of(&findings),
            findings,
            concluded_by,
            recorded_by: RecordedBy::Caller,
            about,
            revision,
            workspace_prefix,
            content_digest: String::new(),
            imported_from: None,
            created_at_unix_ms: now_unix_ms()?,
        };
        record.content_digest = record.compute_content_digest()?;
        record.check_size()?;
        Ok(record)
    }

    /// The digest of what was concluded: the RFC 8785 canonical JSON of the
    /// type, subject, status, findings, coverage, and concluder without the
    /// served model. It leaves out the revision, so a record survives a
    /// rebase with the same digest.
    pub fn compute_content_digest(&self) -> Result<String> {
        let mut concluded_by = self.concluded_by.clone();
        concluded_by.served_model = None;
        let value = serde_json::json!({
            "type": self.record_type,
            "subject": self.subject,
            "status": self.status,
            "findings": self.findings,
            // The root tree id changes with any file, so only the exclusions
            // and the covered digest describe what the review was about.
            "about": {"excluded": self.about.excluded, "covered": self.about.covered},
            "concluded_by": concluded_by,
        });
        let mut canonical = String::new();
        write_canonical_json(&value, &mut canonical)?;
        Ok(format!(
            "blake3:{}",
            blake3::hash(canonical.as_bytes()).to_hex()
        ))
    }

    pub fn check_size(&self) -> Result<()> {
        let size = serde_json::to_vec(self)
            .context("serializing findings record")?
            .len();
        if size > MAX_FINDINGS_RECORD_BYTES {
            bail!(
                "findings record is {size} bytes, more than the {MAX_FINDINGS_RECORD_BYTES} byte limit; record fewer or shorter findings"
            );
        }
        Ok(())
    }
}

/// Sorts findings by key, first path, first line, and message, breaking ties
/// by their canonical bytes, so the digest never depends on input order.
pub fn sort_findings(findings: &mut [Finding]) -> Result<()> {
    let mut keyed = Vec::with_capacity(findings.len());
    for finding in findings.iter() {
        let mut canonical = String::new();
        write_canonical_json(&serde_json::to_value(finding)?, &mut canonical)?;
        keyed.push((
            finding.key.clone(),
            finding
                .location
                .as_ref()
                .and_then(|location| location.path.clone()),
            finding.location.as_ref().and_then(|location| location.line),
            finding.message.clone(),
            canonical,
            finding.clone(),
        ));
    }
    keyed.sort_by(|left, right| {
        (&left.0, &left.1, &left.2, &left.3, &left.4)
            .cmp(&(&right.0, &right.1, &right.2, &right.3, &right.4))
    });
    for (slot, entry) in findings.iter_mut().zip(keyed) {
        *slot = entry.5;
    }
    Ok(())
}

/// Writes RFC 8785 canonical JSON for values made of objects, arrays,
/// strings, booleans, null, and integers, which is all a record holds.
pub(crate) fn write_canonical_json(value: &Value, out: &mut String) -> Result<()> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Value::Number(number) => {
            if number.is_f64() {
                bail!("canonical evidence JSON does not hold fractional numbers");
            }
            out.push_str(&number.to_string());
        }
        Value::String(value) => out.push_str(&serde_json::to_string(value)?),
        Value::Array(values) => {
            out.push('[');
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical_json(value, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            // RFC 8785 orders members by their UTF-16 code units.
            let mut entries = map.iter().collect::<Vec<_>>();
            entries.sort_by(|(left, _), (right, _)| left.encode_utf16().cmp(right.encode_utf16()));
            out.push('{');
            for (index, (key, value)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key)?);
                out.push(':');
                write_canonical_json(value, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn now_unix_ms() -> Result<i64> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock is before the Unix epoch")?;
    i64::try_from(elapsed.as_millis()).context("timestamp does not fit in i64")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(severity: Severity, message: &str) -> Finding {
        Finding {
            severity,
            message: message.to_string(),
            rule_id: None,
            analyzer: None,
            location: None,
            key: None,
        }
    }

    #[test]
    fn canonical_json_orders_keys_by_utf16_code_units() {
        // U+FB01 sorts after U+1F600 by code point but before it in UTF-16,
        // where the emoji is a surrogate pair starting at 0xD83D.
        let value = serde_json::json!({"b": 1, "\u{1F600}": 2, "a": [true, null], "\u{FB01}": "x"});
        let mut out = String::new();
        write_canonical_json(&value, &mut out).unwrap();
        assert_eq!(
            out,
            "{\"a\":[true,null],\"b\":1,\"\u{1F600}\":2,\"\u{FB01}\":\"x\"}"
        );
    }

    #[test]
    fn status_is_open_only_for_errors_and_warnings() {
        assert_eq!(
            FindingsStatus::of(&[finding(Severity::Note, "fyi")]),
            FindingsStatus::Clear
        );
        assert_eq!(
            FindingsStatus::of(&[
                finding(Severity::Note, "a"),
                finding(Severity::Warning, "b")
            ]),
            FindingsStatus::Open
        );
    }

    #[test]
    fn concluder_parses_kind_identity_and_version() {
        let parsed = ConcludedBy::parse("model:review-bot@3").unwrap();
        assert_eq!(parsed.kind, ConcluderKind::Model);
        assert_eq!(parsed.identity, "review-bot");
        assert_eq!(parsed.version.as_deref(), Some("3"));
        let person = ConcludedBy::parse("person:alice@example.com").unwrap();
        assert_eq!(person.identity, "alice@example.com");
        assert_eq!(person.version, None);
        let versioned = ConcludedBy::parse("person:alice@example.com@v2").unwrap();
        assert_eq!(versioned.identity, "alice@example.com");
        assert_eq!(versioned.version.as_deref(), Some("v2"));
        let digit_domain = ConcludedBy::parse("person:alice@2fa.dev").unwrap();
        assert_eq!(digit_domain.identity, "alice@2fa.dev");
        assert_eq!(digit_domain.version, None);
        let semver = ConcludedBy::parse("tool:lint@1.4.0-rc.2").unwrap();
        assert_eq!(semver.identity, "lint");
        assert_eq!(semver.version.as_deref(), Some("1.4.0-rc.2"));
        assert!(ConcludedBy::parse("robot:x").is_err());
        assert!(ConcludedBy::parse("tool:").is_err());
    }
}
