//! Preludes that many tests run on, evaluated once for all of them.
//!
//! Evaluating every prelude file takes seconds, and the code a test appends
//! takes milliseconds.

use std::collections::HashSet;
use std::sync::LazyLock;

use starlark::environment::{FrozenModule, Module};
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use struo_frontend::analysis::globals_for_prelude;

struct Shared {
    source: String,
    evaluated: LazyLock<Evaluated>,
}

struct Evaluated {
    module: FrozenModule,
    names: Vec<String>,
}

macro_rules! shared {
    ($source:path) => {{
        static SHARED: LazyLock<Shared> = LazyLock::new(|| Shared {
            source: $source(),
            evaluated: LazyLock::new(|| evaluate($source())),
        });
        &SHARED
    }};
}

/// A source that starts with another comes before it.
static SHARED: [&LazyLock<Shared>; 6] = [
    shared!(super::macos_prelude_source),
    shared!(super::all_prelude_source),
    shared!(super::xcode_prelude_source),
    shared!(super::apple_prelude_source),
    shared!(super::react_native_prelude_source),
    shared!(super::android_prelude_source),
];

static GLOBALS: LazyLock<HashSet<String>> = LazyLock::new(|| {
    globals_for_prelude()
        .names()
        .map(|name| name.as_str().to_string())
        .collect()
});

fn evaluate(source: String) -> Evaluated {
    // The test that gets here first can have an active analysis store, which
    // belongs to its thread and must not see what the prelude does.
    std::thread::spawn(move || {
        Module::with_temp_heap(|module| {
            let ast = AstModule::parse("prelude.star", source, &Dialect::Standard).unwrap();
            Evaluator::new(&module)
                .eval_module(ast, &globals_for_prelude())
                .unwrap();
            let names = module
                .names_and_visibilities()
                .map(|(name, _)| name.as_str().to_string())
                .collect();
            Evaluated {
                module: module.freeze().unwrap(),
                names,
            }
        })
    })
    .join()
    .unwrap()
}

/// Evaluate `source` in `module`, reusing the prelude it starts with.
pub(super) fn eval_source(module: &Module<'_>, source: String) -> Result<(), String> {
    let shared = SHARED.iter().find_map(|shared| {
        let own = source.strip_prefix(shared.source.as_str())?;
        own.starts_with('\n').then_some((shared, own))
    });
    let own = shared.and_then(|(shared, own)| {
        let Evaluated {
            module: prelude,
            names,
        } = &*shared.evaluated;
        // Prelude functions call what a test defines under a name they use
        // only when both are evaluated as one module.
        let replaces = defined_names(own)
            .any(|name| GLOBALS.contains(name) || names.iter().any(|other| other == name));
        if replaces {
            return None;
        }
        for name in names {
            let (value, _) = prelude.get_any_visibility(name).unwrap();
            module.set(name, module.heap().access_owned_frozen_value(&value));
        }
        Some(own.to_string())
    });
    let ast = AstModule::parse("test.star", own.unwrap_or(source), &Dialect::Standard)
        .map_err(|error| format!("parse: {error:?}"))?;
    // The host primitives return inert values outside of an active analysis
    // store, so a prelude evaluates cleanly without one.
    Evaluator::new(module)
        .eval_module(ast, &globals_for_prelude())
        .map(|_| ())
        .map_err(|error| format!("eval: {error:?}"))
}

/// The names `source` binds at the top level. Text inside a multiline string
/// can add names that it does not bind.
fn defined_names(source: &str) -> impl Iterator<Item = &str> {
    source
        .lines()
        .filter(|line| !line.starts_with([' ', '\t', '#']))
        .flat_map(|line| {
            let bound = match line.strip_prefix("def ") {
                Some(definition) => definition.split('(').next(),
                None => line.split_once('=').map(|(names, _)| names),
            };
            bound.unwrap_or_default().split(',')
        })
        .map(|name| name.trim_matches(|c: char| !c.is_alphanumeric() && c != '_'))
}

#[test]
fn a_test_can_replace_what_a_prelude_function_calls() {
    let tool = |own: &str| {
        let prelude = super::all_prelude_source();
        super::eval_prelude_source_to_repr(format!(
            "{prelude}\n{own}result = _host_exe(\"tool\")\n"
        ))
        .unwrap()
    };
    for (os, expected) in [("windows", "tool.exe"), ("linux", "tool")] {
        let host = format!("def host_os():\n    return \"{os}\"\n");
        assert_eq!(tool(&host), expected);
    }
    let names = |own| defined_names(own).collect::<Vec<_>>();
    assert_eq!(names("def glob(patterns):\n    x = 1\n"), ["glob"]);
    assert_eq!(names("a, (b, _c) = f()\nd += 1\n"), ["a", "b", "_c", "d"]);
}
