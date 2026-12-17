//! The value `select()` returns. Like Bazel's, it can be added to a list or
//! to another select, and the sum resolves once the configuration is known.

use anyhow::{bail, Context};
use serde_json::Value as Json;

pub(super) use value::Select;

impl Select {
    pub(super) fn new(branches: Json) -> anyhow::Result<Self> {
        if !branches.is_object() {
            bail!("select() takes a dict from configuration token to value");
        }
        let select = serde_json::Map::from_iter([("select".to_owned(), branches)]);
        Ok(Self {
            parts: vec![Json::Object(select)],
        })
    }

    /// The manifest value: `{ select = ... }` when the sum holds one select,
    /// with any lists around it folded into every branch, and otherwise
    /// `{ concat = [...] }`, whose parts are lists and selects.
    pub(super) fn to_manifest(&self) -> anyhow::Result<Json> {
        let selects = self.parts.iter().filter(|part| part.is_object()).count();
        if selects > 1 {
            return Ok(serde_json::json!({ "concat": self.parts }));
        }
        let index = self
            .parts
            .iter()
            .position(Json::is_object)
            .context("a select() sum holds a select")?;
        let mut select = self.parts[index].clone();
        if self.parts.len() == 1 {
            return Ok(select);
        }
        let (before, after) = (&self.parts[..index], &self.parts[index + 1..]);
        let branches = select["select"]
            .as_object_mut()
            .context("select() holds a dict")?;
        let strings = before.iter().chain(after).all(Json::is_string);
        for (token, branch) in branches.iter_mut() {
            match branch {
                Json::String(text) if strings => {
                    let joined = before
                        .iter()
                        .chain([&Json::String(std::mem::take(text))])
                        .chain(after)
                        .filter_map(Json::as_str)
                        .collect::<String>();
                    *text = joined;
                }
                Json::Array(items) if !strings => {
                    let flatten = |parts: &[Json]| {
                        parts
                            .iter()
                            .filter_map(Json::as_array)
                            .flatten()
                            .cloned()
                            .collect::<Vec<_>>()
                    };
                    *items = flatten(before)
                        .into_iter()
                        .chain(std::mem::take(items))
                        .chain(flatten(after))
                        .collect();
                }
                _ => bail!(
                    "`+` adds {} to select() only when every branch is one too, but branch `{token}` is not",
                    if strings { "a string" } else { "a list" }
                ),
            }
        }
        Ok(select)
    }
}

// `ProvidesStaticType` and `starlark_simple_value!` expand to the `unsafe impl`s
// that register a Starlark value type; nothing here is hand-written unsafe code.
#[allow(unsafe_code)]
mod value {
    use std::fmt;

    use allocative::Allocative;
    use serde_json::Value as Json;
    use starlark::starlark_simple_value;
    use starlark::values::list::ListRef;
    use starlark::values::{
        starlark_value, Heap, NoSerialize, ProvidesStaticType, StarlarkPagablePanic, StarlarkValue,
        Value, ValueLike,
    };

    /// Lists and `{"select": branches}` values, concatenated in order.
    #[derive(Debug, Clone, ProvidesStaticType, NoSerialize, Allocative, StarlarkPagablePanic)]
    pub(in super::super) struct Select {
        #[allocative(skip)]
        pub(in super::super) parts: Vec<Json>,
    }

    starlark_simple_value!(Select);

    impl fmt::Display for Select {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            let parts = self
                .parts
                .iter()
                .map(|part| match part.get("select") {
                    Some(branches) => format!("select({branches})"),
                    None => part.to_string(),
                })
                .collect::<Vec<_>>();
            f.write_str(&parts.join(" + "))
        }
    }

    /// The parts `value` adds: a select's own, one list, or one string.
    /// `None` for any other value, so `+` reports the usual type error.
    fn parts(value: Value<'_>) -> Option<starlark::Result<Vec<Json>>> {
        if let Some(select) = value.downcast_ref::<Select>() {
            return Some(Ok(select.parts.clone()));
        }
        if let Some(text) = value.unpack_str() {
            return Some(Ok(vec![Json::String(text.to_owned())]));
        }
        ListRef::from_value(value)?;
        Some(
            value
                .to_json_value()
                .map(|list| vec![list])
                .map_err(starlark::Error::new_other),
        )
    }

    #[starlark_value(type = "select")]
    impl<'v> StarlarkValue<'v> for Select {
        fn add(&self, rhs: Value<'v>, heap: Heap<'v>) -> Option<starlark::Result<Value<'v>>> {
            Some(parts(rhs)?.map(|rhs| {
                heap.alloc(Select {
                    parts: self.parts.iter().cloned().chain(rhs).collect(),
                })
            }))
        }

        fn radd(&self, lhs: Value<'v>, heap: Heap<'v>) -> Option<starlark::Result<Value<'v>>> {
            Some(parts(lhs)?.map(|lhs| {
                heap.alloc(Select {
                    parts: lhs.into_iter().chain(self.parts.iter().cloned()).collect(),
                })
            }))
        }
    }
}
