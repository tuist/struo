use starlark::environment::{FrozenModule, Module};
use starlark::eval::{Evaluator, ReturnFileLoader};
use starlark::syntax::{AstModule, Dialect};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use wasm_bindgen::prelude::*;

#[path = "../../../crates/struo-frontend/src/starlark_manifest/depset.rs"]
mod depset;
#[allow(dead_code)]
#[path = "../../../crates/struo-frontend/src/starlark_manifest/environment.rs"]
mod environment;
#[path = "../../../crates/struo-frontend/src/starlark_manifest/glob.rs"]
mod glob;
#[path = "../../../crates/struo-frontend/src/starlark_manifest/load_path.rs"]
mod load_path;
#[allow(dead_code)]
#[path = "../../../crates/struo-frontend/src/starlark_manifest/native.rs"]
mod native;
#[path = "../../../crates/struo-frontend/src/starlark_manifest/select.rs"]
mod select;

pub(crate) mod modules {
    pub const MANIFEST_HELPER_SOURCES: &[&str] = &[];
    pub fn built_in_target_kind_names() -> impl Iterator<Item = &'static str> {
        ["genrule", "filegroup", "alias", "c_library"].into_iter()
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
                    let matches = |g: &Pattern| g.matches_with(p, super::glob::MATCH);
                    include.iter().any(matches) && !exclude.iter().any(matches)
                })
                .cloned()
                .collect()
        }))
    }
}

fn load(
    file: &str,
    sources: &HashMap<String, String>,
    stack: &mut Vec<String>,
    cache: &mut HashMap<String, FrozenModule>,
    recorder: &environment::Recorder,
) -> Result<FrozenModule, String> {
    if let Some(module) = cache.get(file) {
        return Ok(module.clone());
    }
    if stack.iter().any(|p| p == file) {
        return Err(format!("load cycle: {} -> {file}", stack.join(" -> ")));
    }
    if stack.len() >= 16 {
        return Err("Module depth exceeds 16".into());
    }
    let source = sources
        .get(file)
        .ok_or_else(|| format!("Missing module: {file}"))?;
    let dialect = Dialect {
        enable_top_level_stmt: true,
        enable_f_strings: true,
        ..Dialect::Standard
    };
    let ast = AstModule::parse(file, source.clone(), &dialect).map_err(|e| e.to_string())?;
    stack.push(file.to_owned());
    let mut dependencies = HashMap::new();
    for import in ast.loads() {
        let path = load_path::resolve(file, import.module_id)?;
        dependencies.insert(
            import.module_id.to_owned(),
            load(&path, sources, stack, cache, recorder)?,
        );
    }
    stack.pop();
    let modules = dependencies
        .iter()
        .map(|(id, module)| (id.as_str(), module))
        .collect();
    let loader = ReturnFileLoader { modules: &modules };
    let builtins = environment::BUILT_INS.as_ref().map_err(|e| e.to_string())?;
    recorder.0.borrow_mut().loading = stack.len();
    let frozen = Module::with_temp_heap(|module| {
        module.import_public_symbols(builtins);
        let mut eval = Evaluator::new(&module);
        eval.set_loader(&loader);
        eval.extra = Some(recorder);
        eval.set_max_callstack_size(64)
            .and_then(|()| eval.set_max_tick_count(100_000))
            .and_then(|()| eval.set_max_heap_size(8 * 1024 * 1024))
            .map_err(|e| e.to_string())?;
        eval.eval_module(ast, &environment::GLOBALS)
            .map_err(|e| e.to_string())?;
        drop(eval);
        module.freeze().map_err(|e| format!("{e:?}"))
    })?;
    cache.insert(file.to_owned(), frozen.clone());
    Ok(frozen)
}

#[wasm_bindgen]
pub fn evaluate(
    source: String,
    mut paths: Vec<String>,
    modules: Option<String>,
) -> Result<String, JsValue> {
    let mut sources: HashMap<String, String> =
        serde_json::from_str(modules.as_deref().unwrap_or("{}")).map_err(|e| e.to_string())?;
    sources.insert("struo.star".into(), source);
    if sources.len() > 32
        || sources.values().map(String::len).sum::<usize>() > 131072
        || paths.len() > 256
    {
        return Err("Project exceeds the browser demo limits".into());
    }
    paths.extend(sources.keys().cloned());
    let mut dirs = BTreeSet::new();
    for path in &paths {
        let clean = path.strip_suffix('/').unwrap_or(path);
        if clean.is_empty()
            || clean.len() > 512
            || clean.contains(['\\', ':', '\0'])
            || clean
                .split('/')
                .any(|part| matches!(part, "" | "." | ".." | ".struo"))
        {
            return Err(format!("Invalid snapshot path: {path}").into());
        }
        for (i, _) in path.match_indices('/') {
            if path[..i]
                .split('/')
                .any(|p| p.starts_with(".struo-scratch-"))
            {
                break;
            }
            dirs.insert(path[..i].to_owned());
        }
    }
    paths.retain(|p| !p.ends_with('/') && !p.split('/').any(|s| s.starts_with(".struo-scratch-")));
    if paths.iter().any(|p| dirs.contains(p)) {
        return Err("Conflicting file and directory".into());
    }
    analysis::FILES.set(paths);
    let recorder = environment::Recorder(RefCell::new(environment::Record {
        hosted_directories: Some(dirs.into_iter().collect()),
        ..Default::default()
    }));
    load(
        "struo.star",
        &sources,
        &mut Vec::new(),
        &mut HashMap::new(),
        &recorder,
    )?;
    let mut packages = recorder.0.into_inner().packages;
    let mut root = packages.remove("").ok_or("No targets declared")?;
    let mut targets = root
        .remove("target")
        .ok_or("Declare a genrule in struo.star")?;
    if !packages.is_empty() || !root.is_empty() {
        return Err("Only root targets are supported in this demo".into());
    }
    for target in targets.as_array_mut().into_iter().flatten() {
        if let Some(srcs) = target.get_mut("srcs").and_then(toml::Value::as_array_mut) {
            let mut expanded = Vec::new();
            for item in srcs.drain(..) {
                match item.as_str() {
                    Some(pattern) if pattern.contains(['*', '?', '[']) => {
                        let files = analysis::expand_globs_with_excludes(
                            std::path::Path::new(""),
                            "",
                            &[pattern.to_owned()],
                            &[],
                        )
                        .map_err(|e| e.to_string())?;
                        expanded.extend(files.into_iter().map(toml::Value::String));
                    }
                    _ => expanded.push(item),
                }
            }
            *srcs = expanded;
        }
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
        include_str!("../../../crates/struo-frontend/prelude/llvm_ir.star"),
        "\n",
        include_str!("../../../crates/struo-frontend/prelude/c.star"),
        "\n",
        "analyze(json.decode(request))\n",
    );
    let ast = AstModule::parse("rules.star", source.to_owned(), &Dialect::Standard)
        .map_err(|e| e.to_string())?;
    let mut globals =
        GlobalsBuilder::extended_by(&[LibraryExtension::Json, LibraryExtension::StructType]);
    depset::globals(&mut globals);
    let globals = globals.build();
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
