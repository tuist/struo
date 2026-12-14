use std::collections::HashMap;

use serde_json::Value as JsonValue;
use starlark::values::dict::DictRef;
use starlark::values::list::ListRef;
use starlark::values::Value;

use super::exact_json::{exact_deferred_args, matches_canonical_json};
use super::{value_to_json, value_to_json_at};
use crate::deferred_graph::DeferredArgs;

const DEFERRED: &str = "deferred";
const ARGUMENTS: &str = "args";

/// A callback's return value as JSON, with each deferred request's `args`
/// extracted directly into compact [`DeferredArgs`] (without building an
/// intermediate `serde_json::Value` tree). Requests produced by `defer_graph`
/// whose arguments still match what `defer_graph` captured reuse their
/// compressed `DeferredArgs` without re-compressing.
pub(in crate::analysis) fn split_captured_arguments(
    returned: Value<'_>,
    captured: &HashMap<String, Vec<DeferredArgs>>,
) -> (JsonValue, Vec<(usize, DeferredArgs)>) {
    let requests = DictRef::from_value(returned)
        .and_then(|dict| Some((ListRef::from_value(dict.get_str(DEFERRED)?)?, dict)));
    let Some((requests, dict)) = requests else {
        return (value_to_json(returned), Vec::new());
    };
    let mut extracted = Vec::new();
    let mut members = serde_json::Map::new();
    for (key, member) in dict.iter() {
        let Some(key) = key.unpack_str() else {
            continue;
        };
        let member = if key == DEFERRED {
            JsonValue::Array(
                requests
                    .iter()
                    .enumerate()
                    .map(|(index, request)| match split_request(request, captured) {
                        Some((request, arguments)) => {
                            extracted.push((index, arguments));
                            request
                        }
                        None => value_to_json_at(request, 2),
                    })
                    .collect(),
            )
        } else {
            value_to_json_at(member, 1)
        };
        members.insert(key.to_owned(), member);
    }
    (JsonValue::Object(members), extracted)
}

fn split_request(
    request: Value<'_>,
    captured: &HashMap<String, Vec<DeferredArgs>>,
) -> Option<(JsonValue, DeferredArgs)> {
    let dict = DictRef::from_value(request)?;
    let raw_args = dict.get_str(ARGUMENTS)?;
    let key = dict.get_str("key").and_then(Value::unpack_str);
    let arguments = reuse_or_encode_args(key, raw_args, captured)?;
    let members = dict
        .iter()
        .filter_map(|(name, member)| {
            let name = name.unpack_str()?;
            (name != ARGUMENTS).then(|| (name.to_owned(), value_to_json_at(member, 3)))
        })
        .collect();
    Some((JsonValue::Object(members), arguments))
}

fn reuse_or_encode_args(
    key: Option<&str>,
    raw_args: Value<'_>,
    captured: &HashMap<String, Vec<DeferredArgs>>,
) -> Option<DeferredArgs> {
    let reused = key
        .and_then(|key| captured.get(key))
        .and_then(|candidates| {
            candidates
                .iter()
                .find(|candidate| matches_canonical_json(raw_args, &candidate.canonical_json()))
                .cloned()
        });
    match reused {
        Some(args) => Some(args),
        None => exact_deferred_args(raw_args).ok(),
    }
}
