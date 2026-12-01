use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::Value;

use crate::analysis::values::json_to_value;

#[starlark_module]
pub(super) fn deferred_graph_globals(builder: &mut GlobalsBuilder) {
    #[allow(clippy::too_many_arguments)]
    fn defer_graph<'v>(
        #[starlark(require = named)] key: &str,
        #[starlark(require = named)] after: Value<'v>,
        #[starlark(require = named, default = false)] after_any: bool,
        #[starlark(require = named)] implementation: &str,
        #[starlark(require = named)] promises: Value<'v>,
        #[starlark(require = named)] args: Option<Value<'v>>,
        #[starlark(require = named)] read: Option<Value<'v>>,
        #[starlark(require = named)] selectors: Option<Value<'v>>,
        #[starlark(require = named)] build_deps: Option<Value<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let value = serde_json::json!({
            "key": key,
            "after": after.to_json_value()?,
            "after_any": after_any,
            "implementation": implementation,
            "promises": promises.to_json_value()?,
            "args": args.map(starlark::values::Value::to_json_value).transpose()?,
            "read": read.map(starlark::values::Value::to_json_value).transpose()?.unwrap_or_else(|| serde_json::json!({})),
            "selectors": selectors.map(starlark::values::Value::to_json_value).transpose()?.unwrap_or_else(|| serde_json::json!({})),
            "build_deps": build_deps.map(starlark::values::Value::to_json_value).transpose()?.unwrap_or_else(|| serde_json::json!({})),
        });
        let mut request: crate::deferred_graph::DeferredGraph = serde_json::from_value(value)?;
        request.normalize_selectors()?;
        Ok(json_to_value(eval.heap(), &serde_json::to_value(request)?))
    }
}
