use std::collections::BTreeSet;

use super::syntax::ast::{AssignTarget, AstExpr, AstStmt, Expr, ParameterP, Stmt};
use super::syntax::{AstModule, Dialect};

/// What one module source declares at its top level.
#[derive(Default)]
pub(crate) struct Definitions {
    /// Names other modules and the host may refer to.
    pub(crate) exports: BTreeSet<String>,
    /// Every function, private ones included.
    pub(crate) functions: BTreeSet<String>,
    pub(crate) function_bodies: Vec<FunctionBody>,
    pub(crate) top_level_calls: BTreeSet<String>,
    pub(crate) top_level_references: BTreeSet<String>,
}

#[allow(
    dead_code,
    reason = "only the build script generates declaration sources"
)]
pub(crate) struct FunctionBody {
    pub(crate) name: String,
    pub(crate) range: std::ops::Range<usize>,
    pub(crate) declaration_start: usize,
    pub(crate) trivial_signature: bool,
    pub(crate) calls: BTreeSet<String>,
    pub(crate) references: BTreeSet<String>,
}

fn trivial_default(expr: &AstExpr) -> bool {
    match &expr.node {
        Expr::Literal(_) => true,
        Expr::Identifier(name) => matches!(name.ident.as_str(), "None" | "True" | "False"),
        Expr::List(items) | Expr::Tuple(items) => items.iter().all(trivial_default),
        Expr::Dict(items) => items.is_empty(),
        _ => false,
    }
}

pub(crate) fn definitions(path: &str, source: &str) -> Result<Definitions, String> {
    fn collect(statement: &AstStmt, found: &mut Definitions) {
        let name = match &statement.node {
            Stmt::Def(definition) => {
                found.functions.insert(definition.name.node.ident.clone());
                let span = definition.body.span;
                let mut calls = BTreeSet::new();
                let mut references = BTreeSet::new();
                definition
                    .body
                    .visit_expr(|expr| collect_uses(expr, &mut calls, &mut references, |_| true));
                found.function_bodies.push(FunctionBody {
                    name: definition.name.node.ident.clone(),
                    range: span.begin().get() as usize..span.end().get() as usize,
                    declaration_start: statement.span.begin().get() as usize,
                    trivial_signature: definition.return_type.is_none()
                        && definition.params.iter().all(|param| match &param.node {
                            ParameterP::Normal(_, ty, default) => {
                                ty.is_none() && default.as_deref().is_none_or(trivial_default)
                            }
                            ParameterP::Args(_, ty) | ParameterP::KwArgs(_, ty) => ty.is_none(),
                            ParameterP::Slash | ParameterP::NoArgs => true,
                        }),
                    calls,
                    references,
                });
                Some(&definition.name.node.ident)
            }
            Stmt::Assign(assignment) => match &assignment.lhs.node {
                AssignTarget::Identifier(name) => Some(&name.node.ident),
                _ => None,
            },
            Stmt::Statements(statements) => {
                for statement in statements {
                    collect(statement, found);
                }
                None
            }
            _ => None,
        };
        if let Some(name) = name.filter(|name| !name.starts_with('_')) {
            found.exports.insert(name.clone());
        }
    }
    let ast = AstModule::parse(path, source.to_owned(), &Dialect::Standard)
        .map_err(|error| error.to_string())?;
    let mut found = Definitions::default();
    collect(ast.statement(), &mut found);
    ast.statement().visit_expr(|expr| {
        collect_uses(
            expr,
            &mut found.top_level_calls,
            &mut found.top_level_references,
            |offset| {
                let bodies = &found.function_bodies;
                let previous = bodies.partition_point(|body| body.range.end <= offset);
                !bodies
                    .get(previous)
                    .is_some_and(|body| body.range.contains(&offset))
            },
        );
    });
    Ok(found)
}

fn collect_uses(
    expr: &AstExpr,
    calls: &mut BTreeSet<String>,
    references: &mut BTreeSet<String>,
    include: impl Fn(usize) -> bool + Copy,
) {
    if include(expr.span.begin().get() as usize) {
        match &expr.node {
            Expr::Call(function, _) => {
                if let Expr::Identifier(name) = &function.node {
                    calls.insert(name.node.ident.clone());
                }
            }
            Expr::Identifier(name) => {
                references.insert(name.ident.clone());
            }
            _ => {}
        }
        expr.visit_expr(|child| collect_uses(child, calls, references, include));
    }
}
