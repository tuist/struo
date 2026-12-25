//! Opaque paths inside toolchain roots, and the requirements that let an
//! action use them.
//!
//! Where a toolchain is installed differs between machines, so analysis never
//! sees it. A `toolchain_path` names a root of a `toolchain(...)`
//! instance and a path inside it, and renders as a placeholder that only the
//! toolchain guard on the executing host resolves.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{anyhow, bail, ensure, Result};
use serde_json::{Map, Value as JsonValue};
use starlark::environment::GlobalsBuilder;
use starlark::starlark_module;
use starlark::values::dict::{AllocDict, DictRef};
use starlark::values::tuple::UnpackTuple;
use starlark::values::{Heap, Value, ValueLike};
use struo_foundation::toolchain_guard::Root as GuardRoot;
use struo_foundation::toolchain_path::{
    is_toolchain_name, toolchain_root_marker, toolchain_roots, TOOLCHAIN_PLACEHOLDER_PREFIX,
};

use super::toolchain_facts::instance_record;
use crate::analysis::store::{
    analysis_active, with_store, DeclaredToolchainRequirement, DeclaredToolchainUse,
};
use crate::analysis::values::json_to_value;

pub(in crate::analysis) use value::{ToolchainArg, ToolchainPath, ToolchainRequirement};

const EXECUTION_IDENTITY_VERSION: &str = "struo.toolchain.execution.v1";

// `ProvidesStaticType` and `starlark_simple_value!` expand to the `unsafe impl`s
// that register a Starlark value type; nothing here is hand-written unsafe code.
#[allow(unsafe_code)]
mod value {
    use std::collections::BTreeSet;
    use std::fmt;

    use allocative::Allocative;
    use anyhow::anyhow;
    use starlark::environment::{Methods, MethodsBuilder};
    use starlark::starlark_module;
    use starlark::starlark_simple_value;
    use starlark::values::{
        starlark_value, Heap, NoSerialize, ProvidesStaticType, StarlarkPagablePanic, StarlarkValue,
        Value, ValueLike,
    };

    use crate::analysis::store::DeclaredToolchainRequirement;

    fn opaque(kind: &str, operation: &str) -> starlark::Error {
        starlark::Error::new_other(anyhow!(
            "{operation} is not supported on a {kind}; where the toolchain is installed is known only when the action runs. Pass the value in argv or env, combine it with toolchain_arg(template, *paths), or inspect it with toolchain_path_parts(value)"
        ))
    }

    /// A path inside one root of a toolchain instance.
    #[derive(
        Debug,
        Clone,
        PartialEq,
        Eq,
        PartialOrd,
        Ord,
        Hash,
        ProvidesStaticType,
        NoSerialize,
        Allocative,
        StarlarkPagablePanic,
    )]
    pub(in crate::analysis) struct ToolchainPath {
        pub(in crate::analysis) instance: String,
        pub(in crate::analysis) root: String,
        /// Root-relative and lexically normalized; empty for the root itself.
        pub(in crate::analysis) path: String,
    }

    starlark_simple_value!(ToolchainPath);

    impl ToolchainPath {
        /// The placeholder text the guard expands.
        pub(in crate::analysis) fn render(&self) -> String {
            let marker =
                struo_foundation::toolchain_path::toolchain_root_marker(&self.instance, &self.root);
            if self.path.is_empty() {
                marker
            } else {
                format!("{marker}/{}", self.path)
            }
        }
    }

    impl fmt::Display for ToolchainPath {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                f,
                "toolchain_path({:?}, {:?}, {:?})",
                self.instance, self.root, self.path
            )
        }
    }

    #[starlark_module]
    fn toolchain_path_methods(builder: &mut MethodsBuilder) {
        /// The containing directory, staying inside the root.
        fn parent<'v>(this: Value<'v>, heap: Heap<'v>) -> anyhow::Result<Value<'v>> {
            let path = this
                .downcast_ref::<ToolchainPath>()
                .ok_or_else(|| anyhow!("expected a toolchain_path"))?;
            anyhow::ensure!(
                !path.path.is_empty(),
                "{path} is its root and has no parent inside it"
            );
            Ok(heap.alloc(ToolchainPath {
                path: path
                    .path
                    .rsplit_once('/')
                    .map_or(String::new(), |(parent, _)| parent.to_string()),
                ..path.clone()
            }))
        }

        /// `relative` appended and normalized lexically inside the root.
        fn join<'v>(this: Value<'v>, relative: &str, heap: Heap<'v>) -> anyhow::Result<Value<'v>> {
            let path = this
                .downcast_ref::<ToolchainPath>()
                .ok_or_else(|| anyhow!("expected a toolchain_path"))?;
            anyhow::ensure!(
                !relative.starts_with('/'),
                "toolchain_path.join takes a relative path, got `{relative}`"
            );
            let joined = if path.path.is_empty() {
                relative.to_string()
            } else {
                format!("{}/{relative}", path.path)
            };
            Ok(heap.alloc(ToolchainPath {
                path: super::normalize(&joined)?,
                ..path.clone()
            }))
        }
    }

    starlark::methods_static!(TOOLCHAIN_PATH_METHODS = toolchain_path_methods);

    #[starlark_value(type = "toolchain_path")]
    impl<'v> StarlarkValue<'v> for ToolchainPath {
        fn get_methods() -> Option<&'static Methods> {
            Some(TOOLCHAIN_PATH_METHODS.methods())
        }

        fn equals(&self, other: Value<'v>) -> starlark::Result<bool> {
            Ok(other.downcast_ref::<Self>() == Some(self))
        }

        fn compare(&self, other: Value<'v>) -> starlark::Result<std::cmp::Ordering> {
            other
                .downcast_ref::<Self>()
                .map(|other| self.cmp(other))
                .ok_or_else(|| opaque("toolchain_path", "comparing with another type"))
        }

        fn write_hash(
            &self,
            hasher: &mut starlark::collections::StarlarkHasher,
        ) -> starlark::Result<()> {
            std::hash::Hash::hash(self, hasher);
            Ok(())
        }

        fn is_in(&self, _other: Value<'v>) -> starlark::Result<bool> {
            Err(opaque("toolchain_path", "`in`"))
        }

        fn add(&self, _rhs: Value<'v>, _heap: Heap<'v>) -> Option<starlark::Result<Value<'v>>> {
            Some(Err(opaque("toolchain_path", "`+`")))
        }

        fn radd(&self, _lhs: Value<'v>, _heap: Heap<'v>) -> Option<starlark::Result<Value<'v>>> {
            Some(Err(opaque("toolchain_path", "`+`")))
        }

        fn percent(&self, _other: Value<'v>, _heap: Heap<'v>) -> starlark::Result<Value<'v>> {
            Err(opaque("toolchain_path", "`%`"))
        }

        fn length(&self) -> starlark::Result<i32> {
            Err(opaque("toolchain_path", "len()"))
        }
    }

    /// One argument that embeds toolchain paths in literal text.
    #[derive(
        Debug,
        Clone,
        PartialEq,
        Eq,
        Hash,
        ProvidesStaticType,
        NoSerialize,
        Allocative,
        StarlarkPagablePanic,
    )]
    pub(in crate::analysis) struct ToolchainArg {
        pub(in crate::analysis) text: String,
    }

    starlark_simple_value!(ToolchainArg);

    impl fmt::Display for ToolchainArg {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "toolchain_arg({:?})", self.text)
        }
    }

    #[starlark_value(type = "toolchain_arg")]
    impl<'v> StarlarkValue<'v> for ToolchainArg {
        fn equals(&self, other: Value<'v>) -> starlark::Result<bool> {
            Ok(other.downcast_ref::<Self>() == Some(self))
        }

        fn write_hash(
            &self,
            hasher: &mut starlark::collections::StarlarkHasher,
        ) -> starlark::Result<()> {
            std::hash::Hash::hash(self, hasher);
            Ok(())
        }

        fn is_in(&self, _other: Value<'v>) -> starlark::Result<bool> {
            Err(opaque("toolchain_arg", "`in`"))
        }

        fn add(&self, _rhs: Value<'v>, _heap: Heap<'v>) -> Option<starlark::Result<Value<'v>>> {
            Some(Err(opaque("toolchain_arg", "`+`")))
        }

        fn radd(&self, _lhs: Value<'v>, _heap: Heap<'v>) -> Option<starlark::Result<Value<'v>>> {
            Some(Err(opaque("toolchain_arg", "`+`")))
        }

        fn length(&self) -> starlark::Result<i32> {
            Err(opaque("toolchain_arg", "len()"))
        }
    }

    /// A checked toolchain instance an action runs against.
    #[derive(Debug, Clone, ProvidesStaticType, NoSerialize, Allocative, StarlarkPagablePanic)]
    pub(in crate::analysis) struct ToolchainRequirement {
        #[allocative(skip)]
        pub(in crate::analysis) declared: DeclaredToolchainRequirement,
        /// `(instance, root)` pairs the action may name in placeholders.
        #[allocative(skip)]
        pub(in crate::analysis) roots: BTreeSet<(String, String)>,
    }

    starlark_simple_value!(ToolchainRequirement);

    impl fmt::Display for ToolchainRequirement {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                f,
                "toolchain_requirement({:?}, {:?}, {:?}, identity = {:?})",
                self.declared.instance,
                self.declared.platform,
                self.declared.components,
                self.declared.identity
            )
        }
    }

    #[starlark_value(type = "toolchain_requirement")]
    impl<'v> StarlarkValue<'v> for ToolchainRequirement {
        fn equals(&self, other: Value<'v>) -> starlark::Result<bool> {
            Ok(other
                .downcast_ref::<Self>()
                .is_some_and(|other| other.declared == self.declared))
        }
    }
}

#[starlark_module]
pub(super) fn toolchain_path_globals(builder: &mut GlobalsBuilder) {
    /// An opaque path inside root `root` of toolchain instance `instance`.
    /// `path` is root-relative and must be covered by the evidence the
    /// instance's committed facts record lists for that root.
    fn toolchain_path<'v>(
        instance: &str,
        root: &str,
        path: &str,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let value = ToolchainPath {
            instance: checked_name(instance, "instance")?,
            root: checked_name(root, "root")?,
            path: normalize(path)?,
        };
        if analysis_active() {
            let record = instance_record(&workspace_root()?, instance)?;
            check_covered(&record, &value)?;
        }
        Ok(heap.alloc(value))
    }

    /// Whether `value` is a `toolchain_path`.
    #[allow(clippy::unnecessary_wraps)]
    fn is_toolchain_path(value: Value<'_>) -> anyhow::Result<bool> {
        Ok(value.downcast_ref::<ToolchainPath>().is_some())
    }

    /// The placeholder text of a `toolchain_path` or `toolchain_arg`, for
    /// code that builds arguments by string expansion, such as build
    /// settings. `run_action` accepts the text in `argv`, `env` and argument
    /// files and checks every path in it against the evidence; host reads
    /// reject it, because where the toolchain is installed is unknown during
    /// analysis.
    fn toolchain_text(value: Value<'_>) -> anyhow::Result<String> {
        if let Some(path) = value.downcast_ref::<ToolchainPath>() {
            return Ok(path.render());
        }
        if let Some(arg) = value.downcast_ref::<ToolchainArg>() {
            return Ok(arg.text.clone());
        }
        bail!(
            "toolchain_text expects a toolchain_path or toolchain_arg, got `{}`",
            value.get_type()
        )
    }

    /// `(instance, root, path)` of a `toolchain_path`. The path is
    /// root-relative, so it never names where the toolchain is installed.
    fn toolchain_path_parts<'v>(value: Value<'v>, heap: Heap<'v>) -> anyhow::Result<Value<'v>> {
        let path = value.downcast_ref::<ToolchainPath>().ok_or_else(|| {
            anyhow!(
                "toolchain_path_parts expects a toolchain_path, got `{}`",
                value.get_type()
            )
        })?;
        Ok(heap.alloc((
            path.instance.as_str(),
            path.root.as_str(),
            path.path.as_str(),
        )))
    }

    /// One argument with each `{}` in `template` replaced by a
    /// `toolchain_path`, such as `toolchain_arg("-I{}", include)`.
    fn toolchain_arg<'v>(
        template: &str,
        #[starlark(args)] values: UnpackTuple<Value<'v>>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        ensure!(
            !template.contains(TOOLCHAIN_PLACEHOLDER_PREFIX),
            "toolchain_arg template must not contain toolchain placeholder text"
        );
        let pieces: Vec<&str> = template.split("{}").collect();
        ensure!(
            pieces.len() == values.items.len() + 1,
            "toolchain_arg template has {} `{{}}` placeholders but received {} paths",
            pieces.len() - 1,
            values.items.len()
        );
        let mut text = pieces[0].to_string();
        for (value, piece) in values.items.iter().zip(&pieces[1..]) {
            let path = value.downcast_ref::<ToolchainPath>().ok_or_else(|| {
                anyhow!(
                    "toolchain_arg takes toolchain_path values, got `{}`; put literal text in the template",
                    value.get_type()
                )
            })?;
            text.push_str(&path.render());
            text.push_str(piece);
        }
        Ok(heap.alloc(ToolchainArg { text }))
    }

    /// A requirement for `run_action(requires_toolchain = [...])`: the
    /// action runs on `platform` against instance `instance`, using the
    /// listed `components` (`[]` for none). `identity = "values"` also keys
    /// the action on the checked selector values of the executing host.
    fn toolchain_requirement<'v>(
        instance: &str,
        platform: &str,
        components: Value<'v>,
        #[starlark(require = named, default = "evidence")] identity: &str,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        ensure!(
            matches!(identity, "evidence" | "values"),
            "toolchain_requirement identity must be \"evidence\" or \"values\", got `{identity}`"
        );
        let components = crate::analysis::values::unpack_string_list(components, "components")?;
        let unique: BTreeSet<_> = components.iter().collect();
        ensure!(
            unique.len() == components.len(),
            "toolchain_requirement components must be distinct"
        );
        let requirement = if analysis_active() {
            resolve_requirement(
                &workspace_root()?,
                instance,
                platform,
                &components,
                identity,
            )?
        } else {
            ToolchainRequirement {
                declared: DeclaredToolchainRequirement {
                    instance: instance.to_string(),
                    platform: platform.to_string(),
                    components,
                    identity: identity.to_string(),
                    execution_identity: String::new(),
                    action_env: BTreeMap::new(),
                    guard_roots: Vec::new(),
                },
                roots: BTreeSet::new(),
            }
        };
        Ok(heap.alloc(requirement))
    }
}

fn workspace_root() -> Result<std::path::PathBuf> {
    with_store(|store| {
        store
            .map(|store| store.workspace_root.clone())
            .ok_or_else(|| anyhow!("toolchain paths resolve only during analysis"))
    })
}

fn checked_name(name: &str, field: &str) -> Result<String> {
    ensure!(
        is_toolchain_name(name),
        "toolchain {field} `{name}` must use ASCII letters, digits, `-`, `_` or `.`"
    );
    Ok(name.to_string())
}

/// Normalize a root-relative path lexically, rejecting any that leaves its
/// root or is absolute.
fn normalize(path: &str) -> Result<String> {
    ensure!(
        !path.starts_with('/') && !path.contains('\\') && !path.contains('\0'),
        "toolchain paths are relative to their root, got `{path}`"
    );
    ensure!(
        !path.contains(TOOLCHAIN_PLACEHOLDER_PREFIX),
        "toolchain paths must not contain placeholder text"
    );
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts
                    .pop()
                    .ok_or_else(|| anyhow!("toolchain path `{path}` leaves its root"))?;
            }
            part => parts.push(part),
        }
    }
    Ok(parts.join("/"))
}

fn object(value: Option<&JsonValue>) -> Option<&Map<String, JsonValue>> {
    value.and_then(JsonValue::as_object)
}

fn variants(record: &Map<String, JsonValue>) -> impl Iterator<Item = &Map<String, JsonValue>> {
    object(record.get("variants"))
        .into_iter()
        .flat_map(|variants| variants.values().filter_map(JsonValue::as_object))
}

/// The variant itself and each of its components, each with its own roots
/// and evidence.
fn scopes(variant: &Map<String, JsonValue>) -> impl Iterator<Item = &Map<String, JsonValue>> {
    std::iter::once(variant).chain(
        object(variant.get("components"))
            .into_iter()
            .flat_map(|components| components.values().filter_map(JsonValue::as_object)),
    )
}

fn root_names(scope: &Map<String, JsonValue>) -> impl Iterator<Item = &String> {
    object(scope.get("roots"))
        .into_iter()
        .flat_map(|roots| roots.keys())
}

fn check_covered(record: &Map<String, JsonValue>, value: &ToolchainPath) -> Result<()> {
    let mut known_root = false;
    for scope in variants(record).flat_map(scopes) {
        known_root |= root_names(scope).any(|root| *root == value.root);
        let entries = object(scope.get("evidence"))
            .and_then(|evidence| evidence.get("entries"))
            .and_then(JsonValue::as_array);
        for entry in entries.into_iter().flatten() {
            if entry.get("root").and_then(JsonValue::as_str) == Some(value.root.as_str())
                && covers(entry, &value.path)
            {
                return Ok(());
            }
        }
    }
    if !known_root {
        bail!(
            "toolchain instance `{}` has no root `{}` in its facts record",
            value.instance,
            value.root
        );
    }
    bail!(
        "toolchain path `{}` in root `{}` of `{}` is not covered by the evidence of its facts record, so the guard could not check what it names; use a path the family's evidence lists",
        value.path,
        value.root,
        value.instance
    )
}

/// Whether evidence entry `entry` covers `path`: the path is the entry, lies
/// inside a tree entry, matches a glob entry, or is a directory above one.
fn covers(entry: &JsonValue, path: &str) -> bool {
    let Some(listed) = entry.get("path").and_then(JsonValue::as_str) else {
        return false;
    };
    let above = |listed: &str| path.is_empty() || listed.starts_with(&format!("{path}/"));
    match entry.get("kind").and_then(JsonValue::as_str) {
        Some("file") => listed == path || above(listed),
        Some("tree") => {
            listed.is_empty()
                || listed == path
                || path.starts_with(&format!("{listed}/"))
                || above(listed)
        }
        Some("glob") => {
            let fixed: Vec<&str> = listed
                .split('/')
                .take_while(|part| !part.contains(['*', '?', '[']))
                .collect();
            glob::Pattern::new(listed).is_ok_and(|pattern| {
                pattern.matches_with(
                    path,
                    glob::MatchOptions {
                        case_sensitive: true,
                        require_literal_separator: true,
                        require_literal_leading_dot: false,
                    },
                )
            }) || above(&fixed.join("/"))
                || fixed.join("/") == path
        }
        _ => false,
    }
}

fn resolve_requirement(
    root: &std::path::Path,
    instance: &str,
    platform: &str,
    components: &[String],
    identity: &str,
) -> Result<ToolchainRequirement> {
    let mut roots = BTreeMap::new();
    let mut action_env = BTreeMap::new();
    let mut visiting = Vec::new();
    let execution_identity = execution_identity(
        root,
        instance,
        platform,
        components,
        &mut roots,
        &mut action_env,
        &mut visiting,
    )?;
    let execution_identity = if identity == "values" {
        digest(&serde_json::json!([execution_identity, "values"]))
    } else {
        execution_identity
    };
    Ok(ToolchainRequirement {
        declared: DeclaredToolchainRequirement {
            instance: instance.to_string(),
            platform: platform.to_string(),
            components: components.to_vec(),
            identity: identity.to_string(),
            execution_identity,
            action_env,
            guard_roots: roots.values().cloned().collect(),
        },
        roots: roots.into_keys().collect(),
    })
}

/// The execution identity of `instance` on `platform`, collecting the roots
/// the action may name and the environment the guard applies.
fn execution_identity(
    workspace: &std::path::Path,
    instance: &str,
    platform: &str,
    components: &[String],
    roots: &mut BTreeMap<(String, String), GuardRoot>,
    action_env: &mut BTreeMap<String, Option<String>>,
    visiting: &mut Vec<String>,
) -> Result<String> {
    ensure!(
        !visiting.iter().any(|name| name == instance),
        "toolchain instances depend on each other in a cycle: {} -> {instance}",
        visiting.join(" -> ")
    );
    visiting.push(instance.to_string());
    let record = instance_record(workspace, instance)?;
    let stale = |reason: String| {
        anyhow!(
            "toolchain_facts_stale: the facts record of `{instance}` {reason}; run `struo edit refresh-toolchain-facts {instance}` on a machine with the toolchain"
        )
    };
    let platforms = record.get("platforms").and_then(JsonValue::as_array);
    ensure!(
        platforms.is_some_and(|list| list.iter().any(|item| item == platform)),
        "toolchain instance `{instance}` does not list platform `{platform}`; add it to `platforms` in `toolchain(name = \"{instance}\")` and refresh its facts"
    );
    let variant = object(record.get("variants"))
        .and_then(|variants| object(variants.get(platform)))
        .ok_or_else(|| stale(format!("has no `{platform}` variant")))?;
    let mut evidence = |scope: &Map<String, JsonValue>, what: &str| -> Result<(String, String)> {
        let scope_roots = crate::toolchain_record::scope_guard_roots(instance, scope)
            .map_err(|reason| stale(format!("{reason} for {what}")))?;
        for root in scope_roots {
            roots.insert((root.instance.clone(), root.root.clone()), root);
        }
        let field = |name: &str| {
            object(scope.get("evidence"))
                .and_then(|evidence| evidence.get(name))
                .and_then(JsonValue::as_str)
                .map_or_else(String::new, str::to_string)
        };
        Ok((field("format"), field("digest")))
    };
    let (format, variant_digest) = evidence(variant, &format!("`{platform}`"))?;
    let mut component_digests = BTreeMap::new();
    for component in components {
        let scope = object(variant.get("components"))
            .and_then(|all| object(all.get(component)))
            .ok_or_else(|| {
                anyhow!(
                    "toolchain instance `{instance}` has no component `{component}` on `{platform}`; list it in `components` of `toolchain(name = \"{instance}\")` and refresh its facts"
                )
            })?;
        component_digests.insert(
            component.clone(),
            evidence(scope, &format!("component `{component}`"))?.1,
        );
    }
    let own_env = render_action_env(instance, platform, variant, roots)?;
    for (name, value) in &own_env {
        if let Some(existing) = action_env.insert(name.clone(), value.clone()) {
            ensure!(
                existing == *value,
                "toolchain instances set action_env `{name}` differently; only one instance an action requires may set it"
            );
        }
    }
    let mut dependencies = Vec::new();
    for dependency in record
        .get("depends_on")
        .and_then(JsonValue::as_array)
        .into_iter()
        .flatten()
    {
        let dependency = dependency
            .as_str()
            .ok_or_else(|| stale("has a `depends_on` entry that is not a name".into()))?;
        dependencies.push(execution_identity(
            workspace,
            dependency,
            platform,
            &[],
            roots,
            action_env,
            visiting,
        )?);
    }
    dependencies.sort();
    visiting.pop();
    Ok(digest(&serde_json::json!([
        EXECUTION_IDENTITY_VERSION,
        record.get("family"),
        format,
        variant_digest,
        own_env,
        component_digests,
        dependencies,
    ])))
}

/// The record's `action_env` for `platform`, with each root-relative entry
/// spelled as a placeholder and joined with the platform's path separator.
fn render_action_env(
    instance: &str,
    platform: &str,
    variant: &Map<String, JsonValue>,
    roots: &BTreeMap<(String, String), GuardRoot>,
) -> Result<BTreeMap<String, Option<String>>> {
    let separator = if platform.starts_with("windows-") {
        ";"
    } else {
        ":"
    };
    let mut own_env = BTreeMap::new();
    for (name, value) in object(variant.get("action_env")).into_iter().flatten() {
        let rendered = match value {
            JsonValue::Null => None,
            JsonValue::Array(entries) => Some(
                entries
                    .iter()
                    .map(|entry| {
                        let root = entry.get("root").and_then(JsonValue::as_str).unwrap_or("");
                        ensure!(
                            roots.contains_key(&(instance.to_string(), root.to_string())),
                            "action_env `{name}` of `{instance}` names root `{root}`, which this requirement does not include"
                        );
                        Ok(ToolchainPath {
                            instance: instance.to_string(),
                            root: root.to_string(),
                            path: normalize(
                                entry.get("path").and_then(JsonValue::as_str).unwrap_or(""),
                            )?,
                        }
                        .render())
                    })
                    .collect::<Result<Vec<_>>>()?
                    .join(separator),
            ),
            _ => bail!(
                "toolchain_facts_stale: the facts record of `{instance}` has an invalid action_env `{name}`; run `struo edit refresh-toolchain-facts {instance}` on a machine with the toolchain"
            ),
        };
        own_env.insert(name.clone(), rendered);
    }
    Ok(own_env)
}

fn digest(value: &JsonValue) -> String {
    crate::toolchain_record::canonical_sha256(value)
}

/// The command text of a value in `argv` or `env`: a string, which may hold
/// placeholder text that `declared_use` checks, or an opaque toolchain value.
pub(super) fn command_text(value: Value<'_>, field: &str) -> Result<Option<String>> {
    if let Some(text) = value.unpack_str() {
        toolchain_roots(text).map_err(|message| anyhow!("`{field}` {message}"))?;
        return Ok(Some(text.to_string()));
    }
    if let Some(path) = value.downcast_ref::<ToolchainPath>() {
        return Ok(Some(path.render()));
    }
    Ok(value
        .downcast_ref::<ToolchainArg>()
        .map(|arg| arg.text.clone()))
}

/// Fail when a host read or host command gets toolchain placeholder text.
/// Where a toolchain is installed is known only when an action runs, so
/// reading the text on the analysis host would silently look somewhere else.
pub(in crate::analysis) fn reject_toolchain_text<'a>(
    caller: &str,
    values: impl IntoIterator<Item = &'a str>,
) -> Result<()> {
    if let Some(text) = values
        .into_iter()
        .find(|text| text.contains(TOOLCHAIN_PLACEHOLDER_PREFIX))
    {
        bail!(
            "{caller} got `{text}`, which names a path inside a toolchain root; where the toolchain is installed is known only when an action runs, so analysis cannot read it. Read the instance's facts with toolchain_facts, or pass the path to run_action"
        );
    }
    Ok(())
}

/// Characters that end the root-relative path after a placeholder in
/// command text.
const PATH_DELIMITERS: &[char] = &[':', ';', ',', '=', '#', '"', '\'', '(', ')', '{', '}', '\0'];

/// Every toolchain path that command text names: each placeholder with the
/// root-relative path after it, up to whitespace or a delimiter.
fn text_paths(text: &str) -> Result<Vec<ToolchainPath>> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(TOOLCHAIN_PLACEHOLDER_PREFIX) {
        rest = &rest[start + TOOLCHAIN_PLACEHOLDER_PREFIX.len()..];
        let end = rest
            .find("}}")
            .ok_or("unterminated toolchain path placeholder")
            .map_err(|message| anyhow!(message))?;
        let (instance, root) = rest[..end]
            .split_once(':')
            .ok_or_else(|| anyhow!("invalid toolchain path placeholder `{}`", &rest[..end]))?;
        rest = &rest[end + 2..];
        let path = match rest.strip_prefix('/') {
            Some(after) => {
                let len = after
                    .find(|c: char| c.is_whitespace() || PATH_DELIMITERS.contains(&c))
                    .unwrap_or(after.len());
                let path = &after[..len];
                rest = &after[len..];
                path
            }
            None => "",
        };
        found.push(ToolchainPath {
            instance: checked_name(instance, "instance")?,
            root: checked_name(root, "root")?,
            path: normalize(path)?,
        });
    }
    Ok(found)
}

/// Unpack `run_action(env = ...)`, whose values may be toolchain values.
pub(super) fn unpack_action_env(value: Value<'_>) -> Result<BTreeMap<String, String>> {
    let dict = DictRef::from_value(value)
        .ok_or_else(|| anyhow!("expected `env` to be a dict, got `{}`", value.get_type()))?;
    let mut env = BTreeMap::new();
    for (key, item) in dict.iter() {
        let key = key.unpack_str().ok_or_else(|| {
            anyhow!(
                "expected `env` keys to be strings, got `{}`",
                key.get_type()
            )
        })?;
        let text = command_text(item, "env")?.ok_or_else(|| {
            anyhow!(
                "expected `env` values to be strings or toolchain paths, got `{}`",
                item.get_type()
            )
        })?;
        env.insert(key.to_string(), text);
    }
    Ok(env)
}

/// Validate the toolchain declarations of one command and return what the
/// action records, or `None` when it uses no toolchain.
///
/// `argv` is the declared list, checked item by item without flattening
/// shared sets; `command` yields every argument, including argument files,
/// and is only consumed when the action requires a toolchain.
#[allow(clippy::too_many_lines)]
pub(super) fn declared_use(
    requirements: Option<Value<'_>>,
    relocatable: bool,
    normalize_roots: Vec<String>,
    argv: Value<'_>,
    command: impl FnOnce() -> Vec<String>,
    env: &BTreeMap<String, String>,
    outputs: &[String],
) -> Result<Option<DeclaredToolchainUse>> {
    let requirements: Vec<ToolchainRequirement> = match requirements.filter(|v| !v.is_none()) {
        None => Vec::new(),
        Some(value) => {
            let list = starlark::values::list::ListRef::from_value(value).ok_or_else(|| {
                anyhow!(
                    "expected `requires_toolchain` to be a list of toolchain_requirement values"
                )
            })?;
            list.iter()
                .map(|item| {
                    item.downcast_ref::<ToolchainRequirement>()
                        .cloned()
                        .ok_or_else(|| {
                            anyhow!(
                                "expected `requires_toolchain` entries to be toolchain_requirement values, got `{}`",
                                item.get_type()
                            )
                        })
                })
                .collect::<Result<_>>()?
        }
    };
    if requirements.is_empty() {
        let direct = starlark::values::list::ListRef::from_value(argv)
            .into_iter()
            .flat_map(|list| list.iter().collect::<Vec<_>>())
            .filter_map(|item| command_text(item, "argv").ok().flatten());
        for text in direct.chain(env.values().cloned()) {
            if let Some((instance, root)) = toolchain_roots(&text)
                .map_err(|message| anyhow!(message))?
                .first()
            {
                bail!(
                    "this action names root `{root}` of toolchain `{instance}` but does not require it; add requires_toolchain = [toolchain_requirement(\"{instance}\", <platform>, [<components>])]"
                );
            }
        }
        ensure!(
            !relocatable && normalize_roots.is_empty(),
            "relocatable and normalize_roots require requires_toolchain"
        );
        return Ok(None);
    }
    let platform = &requirements[0].declared.platform;
    let mut instances = BTreeSet::new();
    let mut allowed = BTreeSet::new();
    let mut guarded_env = BTreeMap::new();
    for requirement in &requirements {
        ensure!(
            requirement.declared.platform == *platform,
            "requires_toolchain entries must name one execution platform, got `{platform}` and `{}`",
            requirement.declared.platform
        );
        ensure!(
            instances.insert(&requirement.declared.instance),
            "requires_toolchain names `{}` twice",
            requirement.declared.instance
        );
        allowed.extend(requirement.roots.iter().cloned());
        for (name, value) in &requirement.declared.action_env {
            if let Some(existing) = guarded_env.insert(name, value) {
                ensure!(
                    existing == value,
                    "required toolchains set action_env `{name}` differently"
                );
            }
        }
    }
    let mut used = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for text in command().iter().chain(env.values()) {
        for path in text_paths(text)? {
            used.insert((path.instance.clone(), path.root.clone()));
            paths.insert(path);
        }
    }
    if let Some((instance, root)) = used.iter().find(|used| !allowed.contains(*used)) {
        bail!(
            "this action names root `{root}` of toolchain `{instance}`, which its requirements do not include; require `{instance}` and name the component that owns `{root}` in its components"
        );
    }
    if analysis_active() && !paths.is_empty() {
        let workspace = workspace_root()?;
        let mut records: BTreeMap<String, Map<String, JsonValue>> = BTreeMap::new();
        for path in &paths {
            if !records.contains_key(&path.instance) {
                records.insert(
                    path.instance.clone(),
                    instance_record(&workspace, &path.instance)?,
                );
            }
            check_covered(&records[&path.instance], path)?;
        }
    }
    if let Some(name) = env.keys().find(|name| guarded_env.contains_key(name)) {
        bail!(
            "env sets `{name}`, which the required toolchain's action_env controls; remove it from env"
        );
    }
    ensure!(
        normalize_roots.is_empty() || relocatable,
        "normalize_roots requires relocatable = True"
    );
    if let Some(path) = normalize_roots.iter().find(|path| !outputs.contains(path)) {
        bail!("normalize_roots entry `{path}` must be a declared output");
    }
    let mut requirements: Vec<_> = requirements.into_iter().map(|r| r.declared).collect();
    requirements.sort_by(|a, b| a.instance.cmp(&b.instance));
    Ok(Some(DeclaredToolchainUse {
        requirements,
        relocatable,
        normalize_roots,
    }))
}

/// Convert decoded data to Starlark, turning strings that start with a
/// toolchain placeholder back into `toolchain_path` values. Each path must be
/// covered by its instance's evidence, as with `toolchain_path`.
pub(super) fn decoded_to_value<'v>(heap: Heap<'v>, json: &JsonValue) -> Result<Value<'v>> {
    let mut records = BTreeMap::new();
    decoded(heap, json, &mut records)
}

fn decoded<'v>(
    heap: Heap<'v>,
    json: &JsonValue,
    records: &mut BTreeMap<String, Map<String, JsonValue>>,
) -> Result<Value<'v>> {
    Ok(match json {
        JsonValue::String(text) if text.contains(TOOLCHAIN_PLACEHOLDER_PREFIX) => {
            let path = parse_placeholder(text)?;
            if analysis_active() {
                if !records.contains_key(&path.instance) {
                    let record = instance_record(&workspace_root()?, &path.instance)?;
                    records.insert(path.instance.clone(), record);
                }
                check_covered(&records[&path.instance], &path)?;
            }
            heap.alloc(path)
        }
        JsonValue::Array(items) => heap.alloc(
            items
                .iter()
                .map(|item| decoded(heap, item, records))
                .collect::<Result<Vec<_>>>()?,
        ),
        JsonValue::Object(entries) => heap.alloc(AllocDict(
            entries
                .iter()
                .map(|(key, value)| Ok((key.as_str(), decoded(heap, value, records)?)))
                .collect::<Result<Vec<_>>>()?,
        )),
        other => json_to_value(heap, other),
    })
}

fn parse_placeholder(text: &str) -> Result<ToolchainPath> {
    let roots = toolchain_roots(text).map_err(|message| anyhow!(message))?;
    let [(instance, root)] = roots.as_slice() else {
        bail!("decoded string `{text}` holds more than one toolchain placeholder");
    };
    let marker = toolchain_root_marker(instance, root);
    let rest = text.strip_prefix(&marker).ok_or_else(|| {
        anyhow!("decoded string `{text}` has text before its toolchain placeholder")
    })?;
    ensure!(
        rest.is_empty() || rest.starts_with('/'),
        "decoded string `{text}` must continue its toolchain placeholder with `/`"
    );
    Ok(ToolchainPath {
        instance: instance.clone(),
        root: root.clone(),
        path: normalize(rest.trim_start_matches('/'))?,
    })
}
