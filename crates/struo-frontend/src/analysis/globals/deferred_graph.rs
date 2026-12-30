use std::collections::BTreeMap;

use anyhow::Context;
use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::dict::{AllocDict, DictRef};
use starlark::values::list::ListRef;
use starlark::values::tuple::TupleRef;
use starlark::values::{Heap, Value};

use crate::analysis::store::with_store_mut;
use crate::analysis::values::{clone_json_value, exact_deferred_args};

#[starlark_module]
pub(super) fn deferred_graph_globals(builder: &mut GlobalsBuilder) {
    #[allow(clippy::too_many_arguments)]
    fn defer_graph<'v>(
        #[starlark(require = named)] key: &str,
        #[starlark(require = named)] after: Value<'v>,
        #[starlark(require = named, default = false)] after_any: bool,
        #[starlark(require = named)] fallback: Option<String>,
        #[starlark(require = named)] implementation: &str,
        #[starlark(require = named)] promises: Value<'v>,
        #[starlark(require = named)] args: Option<Value<'v>>,
        #[starlark(require = named)] read: Option<Value<'v>>,
        #[starlark(require = named)] read_if_contains: Option<Value<'v>>,
        #[starlark(require = named, default = false)] follow_directory_links: bool,
        #[starlark(require = named)] selectors: Option<Value<'v>>,
        #[starlark(require = named)] build_deps: Option<Value<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let after_vec = parse_string_seq(after, "after")?;
        let promises_map = parse_string_map(promises, "promises")?;
        let read_map = match read {
            Some(value) => parse_string_seq_map(value, "read")?,
            None => BTreeMap::new(),
        };
        let selectors_map = match selectors {
            Some(value) => parse_string_map(value, "selectors")?,
            None => BTreeMap::new(),
        };
        let build_deps_map = match build_deps {
            Some(value) => parse_string_seq_map(value, "build_deps")?,
            None => BTreeMap::new(),
        };
        let mut request = crate::deferred_graph::DeferredGraph {
            key: key.to_string(),
            after: after_vec,
            after_any,
            fallback,
            implementation: implementation.to_string(),
            promises: promises_map,
            build_deps: build_deps_map,
            selectors: selectors_map,
            args: crate::deferred_graph::DeferredArgs::default(),
            read: read_map,
            follow_directory_links,
            read_if_contains: match read_if_contains {
                Some(value) => parse_string_seq_map(value, "read_if_contains")?,
                None => BTreeMap::new(),
            },
        };
        request.normalize_selectors()?;
        let arguments = args
            .map(exact_deferred_args)
            .transpose()?
            .unwrap_or_default();
        let heap = eval.heap();
        let copied_args = match args {
            Some(raw) => clone_json_value(heap, raw)?,
            None => Value::new_none(),
        };
        let mut fields = vec![
            ("key", heap.alloc_str(&request.key).to_value()),
            ("after", alloc_string_list(heap, &request.after)),
            ("after_any", Value::new_bool(request.after_any)),
            (
                "implementation",
                heap.alloc_str(&request.implementation).to_value(),
            ),
            ("promises", alloc_string_map(heap, &request.promises)),
            (
                "build_deps",
                alloc_string_list_map(heap, &request.build_deps),
            ),
            ("selectors", alloc_string_map(heap, &request.selectors)),
            ("args", copied_args),
            ("read", alloc_string_list_map(heap, &request.read)),
        ];
        if let Some(name) = &request.fallback {
            fields.push(("fallback", heap.alloc_str(name).to_value()));
        }
        if read_if_contains.is_some() {
            fields.push((
                "read_if_contains",
                alloc_string_list_map(heap, &request.read_if_contains),
            ));
        }
        if follow_directory_links {
            fields.push(("follow_directory_links", Value::new_bool(true)));
        }
        let declaration = heap.alloc(AllocDict(fields));
        with_store_mut(|store| {
            if let Some(store) = store.filter(|store| store.graph_expansion) {
                store
                    .captured_arguments
                    .entry(request.key)
                    .or_default()
                    .push(arguments);
            }
        });
        Ok(declaration)
    }
}

fn parse_string_seq(value: Value<'_>, field: &str) -> anyhow::Result<Vec<String>> {
    if let Some(list) = ListRef::from_value(value) {
        let mut out = Vec::with_capacity(list.len());
        for item in list.iter() {
            let text = item
                .unpack_str()
                .with_context(|| format!("defer_graph `{field}` entries must be strings"))?;
            out.push(text.to_string());
        }
        return Ok(out);
    }
    if let Some(tuple) = TupleRef::from_value(value) {
        let mut out = Vec::with_capacity(tuple.len());
        for item in tuple.iter() {
            let text = item
                .unpack_str()
                .with_context(|| format!("defer_graph `{field}` entries must be strings"))?;
            out.push(text.to_string());
        }
        return Ok(out);
    }
    anyhow::bail!("defer_graph `{field}` must be a list of strings")
}

fn parse_string_map(value: Value<'_>, field: &str) -> anyhow::Result<BTreeMap<String, String>> {
    let dict = DictRef::from_value(value)
        .with_context(|| format!("defer_graph `{field}` must be a dict"))?;
    let mut out = BTreeMap::new();
    for (k, v) in dict.iter() {
        let key = k
            .unpack_str()
            .with_context(|| format!("defer_graph `{field}` keys must be strings"))?;
        let val = v
            .unpack_str()
            .with_context(|| format!("defer_graph `{field}` values must be strings"))?;
        out.insert(key.to_string(), val.to_string());
    }
    Ok(out)
}

fn parse_string_seq_map(
    value: Value<'_>,
    field: &str,
) -> anyhow::Result<BTreeMap<String, Vec<String>>> {
    let dict = DictRef::from_value(value)
        .with_context(|| format!("defer_graph `{field}` must be a dict"))?;
    let mut out = BTreeMap::new();
    for (k, v) in dict.iter() {
        let key = k
            .unpack_str()
            .with_context(|| format!("defer_graph `{field}` keys must be strings"))?;
        let items = parse_string_seq(v, field)?;
        out.insert(key.to_string(), items);
    }
    Ok(out)
}

fn alloc_string_list<'v>(heap: Heap<'v>, items: &[String]) -> Value<'v> {
    let values = items
        .iter()
        .map(|item| heap.alloc_str(item).to_value())
        .collect::<Vec<_>>();
    heap.alloc(values)
}

fn alloc_string_map<'v>(heap: Heap<'v>, map: &BTreeMap<String, String>) -> Value<'v> {
    let pairs = map
        .iter()
        .map(|(k, v)| (heap.alloc_str(k).to_value(), heap.alloc_str(v).to_value()))
        .collect::<Vec<_>>();
    heap.alloc(AllocDict(pairs))
}

fn alloc_string_list_map<'v>(heap: Heap<'v>, map: &BTreeMap<String, Vec<String>>) -> Value<'v> {
    let pairs = map
        .iter()
        .map(|(k, v)| (heap.alloc_str(k).to_value(), alloc_string_list(heap, v)))
        .collect::<Vec<_>>();
    heap.alloc(AllocDict(pairs))
}
