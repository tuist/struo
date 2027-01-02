use std::collections::BTreeMap;

use starlark::environment::{GlobalsBuilder, LibraryExtension, Module};
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use wasm_bindgen::prelude::*;

#[path = "../../../crates/struo-frontend/src/analysis/engine/planner.rs"]
mod planner;

#[wasm_bindgen]
pub fn expand(digest: String, text: String) -> Result<String, JsValue> {
    let artifacts = BTreeMap::from([("scan.json".into(), (digest, text))]);
    let limits = BTreeMap::from([("scan.json".into(), 128)]);
    planner::check_artifacts(&limits, &artifacts).map_err(|e| e.to_string())?;
    let outputs = vec!["catalog.txt".to_owned()];
    let context = serde_json::json!({"inputs": ["scan.json"], "outputs": outputs, "args": {}});
    let ast = AstModule::parse(
        "catalog.star",
        include_str!("catalog.star").into(),
        &Dialect::Standard,
    )
    .map_err(|e| e.to_string())?;
    let globals = GlobalsBuilder::extended_by(&[LibraryExtension::Json]).build();
    Module::with_temp_heap(|module| {
        let mut eval = Evaluator::new(&module);
        eval.eval_module(ast, &globals).map_err(|e| e.to_string())?;
        let callback = module.get("finish").ok_or("Missing planner")?;
        planner::invoke(&mut eval, callback, context, &artifacts, |heap, value| {
            heap.alloc(value)
        })
        .map_err(|e| e.to_string())?;
        let actions = module
            .get("actions")
            .ok_or("Missing actions")?
            .to_json()
            .map_err(|e| e.to_string())?;
        let children: Vec<serde_json::Value> =
            serde_json::from_str(&actions).map_err(|e| e.to_string())?;
        planner::check_outputs(
            "finish",
            &outputs,
            children.iter().any(|a| a.get("expand_actions").is_some()),
            |path| {
                children
                    .iter()
                    .any(|a| a["outputs"][0].as_str() == Some(path))
            },
        )
        .map_err(|e| e.to_string())?;
        Ok(actions)
    })
}
