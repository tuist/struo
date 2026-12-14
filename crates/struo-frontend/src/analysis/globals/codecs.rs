//! Data-format codecs for TOML, YAML, property lists, and JSON.

use anyhow::Context;
use base64::Engine as _;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Value as JsonValue;
use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::dict::{AllocDict, DictRef};
use starlark::values::float::StarlarkFloat;
use starlark::values::list::{AllocList, ListRef};
use starlark::values::tuple::{AllocTuple, TupleRef};
use starlark::values::{FrozenHeap, FrozenValue, UnpackValue, Value, ValueIdentity, ValueLike};
use unicode_normalization::UnicodeNormalization;

use crate::analysis::values::{json_to_value, toml_value_to_starlark};
use crate::deferred_graph::MAX_ARGS_DEPTH;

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

    /// Deterministically encode Starlark scalars, lists, and string-keyed dicts
    /// into compact canonical JSON with sorted object keys.
    fn json_encode<'v>(value: Value<'v>) -> anyhow::Result<String> {
        let mut out = String::new();
        write_canonical_json(value, &mut out, 0)?;
        Ok(out)
    }

    /// Return an immutable frozen copy of a Starlark data value (scalars,
    /// lists, tuples, and dicts) allocated on the evaluation's frozen heap.
    /// Already-frozen subtrees are returned as-is, shared DAG nodes are frozen
    /// once, and cycles or excessive nesting fail cleanly.
    fn freeze<'v>(value: Value<'v>, eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<Value<'v>> {
        let mut memo = FxHashMap::default();
        let mut visiting = FxHashSet::default();
        let mut remaining = MAX_FREEZE_NODES;
        let frozen = freeze_value(
            value,
            eval.frozen_heap(),
            0,
            &mut memo,
            &mut visiting,
            &mut remaining,
        )?;
        Ok(frozen.to_value())
    }

    /// Split newline-delimited text in Rust and allocate Starlark strings only
    /// for non-blank lines that contain at least one substring in `needles`
    /// (or all non-blank lines when `needles` is `None`). When `key` is given,
    /// `text` is treated as a string-valued dict (including lazy deferred input
    /// file maps) and `text[key]` is scanned without copying the full string
    /// onto the Starlark heap. When `max_lines` or `max_line_chars` is set,
    /// every line is checked before filtering so line count and per-line length
    /// limits apply to the whole input.
    fn select_lines<'v>(
        text: Value<'v>,
        #[starlark(require = named)] key: Option<Value<'v>>,
        #[starlark(require = named)] needles: Option<Value<'v>>,
        #[starlark(require = named)] max_lines: Option<Value<'v>>,
        #[starlark(require = named)] max_line_chars: Option<Value<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let needle_list = match needles {
            None => None,
            Some(value) if value.is_none() => None,
            Some(value) => {
                let list = ListRef::from_value(value)
                    .context("select_lines needles must be a list of strings or None")?;
                let mut parsed = Vec::with_capacity(list.len());
                for item in list.iter() {
                    let needle = item
                        .unpack_str()
                        .context("select_lines needles entries must be strings")?;
                    parsed.push(needle);
                }
                Some(parsed)
            }
        };
        let max_lines = parse_non_negative_limit("max_lines", max_lines)?;
        let max_line_chars = parse_non_negative_limit("max_line_chars", max_line_chars)?;
        let key_str = match key {
            None => None,
            Some(value) if value.is_none() => None,
            Some(value) => Some(
                value
                    .unpack_str()
                    .context("select_lines key must be a string or None")?,
            ),
        };
        let heap = eval.heap();

        if let Some(lookup_key) = key_str {
            let dict = DictRef::from_value(text)
                .context("select_lines with key requires a dict as its first argument")?;
            let entry = dict.get_str(lookup_key).ok_or_else(|| {
                anyhow::anyhow!("select_lines key `{lookup_key}` not found in mapping")
            })?;
            let content = entry.unpack_str().with_context(|| {
                format!("select_lines value for key `{lookup_key}` must be a string")
            })?;
            return select_lines_from_str(
                heap,
                content,
                needle_list.as_deref(),
                max_lines,
                max_line_chars,
            );
        }

        let content = text
            .unpack_str()
            .context("select_lines first argument must be a string unless key is provided")?;
        select_lines_from_str(
            heap,
            content,
            needle_list.as_deref(),
            max_lines,
            max_line_chars,
        )
    }
}

fn select_lines_from_str<'v>(
    heap: starlark::values::Heap<'v>,
    text: &str,
    needle_list: Option<&[&str]>,
    max_lines: Option<usize>,
    max_line_chars: Option<usize>,
) -> anyhow::Result<Value<'v>> {
    let body = text.strip_suffix('\n').unwrap_or(text);
    let mut total_lines = 0usize;
    let mut exceeded_lines = false;
    let mut exceeded_line_chars = false;
    let mut matched = Vec::new();

    for line in body.split('\n') {
        total_lines += 1;
        if let Some(limit) = max_lines {
            if total_lines > limit {
                exceeded_lines = true;
                break;
            }
        }
        if let Some(limit) = max_line_chars {
            if line.len() > limit && line.chars().count() > limit {
                exceeded_line_chars = true;
                continue;
            }
        }
        if exceeded_line_chars || line.trim().is_empty() {
            continue;
        }
        if let Some(needles) = needle_list {
            if !needles.iter().any(|needle| line.contains(needle)) {
                continue;
            }
        }
        matched.push(heap.alloc_str(line).to_value());
    }
    if exceeded_lines || exceeded_line_chars {
        matched.clear();
    }

    let total_lines_i32 =
        i32::try_from(total_lines).context("select_lines line count exceeds integer range")?;
    Ok(heap.alloc(AllocDict([
        ("lines", heap.alloc(matched)),
        ("total_lines", heap.alloc(total_lines_i32)),
        ("exceeded_lines", Value::new_bool(exceeded_lines)),
        ("exceeded_line_chars", Value::new_bool(exceeded_line_chars)),
    ])))
}

fn parse_non_negative_limit(name: &str, value: Option<Value<'_>>) -> anyhow::Result<Option<usize>> {
    match value {
        None => Ok(None),
        Some(value) if value.is_none() => Ok(None),
        Some(value) => {
            let n = value
                .unpack_i32()
                .with_context(|| format!("select_lines {name} must be an integer or None"))?;
            let n = usize::try_from(n)
                .map_err(|_| anyhow::anyhow!("select_lines {name} must be non-negative"))?;
            Ok(Some(n))
        }
    }
}

const MAX_FREEZE_NODES: usize = 1_000_000;

fn freeze_value<'v>(
    value: Value<'v>,
    frozen_heap: &FrozenHeap,
    depth: usize,
    memo: &mut FxHashMap<ValueIdentity<'v>, FrozenValue>,
    visiting: &mut FxHashSet<ValueIdentity<'v>>,
    remaining: &mut usize,
) -> anyhow::Result<FrozenValue> {
    if let Some(frozen) = value.unpack_frozen() {
        return Ok(frozen);
    }
    if value.is_none() {
        return Ok(FrozenValue::new_none());
    }
    if let Some(boolean) = value.unpack_bool() {
        return Ok(FrozenValue::new_bool(boolean));
    }
    if let Some(integer) = value.unpack_i32() {
        return Ok(frozen_heap.alloc(integer));
    }
    if value.get_type() == "int" {
        if let Ok(Some(integer)) = i64::unpack_value(value) {
            return Ok(frozen_heap.alloc(integer));
        }
        if let Ok(Some(unsigned)) = u64::unpack_value(value) {
            return Ok(frozen_heap.alloc(unsigned));
        }
        anyhow::bail!("cannot freeze integer outside 64-bit range");
    }
    if let Some(float) = value.downcast_ref::<StarlarkFloat>() {
        return Ok(frozen_heap.alloc(float.0));
    }
    if let Some(string) = value.unpack_str() {
        return Ok(frozen_heap.alloc_str(string).to_frozen_value());
    }
    let id = value.identity();
    if let Some(&cached) = memo.get(&id) {
        return Ok(cached);
    }
    anyhow::ensure!(
        depth < MAX_ARGS_DEPTH,
        "freeze value exceeds maximum nesting depth of {MAX_ARGS_DEPTH}"
    );
    anyhow::ensure!(visiting.insert(id), "cannot freeze cyclic value");
    let result = (|| -> anyhow::Result<FrozenValue> {
        if let Some(list) = ListRef::from_value(value) {
            *remaining = remaining
                .checked_sub(list.len().saturating_add(1))
                .ok_or_else(|| anyhow::anyhow!("freeze value exceeds maximum node budget"))?;
            let mut items = Vec::with_capacity(list.len());
            for item in list.iter() {
                items.push(freeze_value(
                    item,
                    frozen_heap,
                    depth + 1,
                    memo,
                    visiting,
                    remaining,
                )?);
            }
            return Ok(frozen_heap.alloc(AllocList(items)));
        }
        if let Some(tuple) = TupleRef::from_value(value) {
            *remaining = remaining
                .checked_sub(tuple.len().saturating_add(1))
                .ok_or_else(|| anyhow::anyhow!("freeze value exceeds maximum node budget"))?;
            let mut items = Vec::with_capacity(tuple.len());
            for item in tuple.iter() {
                items.push(freeze_value(
                    item,
                    frozen_heap,
                    depth + 1,
                    memo,
                    visiting,
                    remaining,
                )?);
            }
            return Ok(frozen_heap.alloc(AllocTuple(items)));
        }
        if let Some(dict) = DictRef::from_value(value) {
            *remaining = remaining
                .checked_sub(dict.len().saturating_add(1))
                .ok_or_else(|| anyhow::anyhow!("freeze value exceeds maximum node budget"))?;
            let mut entries = Vec::with_capacity(dict.len());
            for (k, v) in dict.iter() {
                let fk = freeze_value(k, frozen_heap, depth + 1, memo, visiting, remaining)?;
                let fv = freeze_value(v, frozen_heap, depth + 1, memo, visiting, remaining)?;
                entries.push((fk, fv));
            }
            return Ok(frozen_heap.alloc(AllocDict(entries)));
        }
        anyhow::bail!("cannot freeze value of type {}", value.get_type())
    })();
    visiting.remove(&id);
    let frozen = result?;
    memo.insert(id, frozen);
    Ok(frozen)
}

fn write_canonical_json(value: Value<'_>, out: &mut String, depth: usize) -> anyhow::Result<()> {
    const MAX_DEPTH: usize = 128;
    anyhow::ensure!(depth <= MAX_DEPTH, "JSON encoding nesting depth exceeded");
    if value.is_none() {
        out.push_str("null");
        return Ok(());
    }
    if let Some(b) = value.unpack_bool() {
        out.push_str(if b { "true" } else { "false" });
        return Ok(());
    }
    if let Some(i) = value.unpack_i32() {
        use std::fmt::Write as _;
        let _ = write!(out, "{i}");
        return Ok(());
    }
    if value.get_type() == "int" {
        out.push_str(&value.to_str());
        return Ok(());
    }
    if let Some(s) = value.unpack_str() {
        out.push_str(&serde_json::to_string(s)?);
        return Ok(());
    }
    if let Some(list) = starlark::values::list::ListRef::from_value(value) {
        out.push('[');
        for (idx, item) in list.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            write_canonical_json(item, out, depth + 1)?;
        }
        out.push(']');
        return Ok(());
    }
    if let Some(dict) = starlark::values::dict::DictRef::from_value(value) {
        let mut entries: Vec<(&str, Value<'_>)> = Vec::with_capacity(dict.len());
        for (k, v) in dict.iter() {
            let ks = k.unpack_str().ok_or_else(|| {
                anyhow::anyhow!("JSON object keys must be strings, got {}", k.get_type())
            })?;
            entries.push((ks, v));
        }
        entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
        out.push('{');
        for (idx, (k, v)) in entries.into_iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str(&serde_json::to_string(k)?);
            out.push(':');
            write_canonical_json(v, out, depth + 1)?;
        }
        out.push('}');
        return Ok(());
    }
    anyhow::bail!("cannot encode {} as JSON", value.get_type())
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
