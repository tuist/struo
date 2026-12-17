//! Bazel's `depset`: an immutable set built from direct items and other
//! depsets, flattened once by `to_list()` in the requested order.

use std::collections::HashSet;

use anyhow::{bail, Context};
use starlark::collections::SmallSet;
use starlark::environment::GlobalsBuilder;
use starlark::starlark_module;
use starlark::values::list::ListRef;
use starlark::values::tuple::TupleRef;
use starlark::values::{Heap, Value};

pub(super) use value::Depset;

const ORDERS: [&str; 4] = ["default", "postorder", "preorder", "topological"];

/// The items of a list, tuple, or `None`.
fn items<'v>(value: Option<Value<'v>>, argument: &str) -> anyhow::Result<Vec<Value<'v>>> {
    let Some(value) = value.filter(|value| !value.is_none()) else {
        return Ok(Vec::new());
    };
    ListRef::from_value(value)
        .map(|list| list.content().to_vec())
        .or_else(|| TupleRef::from_value(value).map(|tuple| tuple.content().to_vec()))
        .with_context(|| {
            format!(
                "depset({argument} = ...) takes a list, got `{}`",
                value.get_type()
            )
        })
}

#[starlark_module]
pub(super) fn globals(builder: &mut GlobalsBuilder) {
    /// A depset of `direct` items and the items of the `transitive` depsets.
    fn depset<'v>(
        direct: Option<Value<'v>>,
        #[starlark(default = "default")] order: &str,
        #[starlark(require = named)] transitive: Option<Value<'v>>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        if !ORDERS.contains(&order) {
            bail!(
                "depset(order = \"{order}\") is not an order; use one of {}",
                ORDERS.join(", ")
            );
        }
        let direct = items(direct, "direct")?;
        for item in &direct {
            item.get_hashed().map_err(|_| {
                anyhow::anyhow!(
                    "depset items must be hashable, got `{}`; use a tuple instead of a list",
                    item.get_type()
                )
            })?;
        }
        let transitive = items(transitive, "transitive")?;
        for child in &transitive {
            let child_order = Depset::from_value(*child)
                .with_context(|| {
                    format!(
                        "depset(transitive = ...) takes depsets, got `{}`",
                        child.get_type()
                    )
                })?
                .order
                .as_str();
            if order != "default" && child_order != "default" && child_order != order {
                bail!("depset(order = \"{order}\") cannot include a depset with order \"{child_order}\"");
            }
        }
        Ok(heap.alloc(Depset {
            order: order.to_owned(),
            direct,
            transitive,
        }))
    }
}

/// The items of `root` in its order, each once.
fn flatten<'v>(root: &value::DepsetGen<Value<'v>>) -> starlark::Result<Vec<Value<'v>>> {
    fn visit<'v>(
        node: &value::DepsetGen<Value<'v>>,
        reverse: bool,
        preorder: bool,
        seen: &mut HashSet<starlark::values::ValueIdentity<'v>>,
        out: &mut Vec<Value<'v>>,
    ) {
        let children = node
            .transitive
            .iter()
            .copied()
            .filter(|child| seen.insert(child.identity()));
        let children = children.collect::<Vec<_>>();
        let mut direct = node.direct.clone();
        let mut children = children;
        if reverse {
            direct.reverse();
            children.reverse();
        }
        if preorder {
            out.extend(&direct);
        }
        for child in children {
            if let Some(child) = Depset::from_value(child) {
                visit(child, reverse, preorder, seen, out);
            }
        }
        if !preorder {
            out.extend(direct);
        }
    }
    let topological = root.order == "topological";
    let mut walked = Vec::new();
    visit(
        root,
        topological,
        root.order == "preorder",
        &mut HashSet::new(),
        &mut walked,
    );
    let mut unique = SmallSet::new();
    for item in walked {
        unique.insert_hashed(item.get_hashed()?);
    }
    let mut items = unique.into_iter().collect::<Vec<_>>();
    if topological {
        items.reverse();
    }
    Ok(items)
}

// `ProvidesStaticType`, `Trace`, `Freeze`, and `starlark_complex_value!` expand
// to the `unsafe impl`s that register a Starlark value type.
#[allow(unsafe_code)]
mod value {
    use std::fmt;

    use allocative::Allocative;
    use anyhow::anyhow;
    use starlark::environment::{Methods, MethodsBuilder};
    use starlark::values::{
        starlark_value, Coerce, Freeze, Heap, NoSerialize, ProvidesStaticType,
        StarlarkPagablePanic, StarlarkValue, Trace, Value, ValueLike,
    };
    use starlark::{starlark_complex_value, starlark_module};

    #[derive(
        Debug,
        Coerce,
        Trace,
        Freeze,
        ProvidesStaticType,
        NoSerialize,
        Allocative,
        StarlarkPagablePanic,
    )]
    #[repr(C)]
    pub(in super::super) struct DepsetGen<V> {
        pub(super) order: String,
        pub(super) direct: Vec<V>,
        pub(super) transitive: Vec<V>,
    }

    starlark_complex_value!(pub(in super::super) Depset);

    impl<V> fmt::Display for DepsetGen<V> {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(formatter, "depset(order = \"{}\")", self.order)
        }
    }

    #[starlark_module]
    fn depset_methods(builder: &mut MethodsBuilder) {
        /// The items, each once, in the depset's order.
        fn to_list<'v>(this: Value<'v>, heap: Heap<'v>) -> anyhow::Result<Value<'v>> {
            let depset = Depset::from_value(this).ok_or_else(|| anyhow!("expected a depset"))?;
            let items = super::flatten(depset).map_err(|error| anyhow!("{error}"))?;
            Ok(heap.alloc(items))
        }
    }

    starlark::methods_static!(DEPSET_METHODS = depset_methods);

    #[starlark_value(type = "depset")]
    impl<'v, V: ValueLike<'v>> StarlarkValue<'v> for DepsetGen<V>
    where
        Self: ProvidesStaticType<'v>,
    {
        fn get_methods() -> Option<&'static Methods> {
            Some(DEPSET_METHODS.methods())
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::starlark_manifest::tests::{error, manifest, write};

    #[test]
    fn to_list_follows_the_order_and_keeps_each_item_once() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path(),
            "pkg/struo.star",
            r#"
base = depset(["a", "b"])
post = depset(["c", "a"], transitive = [base, base])
pre = depset(["x"], order = "preorder", transitive = [depset(["y", "x"], order = "preorder")])
bottom = depset(["b"], order = "topological")
left = depset(["l"], order = "topological", transitive = [bottom])
right = depset(["r"], order = "topological", transitive = [bottom])
top = depset(["t"], order = "topological", transitive = [left, right])
c_library(
    name = "t",
    post = post.to_list(),
    pre = pre.to_list(),
    topo = top.to_list(),
    kind_name = type(post),
    empty = depset().to_list(),
)
"#,
        );
        let attrs = manifest(temp.path(), "pkg")["target"][0]["attrs"].clone();
        let strings = |key: &str| {
            attrs[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item.as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(strings("post"), ["a", "b", "c"]);
        assert_eq!(strings("pre"), ["x", "y"]);
        assert_eq!(strings("topo"), ["t", "l", "r", "b"]);
        assert_eq!(attrs["kind_name"].as_str(), Some("depset"));
        assert!(strings("empty").is_empty());
    }

    #[test]
    fn invalid_depsets_name_the_problem() {
        let temp = tempfile::tempdir().unwrap();
        for (source, expected) in [
            ("depset([[1]])\n", "hashable"),
            ("depset([], order = \"random\")\n", "is not an order"),
            (
                "depset([], order = \"preorder\", transitive = [depset([], order = \"postorder\")])\n",
                "cannot include",
            ),
            ("depset([], transitive = [[\"a\"]])\n", "takes depsets"),
            (
                "c_library(name = \"t\", srcs = depset([\"a.c\"]))\n",
                "to_list()",
            ),
        ] {
            write(temp.path(), "pkg/struo.star", source);
            let message = error(temp.path(), "pkg");
            assert!(message.contains(expected), "{source}: {message}");
        }
    }
}
