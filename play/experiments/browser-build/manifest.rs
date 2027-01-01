use starlark::environment::Module;
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use std::cell::RefCell;
use wasm_bindgen::prelude::*;

#[path = "../../../crates/struo-frontend/src/starlark_manifest/depset.rs"]
mod depset;
#[allow(dead_code)]
#[path = "../../../crates/struo-frontend/src/starlark_manifest/environment.rs"]
mod environment;
#[path = "../../../crates/struo-frontend/src/starlark_manifest/glob.rs"]
mod glob;
#[allow(dead_code)]
#[path = "../../../crates/struo-frontend/src/starlark_manifest/native.rs"]
mod native;
#[path = "../../../crates/struo-frontend/src/starlark_manifest/select.rs"]
mod select;

pub(crate) mod modules {
    pub const MANIFEST_HELPER_SOURCES: &[&str] = &[];
    pub fn built_in_target_kind_names() -> impl Iterator<Item = &'static str> {
        ["genrule", "filegroup"].into_iter()
    }
}

mod loop_function {
    pub fn globals(_: &mut starlark::environment::GlobalsBuilder) {}
}

pub(crate) mod analysis {
    use anyhow::ensure;
    use glob::Pattern;
    use std::cell::RefCell;
    use std::path::Path;

    thread_local! {
        pub(super) static FILES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    pub fn expand_globs_with_excludes(
        _root: &Path,
        package: &str,
        include: &[String],
        exclude: &[String],
    ) -> anyhow::Result<Vec<String>> {
        ensure!(
            package.is_empty(),
            "Only the root package is available in this demo"
        );
        let patterns = |items: &[String]| {
            items
                .iter()
                .map(|s| Pattern::new(s.trim_start_matches("./")))
                .collect::<Result<Vec<_>, _>>()
        };
        let (include, exclude) = (patterns(include)?, patterns(exclude)?);
        Ok(FILES.with_borrow(|paths| {
            paths
                .iter()
                .filter(|p| {
                    include.iter().any(|g| g.matches(p)) && !exclude.iter().any(|g| g.matches(p))
                })
                .cloned()
                .collect()
        }))
    }
}

#[wasm_bindgen]
pub fn evaluate(source: String, paths: Vec<String>) -> Result<String, JsValue> {
    let dialect = Dialect {
        enable_top_level_stmt: true,
        enable_f_strings: true,
        ..Dialect::Standard
    };
    let ast = AstModule::parse("struo.star", source, &dialect).map_err(|e| e.to_string())?;
    if !ast.loads().is_empty() {
        return Err("This demo only loads the root struo.star".into());
    }
    let builtins = environment::BUILT_INS.as_ref().map_err(|e| e.to_string())?;
    analysis::FILES.set(paths);
    let recorder = environment::Recorder(RefCell::default());
    Module::with_temp_heap(|module| {
        module.import_public_symbols(builtins);
        let mut eval = Evaluator::new(&module);
        eval.extra = Some(&recorder);
        eval.set_max_callstack_size(64)
            .and_then(|()| eval.set_max_tick_count(100_000))
            .and_then(|()| eval.set_max_heap_size(8 * 1024 * 1024))
            .map_err(|e| e.to_string())?;
        eval.eval_module(ast, &environment::GLOBALS)
            .map_err(|e| e.to_string())?;
        Ok::<_, String>(())
    })?;
    let mut packages = recorder.0.into_inner().packages;
    let mut root = packages.remove("").ok_or("No targets declared")?;
    let targets = root
        .remove("target")
        .ok_or("Declare a genrule in struo.star")?;
    if !packages.is_empty() || !root.is_empty() {
        return Err("Only root targets are supported in this demo".into());
    }
    Ok(serde_json::to_string(&targets).map_err(|e| e.to_string())?)
}

#[wasm_bindgen]
pub fn analyze(request: String) -> Result<String, JsValue> {
    use starlark::environment::{GlobalsBuilder, LibraryExtension};

    let source = concat!(
        include_str!("host.star"),
        "\n",
        include_str!("../../../crates/struo-frontend/prelude/common.star"),
        "\n",
        include_str!("../../../crates/struo-frontend/prelude/general.star"),
        "\n",
        "analyze(json.decode(request))\n",
    );
    let ast = AstModule::parse("rules.star", source.to_owned(), &Dialect::Standard)
        .map_err(|e| e.to_string())?;
    let globals = GlobalsBuilder::extended_by(&[LibraryExtension::Json]).build();
    Module::with_temp_heap(|module| {
        module.set("request", module.heap().alloc(request));
        let mut eval = Evaluator::new(&module);
        eval.set_max_callstack_size(64)
            .and_then(|()| eval.set_max_tick_count(500_000))
            .and_then(|()| eval.set_max_heap_size(8 * 1024 * 1024))
            .map_err(|e| e.to_string())?;
        let result = eval.eval_module(ast, &globals).map_err(|e| e.to_string())?;
        result.to_json().map_err(|e| e.to_string().into())
    })
}
