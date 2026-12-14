use std::borrow::Cow;

use starlark::collections::SmallMap;
use starlark::values::dict::{AllocDict, DictRef};
use starlark::values::float::StarlarkFloat;
use starlark::values::list::ListRef;
use starlark::values::tuple::TupleRef;
use starlark::values::ValueLike;
use starlark::values::{Heap, Value};

use super::{json_to_value, MAX_JSON_DEPTH};
use crate::deferred_graph::{parse_canonical_json, CanonicalJsonVisitor};

/// Stream canonical JSON bytes directly onto a Starlark heap without allocating
/// an intermediate `serde_json::Value` tree.
pub(in crate::analysis) fn canonical_json_to_value<'v>(heap: Heap<'v>, bytes: &[u8]) -> Value<'v> {
    if bytes == b"null" {
        return Value::new_none();
    }
    parse_canonical_json(bytes, &mut HeapVisitor(heap))
        .expect("parsing canonical deferred arguments into Starlark value")
}

/// Deep-copy the mutable container structure (`dict`, `list`, `tuple` -> `list`)
/// of a JSON-compatible Starlark value on the same heap while reusing immutable
/// scalar values (`str`, `int`, `float`, `bool`, `None`) and pre-hashed dict
/// keys without reallocating them.
pub(in crate::analysis) fn clone_json_value<'v>(
    heap: Heap<'v>,
    value: Value<'v>,
) -> anyhow::Result<Value<'v>> {
    clone_json_value_at(heap, value, 0)
}

fn clone_json_value_at<'v>(
    heap: Heap<'v>,
    value: Value<'v>,
    depth: usize,
) -> anyhow::Result<Value<'v>> {
    if value.is_none()
        || value.unpack_bool().is_some()
        || value.unpack_i32().is_some()
        || value.unpack_str().is_some()
    {
        return Ok(value);
    }
    if value.get_type() == "int" {
        return Ok(value);
    }
    if let Some(float) = value.downcast_ref::<StarlarkFloat>() {
        if float.0.is_finite() {
            return Ok(value);
        }
        return Ok(json_to_value(heap, &value.to_json_value()?));
    }
    if depth >= MAX_JSON_DEPTH {
        return Ok(json_to_value(heap, &value.to_json_value()?));
    }
    if let Some(list) = ListRef::from_value(value) {
        let mut items = Vec::with_capacity(list.len());
        for item in list.iter() {
            items.push(clone_json_value_at(heap, item, depth + 1)?);
        }
        return Ok(heap.alloc(items));
    }
    if let Some(tuple) = TupleRef::from_value(value) {
        let mut items = Vec::with_capacity(tuple.len());
        for item in tuple.iter() {
            items.push(clone_json_value_at(heap, item, depth + 1)?);
        }
        return Ok(heap.alloc(items));
    }
    if let Some(dict) = DictRef::from_value(value) {
        let mut entries = SmallMap::with_capacity(dict.len());
        for (key, child) in dict.iter_hashed() {
            if key.key().unpack_str().is_none() {
                return Ok(json_to_value(heap, &value.to_json_value()?));
            }
            let copied = clone_json_value_at(heap, child, depth + 1)?;
            entries.insert_hashed_unique_unchecked(key, copied);
        }
        return Ok(heap.alloc(entries));
    }
    Ok(json_to_value(heap, &value.to_json_value()?))
}

struct HeapVisitor<'v>(Heap<'v>);

impl<'a, 'v> CanonicalJsonVisitor<'a> for HeapVisitor<'v> {
    type Output = Value<'v>;

    fn visit_null(&mut self) -> anyhow::Result<Value<'v>> {
        Ok(Value::new_none())
    }

    fn visit_bool(&mut self, value: bool) -> anyhow::Result<Value<'v>> {
        Ok(Value::new_bool(value))
    }

    fn visit_number(&mut self, raw: &'a str) -> anyhow::Result<Value<'v>> {
        if !raw.contains(['.', 'e', 'E']) {
            if let Ok(integer) = raw.parse::<i64>() {
                return Ok(self.0.alloc(integer));
            }
            if let Ok(unsigned) = raw.parse::<u64>() {
                return Ok(self.0.alloc(unsigned));
            }
        }
        let float = raw.parse::<f64>()?;
        if float.is_finite() {
            Ok(self.0.alloc(float))
        } else {
            Ok(Value::new_none())
        }
    }

    fn visit_str(&mut self, value: Cow<'a, str>) -> anyhow::Result<Value<'v>> {
        Ok(self.0.alloc_str(&value).to_value())
    }

    fn visit_array(&mut self, items: Vec<Value<'v>>) -> anyhow::Result<Value<'v>> {
        Ok(self.0.alloc(items))
    }

    fn visit_object(
        &mut self,
        entries: Vec<(Cow<'a, str>, Value<'v>)>,
    ) -> anyhow::Result<Value<'v>> {
        let pairs = entries
            .into_iter()
            .map(|(key, value)| (self.0.alloc_str(&key).to_value(), value))
            .collect::<Vec<_>>();
        Ok(self.0.alloc(AllocDict(pairs)))
    }
}
