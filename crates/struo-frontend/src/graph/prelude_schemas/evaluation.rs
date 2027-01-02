//! Evaluating a prelude source once to read everything it declares.

use std::borrow::Cow;
use std::sync::mpsc;

use starlark::environment::{Globals, Module};
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use starlark::values::Value;

use super::{target_kind_schemas_from_exports, PreludeExports, TargetKindSchemaSource};
use crate::modules::COMBINED_MODULE_PATH;

type Chunk = (&'static str, Cow<'static, str>);

/// Compiling deeply nested expressions recurses, and this runs on a thread
/// that does not get the main thread's stack.
pub(crate) const EVALUATOR_STACK_BYTES: usize = 16 * 1024 * 1024;

/// Evaluates on a thread of its own and returns as soon as the declarations
/// are read. Releasing a module that holds every prelude function takes a
/// noticeable share of the evaluation, and nothing waits on it.
pub(crate) fn evaluate_prelude_exports(source: &str) -> PreludeExports {
    let (sender, receiver) = mpsc::sync_channel(1);
    let chunks = crate::modules::prelude_source_chunks(source);
    let evaluator = std::thread::Builder::new()
        .name("struo-prelude".to_string())
        .stack_size(EVALUATOR_STACK_BYTES)
        .spawn(move || {
            evaluate_chunks(chunks, |exports| {
                let _ = sender.send(exports);
            });
        });
    let Ok(evaluator) = evaluator else {
        let mut evaluated = None;
        evaluate_chunks(crate::modules::prelude_source_chunks(source), |exports| {
            evaluated = Some(exports);
        });
        return evaluated.expect("prelude evaluation delivers a result");
    };
    match receiver.recv() {
        Ok(exports) => exports,
        Err(_) => match evaluator.join() {
            Err(panic) => std::panic::resume_unwind(panic),
            Ok(()) => unreachable!("prelude evaluation ended without a result"),
        },
    }
}

fn evaluate_chunks(chunks: Vec<Chunk>, deliver: impl FnOnce(PreludeExports)) {
    // Workspace extensions can call built-in helpers during evaluation. Only
    // try the projection for the unmodified built-in prelude.
    let declarations = chunks
        .iter()
        .map(|(path, source)| {
            let Cow::Borrowed(source) = source else {
                return None;
            };
            let (declarations, functions) = crate::modules::embedded_declarations(path, source)?;
            Some((*path, declarations, functions))
        })
        .collect::<Option<Vec<_>>>();
    if let Some(declarations) = declarations {
        let exports = Module::with_temp_heap(|module| {
            for (_, _, functions) in &declarations {
                for &name in *functions {
                    module.set(name, Value::new_none());
                }
            }
            let chunks = declarations
                .into_iter()
                .map(|(path, source, _)| (path, Cow::Borrowed(source)))
                .collect();
            evaluate_in(
                &module,
                &crate::analysis::globals_for_prelude(),
                chunks,
                false,
            )
        });
        if exports.target_kinds.is_ok() && exports.native_projects.is_ok() {
            tracing::debug!("evaluated built-in prelude declarations");
            deliver(exports);
            return;
        }
        tracing::trace!(
            error = ?exports.target_kinds.as_ref().err().or(exports.native_projects.as_ref().err()),
            "falling back to full prelude evaluation"
        );
    }
    Module::with_temp_heap(|module| {
        let globals = crate::analysis::globals_for_prelude();
        deliver(evaluate_in(&module, &globals, chunks, true));
    });
}

fn evaluate_in(
    module: &Module<'_>,
    globals: &Globals,
    chunks: Vec<Chunk>,
    register_functions: bool,
) -> PreludeExports {
    let mut built_in_target_kinds = None;
    let failed = |built_in_target_kinds, message: String| PreludeExports {
        built_in_target_kinds,
        target_kinds: Err(message.clone()),
        native_projects: Err(message),
    };
    // Built-in functions may reference helpers in a later source file, so
    // every function gets its slot before the first file is evaluated.
    if register_functions && chunks.len() > 1 {
        for (path, source) in &chunks {
            if *path == COMBINED_MODULE_PATH {
                continue;
            }
            if let Err(message) = register_function_names(path, source, module) {
                return failed(built_in_target_kinds, message);
            }
        }
    }
    let single_source = chunks.len() == 1;
    let mut eval = Evaluator::new(module);
    for (path, source) in chunks {
        if path == COMBINED_MODULE_PATH && single_source {
            built_in_target_kinds = Some(super::built_in_prelude_exports().target_kinds.clone());
            if let Err(error) = crate::modules::evaluate_source(module, path, &source) {
                return failed(built_in_target_kinds, error.to_string());
            }
            continue;
        }
        if path == COMBINED_MODULE_PATH {
            built_in_target_kinds = Some(target_kind_schemas_from_exports(
                &crate::modules::exported_target_kind_values(module),
                &TargetKindSchemaSource::built_in_prelude(),
            ));
        }
        let evaluated = AstModule::parse(path, source.into_owned(), &Dialect::Standard)
            .and_then(|ast| eval.eval_module(ast, globals));
        if let Err(error) = evaluated {
            return failed(built_in_target_kinds, format!("{error:?}"));
        }
    }
    drop(eval);
    let exported = crate::modules::exported_target_kind_values(module);
    let target_kinds = if exported.is_empty() {
        Err("no target kind symbols exported".to_string())
    } else {
        target_kind_schemas_from_exports(&exported, &TargetKindSchemaSource::built_in_prelude())
    };
    PreludeExports {
        built_in_target_kinds,
        target_kinds,
        native_projects: crate::native_project::native_project_schemas_from_module(module),
    }
}

/// A built-in file's function names were read when Struo was built. Any other
/// source is parsed for them here, without keeping its syntax tree.
fn register_function_names(path: &str, source: &str, module: &Module<'_>) -> Result<(), String> {
    if let Some(names) = crate::modules::embedded_function_names(path, source) {
        for name in names {
            module.set(name, Value::new_none());
        }
        return Ok(());
    }
    let ast = AstModule::parse(path, source.to_owned(), &Dialect::Standard)
        .map_err(|error| format!("{error:?}"))?;
    register_parsed_function_names(ast.statement(), module);
    Ok(())
}

fn register_parsed_function_names(statement: &starlark::syntax::ast::AstStmt, module: &Module<'_>) {
    use starlark::syntax::ast::Stmt;

    match &statement.node {
        Stmt::Def(def) => module.set(&def.name.node.ident, Value::new_none()),
        Stmt::Statements(statements) => {
            for statement in statements {
                register_parsed_function_names(statement, module);
            }
        }
        _ => {}
    }
}
