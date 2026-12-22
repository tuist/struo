//! Placeholder substitution for the commands harness and forge modules
//! declare. Only known names are replaced; any other text in braces, such as
//! a jq object, stays as written.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use serde_json::Value;

/// Resolves the rest of a prefixed placeholder, such as `name` in `{output:name}`.
pub(super) type Resolver<'a> = Box<dyn Fn(&str) -> Result<String> + 'a>;

/// What a placeholder can resolve to in one command.
#[derive(Default)]
pub(super) struct Values<'a> {
    /// Fixed names such as `revision`, `branch`, `prompt`, or `output`.
    pub(super) fixed: BTreeMap<&'static str, String>,
    /// `{input:<dot path>}`.
    pub(super) inputs: Option<&'a Value>,
    /// `{output:<step>}`, `{upstream:<name>}`, `{which:<program>}`, and
    /// `{which_root:<program>}`, by prefix.
    pub(super) prefixed: BTreeMap<&'static str, Resolver<'a>>,
}

impl Values<'_> {
    pub(super) fn substitute(&self, text: &str) -> Result<String> {
        self.substitute_with(text, &BTreeMap::new())
    }

    /// [`Self::substitute`], also replacing `{literal:<name>}` with text from
    /// `literals`, in which nothing is a placeholder.
    pub(super) fn substitute_with(
        &self,
        text: &str,
        literals: &BTreeMap<String, String>,
    ) -> Result<String> {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find('{') {
            out.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            let Some(end) = after.find('}') else {
                out.push_str(&rest[start..]);
                return Ok(out);
            };
            let name = &after[..end];
            let literal = name
                .strip_prefix("literal:")
                .and_then(|name| literals.get(name));
            let value = match literal {
                Some(text) => Some(text.clone()),
                None => self.resolve(name)?,
            };
            if let Some(value) = value {
                out.push_str(&value);
                rest = &after[end + 1..];
            } else {
                out.push('{');
                rest = after;
            }
        }
        out.push_str(rest);
        Ok(out)
    }

    fn resolve(&self, name: &str) -> Result<Option<String>> {
        if let Some(value) = self.fixed.get(name) {
            return Ok(Some(value.clone()));
        }
        let Some((prefix, argument)) = name.split_once(':') else {
            return Ok(None);
        };
        if prefix == "input" {
            let Some(inputs) = self.inputs else {
                return Ok(None);
            };
            return input_at(inputs, argument).map(Some);
        }
        match self.prefixed.get(prefix) {
            Some(resolve) => resolve(argument).map(Some),
            None => Ok(None),
        }
    }
}

/// The value at a dot path into the run's inputs, as text: strings as
/// written, anything else as JSON.
pub(super) fn input_at(inputs: &Value, path: &str) -> Result<String> {
    let mut value = inputs;
    for part in path.split('.') {
        value = match value.get(part) {
            Some(value) => value,
            None => bail!("the run's inputs have no `{path}`; pass it with `--input`"),
        };
    }
    Ok(match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_braces_and_jq_objects_stay_as_written() {
        let inputs = serde_json::json!({"issue": {"number": 7, "title": "Crash"}});
        let mut values = Values::default();
        values.fixed.insert("branch", "struo/fix-7".to_string());
        values.inputs = Some(&inputs);
        let text = r#"gh pr list --head {branch} --jq '{"done": (length > 0)}' #{input:issue.number} {unknown} {input:issue.title}"#;
        assert_eq!(
            values.substitute(text).unwrap(),
            r#"gh pr list --head struo/fix-7 --jq '{"done": (length > 0)}' #7 {unknown} Crash"#
        );
    }

    #[test]
    fn nothing_inside_a_literal_is_replaced() {
        let mut values = Values::default();
        values.fixed.insert("branch", "struo/fix-7".to_string());
        let literals = BTreeMap::from([(
            "title".to_string(),
            "Keep {branch} and {literal:title}".to_string(),
        )]);
        assert_eq!(
            values
                .substitute_with("{literal:title} on {branch}", &literals)
                .unwrap(),
            "Keep {branch} and {literal:title} on struo/fix-7"
        );
    }

    #[test]
    fn a_missing_input_names_the_path() {
        let values = Values {
            inputs: Some(&serde_json::json!({})),
            ..Values::default()
        };
        let error = values.substitute("{input:issue.number}").unwrap_err();
        assert!(error.to_string().contains("issue.number"));
    }
}
