use std::collections::BTreeSet;

use starlark::syntax::ast::{AstExpr, AstLiteral, Expr};
use starlark::syntax::{AstModule, Dialect};

use crate::{Error, Result};

pub(super) fn definitions(path: &str, source: &str) -> BTreeSet<String> {
    super::export_definitions::definitions(path, source)
        .unwrap_or_else(|error| panic!("built-in module `{path}` failed to parse: {error}"))
        .exports
}

fn parse(path: &str, source: &str) -> Result<AstModule> {
    AstModule::parse(path, source.to_owned(), &Dialect::Standard).map_err(|error| Error::Parse {
        path: path.to_owned(),
        message: error.to_string(),
    })
}

/// The string literals in a module. Resolvers and deferred graphs name the
/// kinds of the targets they create this way.
pub(super) fn strings(path: &str, source: &str) -> Result<BTreeSet<String>> {
    fn collect(expression: &AstExpr, found: &mut BTreeSet<String>) {
        if let Expr::Literal(AstLiteral::String(value)) = &expression.node {
            found.insert(value.node.clone());
        }
        expression.visit_expr(|child| collect(child, found));
    }
    let mut found = BTreeSet::new();
    parse(path, source)?
        .statement()
        .visit_expr(|expression| collect(expression, &mut found));
    Ok(found)
}

pub(super) fn references(path: &str, source: &str) -> Result<BTreeSet<String>> {
    let ast = parse(path, source)?;
    let mut names = BTreeSet::new();
    ast.statement()
        .visit_ident(|identifier| {
            names.insert(identifier.node.ident.clone());
            Ok::<_, std::convert::Infallible>(())
        })
        .expect("collecting identifiers is infallible");
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_public_top_level_exports_and_real_identifier_reads() {
        let source =
            "def helper(ctx):\n    return ctx\npublic_alias = helper\ndef _private():\n    pass\n";
        assert_eq!(
            definitions("builtin.star", source),
            BTreeSet::from(["helper".into(), "public_alias".into()])
        );
        let references = references(
            "workspace.star",
            "# ignored_export\ndef custom(ctx):\n    return helper(ctx, \"quoted_export\")\n",
        )
        .unwrap();
        assert!(references.contains("helper"));
        assert!(!references.contains("ignored_export"));
        assert!(!references.contains("quoted_export"));
    }
}
