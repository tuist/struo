use std::io::Write;

use serde_json::Value as JsonValue;
use starlark::values::dict::DictRef;
use starlark::values::list::ListRef;
use starlark::values::tuple::TupleRef;
use starlark::values::Value;

#[cfg(test)]
use super::MAX_JSON_DEPTH;
use crate::deferred_graph::{DeferredArgs, MAX_ARGS_DEPTH, MAX_CONTINUATION_BYTES};

/// The JSON `Value::to_json_value` produces, built by walking lists, tuples
/// and string-keyed dictionaries directly. Every other value, and anything
/// nested past the depth limit, goes through `to_json_value` itself, so the
/// result and the errors are the same.
#[cfg(test)]
pub(in crate::analysis) fn exact_json(value: Value<'_>) -> anyhow::Result<JsonValue> {
    exact_json_at(value, 0)
}

/// Stream a Starlark value directly into compact canonical [`DeferredArgs`]
/// without materializing an intermediate `serde_json::Value` tree.
pub(in crate::analysis) fn exact_deferred_args(value: Value<'_>) -> anyhow::Result<DeferredArgs> {
    if value.is_none() {
        return Ok(DeferredArgs::default());
    }
    let mut out = Vec::new();
    let mut budget = Some(512_usize);
    write_starlark_canonical(value, 0, &mut out, &mut budget)?;
    Ok(DeferredArgs::from_canonical_json(out, budget))
}

/// Whether `exact_deferred_args(value)` would produce the exact canonical JSON
/// bytes `expected`. Allocates no JSON tree and stops on the first mismatch.
pub(in crate::analysis) fn matches_canonical_json(value: Value<'_>, expected: &[u8]) -> bool {
    let mut matcher = SliceMatcher { expected, pos: 0 };
    let mut budget = None;
    write_starlark_canonical(value, 0, &mut matcher, &mut budget).is_ok()
        && matcher.pos == expected.len()
}

struct SliceMatcher<'a> {
    expected: &'a [u8],
    pos: usize,
}

impl Write for SliceMatcher<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let Some(end) = self.pos.checked_add(buf.len()) else {
            return Err(std::io::Error::other("canonical mismatch"));
        };
        match self.expected.get(self.pos..end) {
            Some(slice) if slice == buf => {
                self.pos = end;
                Ok(buf.len())
            }
            _ => Err(std::io::Error::other("canonical mismatch")),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn charge_budget(budget: &mut Option<usize>, amount: usize) {
    *budget = (*budget)
        .and_then(|current| current.checked_add(amount))
        .filter(|&total| total <= MAX_CONTINUATION_BYTES);
}

fn write_starlark_canonical<W: Write>(
    value: Value<'_>,
    depth: usize,
    out: &mut W,
    budget: &mut Option<usize>,
) -> anyhow::Result<()> {
    if value.is_none() {
        out.write_all(b"null")?;
        return Ok(());
    }
    if let Some(boolean) = value.unpack_bool() {
        out.write_all(if boolean { b"true" } else { b"false" })?;
        return Ok(());
    }
    if let Some(integer) = value.unpack_i32() {
        write!(out, "{integer}")?;
        return Ok(());
    }
    if let Some(string) = value.unpack_str() {
        charge_budget(budget, string.len());
        serde_json::to_writer(&mut *out, string)?;
        return Ok(());
    }
    if let Some(list) = ListRef::from_value(value) {
        anyhow::ensure!(
            depth < MAX_ARGS_DEPTH,
            "deferred graph arguments exceed maximum nesting depth of {MAX_ARGS_DEPTH}"
        );
        return write_sequence(list.iter(), list.len(), depth, out, budget);
    }
    if let Some(tuple) = TupleRef::from_value(value) {
        anyhow::ensure!(
            depth < MAX_ARGS_DEPTH,
            "deferred graph arguments exceed maximum nesting depth of {MAX_ARGS_DEPTH}"
        );
        return write_sequence(tuple.iter(), tuple.len(), depth, out, budget);
    }
    if let Some(dict) = DictRef::from_value(value) {
        anyhow::ensure!(
            depth < MAX_ARGS_DEPTH,
            "deferred graph arguments exceed maximum nesting depth of {MAX_ARGS_DEPTH}"
        );
        let mut entries = Vec::with_capacity(dict.len());
        for (key, child) in dict.iter() {
            let Some(key) = key.unpack_str() else {
                let json = value.to_json_value()?;
                write_json_canonical(&json, depth, out, budget)?;
                return Ok(());
            };
            entries.push((key, child));
        }
        entries.sort_unstable_by_key(|(key, _)| *key);
        out.write_all(b"{")?;
        for (idx, (key, child)) in entries.into_iter().enumerate() {
            if idx > 0 {
                out.write_all(b",")?;
            }
            charge_budget(budget, 512_usize.saturating_add(key.len()));
            serde_json::to_writer(&mut *out, key)?;
            out.write_all(b":")?;
            write_starlark_canonical(child, depth + 1, out, budget)?;
        }
        out.write_all(b"}")?;
        return Ok(());
    }
    let json = value.to_json_value()?;
    write_json_canonical(&json, depth, out, budget)?;
    Ok(())
}

fn write_sequence<'v, W: Write>(
    items: impl Iterator<Item = Value<'v>>,
    len: usize,
    depth: usize,
    out: &mut W,
    budget: &mut Option<usize>,
) -> anyhow::Result<()> {
    charge_budget(budget, len.saturating_mul(512));
    out.write_all(b"[")?;
    for (idx, item) in items.enumerate() {
        if idx > 0 {
            out.write_all(b",")?;
        }
        write_starlark_canonical(item, depth + 1, out, budget)?;
    }
    out.write_all(b"]")?;
    Ok(())
}

fn write_json_canonical<W: Write>(
    value: &JsonValue,
    depth: usize,
    out: &mut W,
    budget: &mut Option<usize>,
) -> anyhow::Result<()> {
    match value {
        JsonValue::Null => out.write_all(b"null")?,
        JsonValue::Bool(flag) => out.write_all(if *flag { b"true" } else { b"false" })?,
        JsonValue::Number(number) => {
            if let Some(v) = number.as_i64() {
                write!(out, "{v}")?;
            } else if let Some(v) = number.as_u64() {
                write!(out, "{v}")?;
            } else if let Some(v) = number.as_f64() {
                let normalized = if v == 0.0 { 0.0 } else { v };
                serde_json::to_writer(&mut *out, &normalized)?;
            } else {
                serde_json::to_writer(&mut *out, number)?;
            }
        }
        JsonValue::String(text) => {
            charge_budget(budget, text.len());
            serde_json::to_writer(&mut *out, text)?;
        }
        JsonValue::Array(items) => {
            anyhow::ensure!(
                depth < MAX_ARGS_DEPTH,
                "deferred graph arguments exceed maximum nesting depth of {MAX_ARGS_DEPTH}"
            );
            charge_budget(budget, items.len().saturating_mul(512));
            out.write_all(b"[")?;
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.write_all(b",")?;
                }
                write_json_canonical(item, depth + 1, out, budget)?;
            }
            out.write_all(b"]")?;
        }
        JsonValue::Object(entries) => {
            anyhow::ensure!(
                depth < MAX_ARGS_DEPTH,
                "deferred graph arguments exceed maximum nesting depth of {MAX_ARGS_DEPTH}"
            );
            let mut sorted = entries.iter().collect::<Vec<_>>();
            sorted.sort_unstable_by_key(|(key, _)| *key);
            out.write_all(b"{")?;
            for (idx, (key, val)) in sorted.into_iter().enumerate() {
                if idx > 0 {
                    out.write_all(b",")?;
                }
                charge_budget(budget, 512_usize.saturating_add(key.len()));
                serde_json::to_writer(&mut *out, key)?;
                out.write_all(b":")?;
                write_json_canonical(val, depth + 1, out, budget)?;
            }
            out.write_all(b"}")?;
        }
    }
    Ok(())
}

#[cfg(test)]
fn exact_json_at(value: Value<'_>, depth: usize) -> anyhow::Result<JsonValue> {
    if value.is_none() {
        return Ok(JsonValue::Null);
    }
    if let Some(boolean) = value.unpack_bool() {
        return Ok(JsonValue::Bool(boolean));
    }
    if let Some(integer) = value.unpack_i32() {
        return Ok(JsonValue::Number(integer.into()));
    }
    if let Some(string) = value.unpack_str() {
        return Ok(JsonValue::String(string.to_owned()));
    }
    if depth >= MAX_JSON_DEPTH {
        return value.to_json_value();
    }
    if let Some(list) = ListRef::from_value(value) {
        return sequence(list.iter(), depth);
    }
    if let Some(tuple) = TupleRef::from_value(value) {
        return sequence(tuple.iter(), depth);
    }
    if let Some(dict) = DictRef::from_value(value) {
        let mut map = serde_json::Map::new();
        for (key, child) in dict.iter() {
            let Some(key) = key.unpack_str() else {
                return value.to_json_value();
            };
            map.insert(key.to_owned(), exact_json_at(child, depth + 1)?);
        }
        return Ok(JsonValue::Object(map));
    }
    value.to_json_value()
}

#[cfg(test)]
fn sequence<'v>(items: impl Iterator<Item = Value<'v>>, depth: usize) -> anyhow::Result<JsonValue> {
    items
        .map(|item| exact_json_at(item, depth + 1))
        .collect::<anyhow::Result<Vec<_>>>()
        .map(JsonValue::Array)
}

#[cfg(test)]
mod tests {
    use starlark::environment::{Globals, Module};
    use starlark::eval::Evaluator;
    use starlark::syntax::{AstModule, Dialect};

    use super::*;

    fn both(source: &str) -> (Result<JsonValue, String>, Result<JsonValue, String>) {
        Module::with_temp_heap(|module| {
            let ast =
                AstModule::parse("exact_json.star", source.to_owned(), &Dialect::Extended).unwrap();
            let mut eval = Evaluator::new(&module);
            let value = eval.eval_module(ast, &Globals::standard()).unwrap();
            let fast = exact_json(value).map_err(|error| error.to_string());
            let reference = value.to_json_value().map_err(|error| error.to_string());
            anyhow::Ok((fast, reference))
        })
        .unwrap()
    }

    #[test]
    fn matches_to_json_value_for_plain_and_unusual_values() {
        for source in [
            r#"{"b": [1, (2, "x"), None, True], "a": {"nested": {"é": 1.5}}, "big": 1 << 40}"#,
            r#"{1: "integer key", "text": [{}, [], ()]}"#,
            r#"[{"deep": [[[[(1, [2, {"leaf": "x"}])]]]]}]"#,
            r#""text""#,
            "-7",
            r#"{"z": -0.0, "a": 0.0, "i": 0}"#,
        ] {
            let (fast, reference) = both(source);
            assert!(reference.is_ok(), "{source}: {reference:?}");
            assert_eq!(fast, reference, "{source}");
            Module::with_temp_heap(|module| {
                let ast =
                    AstModule::parse("exact_json.star", source.to_owned(), &Dialect::Extended)
                        .unwrap();
                let mut eval = Evaluator::new(&module);
                let value = eval.eval_module(ast, &Globals::standard()).unwrap();
                let streamed = exact_deferred_args(value).unwrap();
                let via_json = DeferredArgs::from_value(&exact_json(value).unwrap());
                assert_eq!(streamed, via_json, "{source}");
                assert_eq!(
                    streamed.argument_bytes().unwrap(),
                    via_json.argument_bytes().unwrap(),
                    "{source}"
                );
                let restored = super::super::canonical_json_to_value(
                    module.heap(),
                    &streamed.canonical_json(),
                );
                assert_eq!(
                    exact_deferred_args(restored).unwrap().canonical_json(),
                    streamed.canonical_json(),
                    "{source}"
                );
                anyhow::Ok(())
            })
            .unwrap();
        }
    }

    #[test]
    fn reports_the_same_error_for_values_json_cannot_hold() {
        for source in [
            r#"{"callback": len}"#,
            r"[{None: 1}]",
            r#"[(1, {"x": len})]"#,
        ] {
            let (fast, reference) = both(source);
            assert!(reference.is_err(), "{source}: {reference:?}");
            assert_eq!(fast, reference, "{source}");
        }
    }

    #[test]
    fn a_value_that_contains_itself_is_an_error_instead_of_endless_recursion() {
        let (fast, reference) = both("x = [1]\nx.append({\"again\": x})\nx");
        assert!(reference.is_err(), "{reference:?}");
        assert!(fast.is_err(), "{fast:?}");
    }

    #[test]
    fn serde_json_private_number_key_round_trips_as_a_plain_dict() {
        for source in [
            r#"{"$serde_json::private::Number": "not-a-number"}"#,
            r#"{"$serde_json::private::Number": "42"}"#,
        ] {
            Module::with_temp_heap(|module| {
                let ast =
                    AstModule::parse("exact_json.star", source.to_owned(), &Dialect::Extended)
                        .unwrap();
                let mut eval = Evaluator::new(&module);
                let value = eval.eval_module(ast, &Globals::standard()).unwrap();
                let expected = value.to_json_value().unwrap();
                let args = exact_deferred_args(value).unwrap();
                let restored =
                    super::super::canonical_json_to_value(module.heap(), &args.canonical_json());
                assert_eq!(restored.to_json_value().unwrap(), expected, "{source}");
                assert_eq!(args.to_value(), expected, "{source}");
                anyhow::Ok(())
            })
            .unwrap();
        }
    }

    #[test]
    fn deferred_args_enforce_nesting_depth_below_serde_json_limit() {
        fn nested_source(depth: usize) -> String {
            format!("v = 1\nfor _ in range({depth}):\n    v = [v]\nv\n")
        }

        // Exact boundary (MAX_ARGS_DEPTH containers) must succeed and round-trip without panicking.
        let at_limit = nested_source(MAX_ARGS_DEPTH);
        Module::with_temp_heap(|module| {
            let ast = AstModule::parse("exact_json.star", at_limit, &Dialect::Extended).unwrap();
            let mut eval = Evaluator::new(&module);
            let value = eval.eval_module(ast, &Globals::standard()).unwrap();
            let args = exact_deferred_args(value).unwrap();
            let restored =
                super::super::canonical_json_to_value(module.heap(), &args.canonical_json());
            assert_eq!(
                exact_deferred_args(restored).unwrap().canonical_json(),
                args.canonical_json()
            );
            assert_eq!(
                args.to_value().to_string().as_bytes(),
                &*args.canonical_json()
            );
            anyhow::Ok(())
        })
        .unwrap();

        // One level past the limit must fail cleanly at construction instead of panicking later.
        let past_limit = nested_source(MAX_ARGS_DEPTH + 1);
        Module::with_temp_heap(|module| {
            let ast = AstModule::parse("exact_json.star", past_limit, &Dialect::Extended).unwrap();
            let mut eval = Evaluator::new(&module);
            let value = eval.eval_module(ast, &Globals::standard()).unwrap();
            let err = exact_deferred_args(value).unwrap_err();
            assert!(
                err.to_string().contains("maximum nesting depth"),
                "unexpected error: {err:#}"
            );
            anyhow::Ok(())
        })
        .unwrap();
    }

    #[test]
    fn clone_json_value_normalizes_non_finite_floats_like_to_json_value() {
        let source =
            r#"{"nan": float("nan"), "inf": float("inf"), "ninf": float("-inf"), "ok": 1.5}"#;
        Module::with_temp_heap(|module| {
            let ast =
                AstModule::parse("exact_json.star", source.to_owned(), &Dialect::Extended).unwrap();
            let mut eval = Evaluator::new(&module);
            let value = eval.eval_module(ast, &Globals::standard()).unwrap();
            let expected = value.to_json_value().map_err(|e| e.to_string());
            let cloned = super::super::clone_json_value(module.heap(), value)
                .and_then(Value::to_json_value)
                .map_err(|e| e.to_string());
            assert_eq!(cloned, expected);
            if let Ok(cloned_val) = super::super::clone_json_value(module.heap(), value) {
                let args = exact_deferred_args(value).unwrap();
                assert_eq!(
                    exact_deferred_args(cloned_val).unwrap().canonical_json(),
                    args.canonical_json()
                );
            }
            anyhow::Ok(())
        })
        .unwrap();
    }
}
