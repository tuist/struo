//! Data-format codecs for TOML, YAML, property lists, and JSON.

use anyhow::Context;
use base64::Engine as _;
use serde_json::Value as JsonValue;
use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::Value;
use unicode_normalization::UnicodeNormalization;

use crate::analysis::values::{json_to_value, toml_value_to_starlark};

mod json;

#[starlark_module]
pub(super) fn codec_globals(builder: &mut GlobalsBuilder) {
    fn unicode_is_xid(
        text: &str,
        #[starlark(require = named, default = "start")] position: &str,
    ) -> anyhow::Result<bool> {
        let mut characters = text.chars();
        let character = characters.next().context("expected one Unicode scalar")?;
        if characters.next().is_some() {
            anyhow::bail!("expected one Unicode scalar");
        }
        match position {
            "start" => Ok(unicode_ident::is_xid_start(character)),
            "continue" => Ok(unicode_ident::is_xid_continue(character)),
            _ => anyhow::bail!("position must be start or continue"),
        }
    }

    fn url_normalize<'v>(
        text: &str,
        #[starlark(require = named, default = false)] capture_errors: bool,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let parsed = url::Url::parse(text);
        let value = if capture_errors {
            match parsed {
                Ok(url) => serde_json::json!({"value": url.as_str(), "error": null}),
                Err(error) => serde_json::json!({"value": null, "error": error.to_string()}),
            }
        } else {
            JsonValue::String(parsed?.into())
        };
        Ok(json_to_value(eval.heap(), &value))
    }

    fn form_urlencode(pairs: Value<'_>) -> anyhow::Result<String> {
        const ENCODE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
            .remove(b'*')
            .remove(b'-')
            .remove(b'.')
            .remove(b'_');
        let pairs: Vec<(String, String)> = serde_json::from_value(pairs.to_json_value()?)
            .context("form_urlencode requires a list of string pairs")?;
        let encode = |text: &str| {
            percent_encoding::utf8_percent_encode(text, ENCODE)
                .to_string()
                .replace("%20", "+")
        };
        Ok(pairs
            .iter()
            .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
            .collect::<Vec<_>>()
            .join("&"))
    }

    fn form_urldecode<'v>(
        text: &str,
        #[starlark(require = named, default = false)] lossy: bool,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let decode = |text: &str| -> anyhow::Result<String> {
            let text = text.replace('+', " ");
            let decoded = percent_encoding::percent_decode_str(&text);
            Ok(if lossy {
                decoded.decode_utf8_lossy().into_owned()
            } else {
                decoded.decode_utf8()?.into_owned()
            })
        };
        let pairs = text
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                Ok([decode(name)?, decode(value)?])
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(json_to_value(eval.heap(), &serde_json::to_value(pairs)?))
    }

    fn percent_decode(text: &str) -> anyhow::Result<String> {
        Ok(percent_encoding::percent_decode_str(text)
            .decode_utf8()?
            .into_owned())
    }

    fn unicode_normalize(
        text: &str,
        #[starlark(require = named, default = "NFC")] form: &str,
    ) -> anyhow::Result<String> {
        match form {
            "NFC" => Ok(text.nfc().collect()),
            "NFD" => Ok(text.nfd().collect()),
            "NFKC" => Ok(text.nfkc().collect()),
            "NFKD" => Ok(text.nfkd().collect()),
            _ => anyhow::bail!("unicode_normalize form must be NFC, NFD, NFKC, or NFKD"),
        }
    }

    fn content_digest(
        text: &str,
        algorithm: &str,
        #[starlark(require = named, default = "utf8")] input_encoding: &str,
        #[starlark(require = named, default = "hex")] output_encoding: &str,
    ) -> anyhow::Result<String> {
        let bytes = match input_encoding {
            "utf8" => std::borrow::Cow::Borrowed(text.as_bytes()),
            "utf16le" => {
                std::borrow::Cow::Owned(text.encode_utf16().flat_map(u16::to_le_bytes).collect())
            }
            "hex" => std::borrow::Cow::Owned(hex::decode(text)?),
            _ => anyhow::bail!("content_digest input_encoding must be utf8, utf16le, or hex"),
        };
        let digest = match algorithm {
            "sha1" => <sha1::Sha1 as sha1::Digest>::digest(&bytes).to_vec(),
            "sha256" => <sha2::Sha256 as sha2::Digest>::digest(&bytes).to_vec(),
            "sha384" => <sha2::Sha384 as sha2::Digest>::digest(&bytes).to_vec(),
            "sha512" => <sha2::Sha512 as sha2::Digest>::digest(&bytes).to_vec(),
            "blake3" => blake3::hash(&bytes).as_bytes().to_vec(),
            "xxh3_64" => {
                let hash = xxhash_rust::xxh3::xxh3_64(&bytes);
                if output_encoding == "decimal" {
                    return Ok(hash.to_string());
                }
                hash.to_be_bytes().to_vec()
            }
            _ => anyhow::bail!(
                "content_digest algorithm must be sha1, sha256, sha384, sha512, blake3, or xxh3_64"
            ),
        };
        match output_encoding {
            "hex" => Ok(hex::encode(digest)),
            "base64" => Ok(base64::engine::general_purpose::STANDARD.encode(digest)),
            _ => anyhow::bail!(
                "content_digest output_encoding must be hex or base64, or decimal for xxh3_64"
            ),
        }
    }

    /// Decode TOML into Starlark dictionaries/lists/scalars. This is a
    /// generic data-format primitive used by dependency resolvers; the
    /// ecosystem-specific interpretation stays in Starlark.
    fn toml_decode<'v>(
        src: &str,
        #[starlark(require = named, default = false)] capture_errors: bool,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        anyhow::ensure!(src.len() <= 16 * 1024 * 1024, "TOML source exceeds 16 MiB");
        let parsed = toml::from_str::<toml::Value>(src);
        if !capture_errors {
            return Ok(toml_value_to_starlark(eval, parsed?));
        }
        let (value, error) = match parsed {
            Ok(value) => (toml_value_to_starlark(eval, value), Value::new_none()),
            Err(_) => (
                Value::new_none(),
                eval.heap().alloc("could not decode TOML"),
            ),
        };
        Ok(eval.heap().alloc(starlark::values::dict::AllocDict([
            ("value", value),
            ("error", error),
        ])))
    }

    /// Decode a YAML document into Starlark dictionaries/lists/scalars.
    /// Mapping keys that are not strings become their scalar text.
    fn yaml_decode<'v>(
        src: &str,
        #[starlark(require = named, default = false)] capture_errors: bool,
        #[starlark(require = named, default = false)] mapping_entries: bool,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let parsed = yaml_to_json(src, mapping_entries);
        if !capture_errors {
            return Ok(json_to_value(eval.heap(), &parsed?));
        }
        let (value, error) = match parsed {
            Ok(value) => (json_to_value(eval.heap(), &value), Value::new_none()),
            Err(_) => (
                Value::new_none(),
                eval.heap().alloc("could not decode YAML"),
            ),
        };
        Ok(eval.heap().alloc(starlark::values::dict::AllocDict([
            ("value", value),
            ("error", error),
        ])))
    }

    /// Decode a property list into Starlark dictionaries/lists/scalars.
    /// `format` is `xml` or `openstep`, the old-style ASCII format whose
    /// scalars are all strings. Dates become RFC 3339 strings and data
    /// becomes base64 strings. `toolchain_paths = True` turns strings that
    /// start with a toolchain placeholder into `toolchain_path` values.
    fn plist_decode<'v>(
        src: &str,
        #[starlark(require = named, default = "xml")] format: &str,
        #[starlark(require = named, default = false)] toolchain_paths: bool,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let value = crate::analysis::property_list::plist_to_json(src, format)?;
        if toolchain_paths {
            return super::toolchain_path::decoded_to_value(eval.heap(), &value);
        }
        Ok(json_to_value(eval.heap(), &value))
    }

    /// Read HCL data without evaluating expressions or invoking functions.
    /// Returns None for invalid HCL. Expressions remain interpolation strings.
    fn hcl_decode<'v>(src: &str, eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<Value<'v>> {
        anyhow::ensure!(src.len() <= 16 * 1024 * 1024, "HCL source exceeds 16 MiB");
        Ok(match hcl::from_str::<JsonValue>(src) {
            Ok(value) => json_to_value(eval.heap(), &value),
            Err(_) => Value::new_none(),
        })
    }

    /// Encode Starlark dictionaries/lists/scalars as an XML property list,
    /// failing on values a property list cannot represent.
    fn plist_encode(value: Value<'_>) -> anyhow::Result<String> {
        crate::analysis::property_list::starlark_to_plist_xml(value)
    }

    /// Decode JSON into Starlark dictionaries/lists/scalars. Optional comments
    /// and trailing commas leave string contents untouched.
    /// `toolchain_paths = True` turns strings that start with a toolchain
    /// placeholder into `toolchain_path` values.
    #[allow(
        clippy::too_many_arguments,
        reason = "json_decode exposes each decoding option as a keyword argument"
    )]
    fn json_decode<'v>(
        src: &str,
        #[starlark(require = named, default = false)] trailing_commas: bool,
        #[starlark(require = named, default = false)] comments: bool,
        #[starlark(require = named, default = false)] capture_errors: bool,
        #[starlark(require = named, default = false)] report_duplicates: bool,
        #[starlark(require = named, default = false)] report_order: bool,
        #[starlark(require = named, default = false)] toolchain_paths: bool,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        if comments || report_duplicates || report_order {
            json::validate_source(src)?;
        }
        let parsed = (|| {
            let uncommented;
            let src = if comments {
                uncommented = json::strip_comments(src)?;
                &uncommented
            } else {
                src
            };
            let cleaned;
            let src = if trailing_commas {
                cleaned = strip_trailing_commas(src);
                &cleaned
            } else {
                src
            };
            if report_duplicates || report_order {
                json::decode(src, report_duplicates, report_order)
            } else {
                serde_json::from_str(src)
                    .map(|value| (value, Vec::new(), serde_json::Map::new()))
                    .map_err(anyhow::Error::from)
            }
        })();
        let value = match parsed {
            Ok((value, duplicates, object_keys))
                if capture_errors || report_duplicates || report_order =>
            {
                let mut envelope = serde_json::json!({"value": value});
                if capture_errors {
                    envelope["error"] = JsonValue::Null;
                }
                if report_duplicates {
                    envelope["duplicates"] = duplicates.into();
                }
                if report_order {
                    envelope["object_keys"] = object_keys.into();
                }
                envelope
            }
            Ok((value, _, _)) => value,
            Err(error) if capture_errors && !error.is::<json::ResourceLimit>() => {
                let mut envelope = serde_json::json!({"value": null, "error": error.to_string()});
                if report_duplicates {
                    envelope["duplicates"] = serde_json::json!([]);
                }
                if report_order {
                    envelope["object_keys"] = serde_json::json!({});
                }
                envelope
            }
            Err(error) => return Err(error),
        };
        if toolchain_paths {
            return super::toolchain_path::decoded_to_value(eval.heap(), &value);
        }
        Ok(json_to_value(eval.heap(), &value))
    }
}

fn yaml_to_json(src: &str, mapping_entries: bool) -> anyhow::Result<JsonValue> {
    let mut options = serde_saphyr::Options::default();
    options.strict_booleans = true;
    let value: serde_yaml::Value = serde_saphyr::from_str_with_options(src, options)
        .map_err(|_| anyhow::anyhow!("could not decode YAML as JSON-compatible data"))?;
    yaml_value_to_json(value, mapping_entries)
}

fn yaml_value_to_json(
    value: serde_yaml::Value,
    mapping_entries: bool,
) -> anyhow::Result<JsonValue> {
    use serde_yaml::Value as Yaml;
    anyhow::ensure!(
        !mapping_entries || matches!(&value, Yaml::Mapping(_) | Yaml::Tagged(_)),
        "ordered YAML entries require a root mapping"
    );
    Ok(match value {
        Yaml::Null => JsonValue::Null,
        Yaml::Bool(value) => JsonValue::Bool(value),
        Yaml::Number(number) => serde_json::to_value(number)?,
        Yaml::String(value) => JsonValue::String(value),
        Yaml::Sequence(items) => JsonValue::Array(
            items
                .into_iter()
                .map(|value| yaml_value_to_json(value, false))
                .collect::<anyhow::Result<_>>()?,
        ),
        Yaml::Mapping(mapping) => {
            let mut object = serde_json::Map::with_capacity(mapping.len());
            let mut order = Vec::new();
            for (key, value) in mapping {
                let key = match key {
                    Yaml::String(key) => key,
                    Yaml::Bool(key) => key.to_string(),
                    Yaml::Number(key) => key.to_string(),
                    Yaml::Null => "null".to_string(),
                    other => anyhow::bail!("unsupported YAML mapping key: {other:?}"),
                };
                if object
                    .insert(key.clone(), yaml_value_to_json(value, false)?)
                    .is_some()
                {
                    anyhow::bail!("YAML mapping keys collide after scalar conversion: {key}");
                }
                if mapping_entries {
                    order.push(key);
                }
            }
            if mapping_entries {
                JsonValue::Array(
                    order
                        .into_iter()
                        .map(|key| {
                            let value = object.remove(&key).expect("decoded mapping key");
                            serde_json::json!([key, value])
                        })
                        .collect(),
                )
            } else {
                JsonValue::Object(object)
            }
        }
        Yaml::Tagged(tagged) => yaml_value_to_json(tagged.value, mapping_entries)?,
    })
}

/// Remove commas that only whitespace separates from a closing `]` or `}`,
/// leaving string contents untouched.
fn strip_trailing_commas(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut in_string = false;
    let mut escaped = false;
    let mut start = 0;
    for (index, &byte) in bytes.iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        if byte == b'"' {
            in_string = true;
        } else if byte == b',' {
            let next = bytes[index + 1..]
                .iter()
                .find(|byte| !byte.is_ascii_whitespace());
            let previous = bytes[..index]
                .iter()
                .rfind(|byte| !byte.is_ascii_whitespace());
            if matches!(next, Some(b']' | b'}'))
                && !matches!(previous, None | Some(b'[' | b'{' | b',' | b':'))
            {
                out.push_str(&src[start..index]);
                start = index + 1;
            }
        }
    }
    out.push_str(&src[start..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_commas_are_removed_outside_strings_only() {
        let src = "{\"a\": [1, 2,\n ],\n \"b\": \"x,]\", \"c\": \"q\\\",}\",\n}";
        let value: JsonValue = serde_json::from_str(&strip_trailing_commas(src)).unwrap();
        assert_eq!(
            value,
            serde_json::json!({"a": [1, 2], "b": "x,]", "c": "q\",}"})
        );
    }

    #[test]
    fn yaml_keeps_version_like_scalars_and_stringifies_keys() {
        let value = yaml_to_json(
            "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      a: {specifier: ^1.0.0, version: 1.0.0}\n1: one\ntrue: yes\n",
            false,
        )
        .unwrap();
        assert_eq!(value["lockfileVersion"], "9.0");
        assert_eq!(
            value["importers"]["."]["dependencies"]["a"]["version"],
            "1.0.0"
        );
        assert_eq!(value["1"], "one");
        assert_eq!(value["true"], "yes");
    }
}
