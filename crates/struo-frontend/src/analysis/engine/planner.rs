use std::collections::BTreeMap;

use serde_json::Value as JsonValue;
use starlark::eval::Evaluator;
use starlark::values::Value;

pub(super) fn check_artifacts(
    limits: &BTreeMap<String, u32>,
    artifacts: &BTreeMap<String, (String, String)>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        artifacts.len() == limits.len()
            && artifacts.iter().all(|(path, (_, text))| {
                limits
                    .get(path)
                    .is_some_and(|limit| text.len() <= *limit as usize)
            }),
        "action planner artifacts do not match declared paths and limits"
    );
    Ok(())
}

pub(super) fn invoke<'v>(
    eval: &mut Evaluator<'v, '_, '_>,
    callback: Value<'v>,
    mut context: JsonValue,
    artifacts: &BTreeMap<String, (String, String)>,
    convert: impl FnOnce(starlark::values::Heap<'v>, &JsonValue) -> Value<'v>,
) -> starlark::Result<Value<'v>> {
    if !artifacts.is_empty() {
        context["artifacts"] = JsonValue::Object(
            artifacts
                .iter()
                .map(|(path, (digest, text))| {
                    (
                        path.clone(),
                        serde_json::json!({"digest": digest, "text": text}),
                    )
                })
                .collect(),
        );
    }
    let context = convert(eval.heap(), &context);
    eval.eval_function(callback, &[context], &[])
}

pub(super) fn check_outputs(
    implementation: &str,
    outputs: &[String],
    nested: bool,
    produced: impl Fn(&String) -> bool,
) -> anyhow::Result<()> {
    anyhow::ensure!(!nested, "action planners cannot recursively expand actions");
    for output in outputs {
        anyhow::ensure!(
            produced(output),
            "action planner `{implementation}` did not declare promised output `{output}`"
        );
    }
    Ok(())
}
