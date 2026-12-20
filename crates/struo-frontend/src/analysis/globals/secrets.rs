//! Secret declarations: `secret(name, sources = [...])` and the generic
//! sources it takes. A declaration holds where a value comes from, never the
//! value; Struo resolves it on the machine running a loop.

// `starlark_module` wraps every global, including ones that can't fail, in a
// result.
#![allow(clippy::unnecessary_wraps)]

use anyhow::{anyhow, bail};
use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::list::ListRef;
use starlark::values::{Value, ValueLike};
use struo_core::{SecretSource, SecretSpec};

use crate::analysis::values::unpack_string_list;

use value::{SecretHandle, SecretSourceValue};

/// The declaration a `secret(...)` value holds, or `None` for any other
/// value. Consumers take the handle itself, never a name string.
#[must_use]
pub fn secret_spec(value: Value<'_>) -> Option<SecretSpec> {
    value
        .downcast_ref::<SecretHandle>()
        .map(|handle| handle.0.clone())
}

fn source(value: SecretSource) -> anyhow::Result<SecretSourceValue> {
    value.validate()?;
    Ok(SecretSourceValue(value))
}

fn unpack_source(value: Value<'_>) -> anyhow::Result<SecretSource> {
    value
        .downcast_ref::<SecretSourceValue>()
        .map(|source| source.0.clone())
        .ok_or_else(|| {
            anyhow!(
                "expected a secret source such as secret_from_env(\"NAME\"), got `{}`",
                value.get_type()
            )
        })
}

#[starlark_module]
pub(super) fn secret_globals(builder: &mut GlobalsBuilder) {
    /// A source that reads a variable from the environment Struo started with.
    fn secret_from_env<'v>(
        name: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let value = source(SecretSource::Env { name: name.into() })?;
        Ok(eval.heap().alloc(value))
    }

    /// A source that runs a command on the machine running the loop and reads
    /// its standard output, without a trailing line ending.
    fn secret_from_command<'v>(
        argv: Value<'v>,
        #[starlark(require = named, default = 30)] timeout_seconds: i32,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let timeout_seconds = u64::try_from(timeout_seconds)
            .map_err(|_| anyhow!("secret_from_command timeout_seconds must be positive"))?;
        let value = source(SecretSource::Command {
            argv: unpack_string_list(argv, "argv")?,
            timeout_seconds,
        })?;
        Ok(eval.heap().alloc(value))
    }

    /// A source that reads a file outside the workspace, or one string field
    /// of a JSON file.
    fn secret_from_file<'v>(
        path: &str,
        #[starlark(require = named)] json_path: Option<String>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let value = source(SecretSource::File {
            path: path.into(),
            json_path,
        })?;
        Ok(eval.heap().alloc(value))
    }

    /// A source the user configuration names for this secret on each machine,
    /// under `[secrets.<name>]`.
    fn secret_from_user_config<'v>(
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        Ok(eval
            .heap()
            .alloc(SecretSourceValue(SecretSource::UserConfig)))
    }

    /// Declares a secret. `sources` are tried in order on the machine running
    /// the loop; the first available one is used.
    fn secret<'v>(
        name: &str,
        #[starlark(require = named)] source: Option<Value<'v>>,
        #[starlark(require = named)] sources: Option<Value<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let sources = match (source, sources) {
            (Some(source), None) => vec![unpack_source(source)?],
            (None, Some(sources)) => ListRef::from_value(sources)
                .ok_or_else(|| anyhow!("secret `{name}` sources must be a list"))?
                .iter()
                .map(unpack_source)
                .collect::<anyhow::Result<_>>()?,
            _ => bail!("secret `{name}` takes exactly one of `source` or `sources`"),
        };
        let spec = SecretSpec {
            name: name.into(),
            sources,
        };
        spec.validate()?;
        Ok(eval.heap().alloc(SecretHandle(spec)))
    }
}

// `ProvidesStaticType` and `starlark_simple_value!` expand to the `unsafe impl`s
// that register a Starlark value type. Scoped here so the crate stays under
// the workspace-wide `unsafe_code = "deny"`.
#[allow(unsafe_code)]
mod value {
    use std::fmt;

    use allocative::Allocative;
    use starlark::starlark_simple_value;
    use starlark::values::{
        starlark_value, NoSerialize, ProvidesStaticType, StarlarkPagablePanic, StarlarkValue,
        Value, ValueLike,
    };
    use struo_core::{SecretSource, SecretSpec};

    /// A place a secret's value can come from.
    #[derive(Debug, Clone, ProvidesStaticType, NoSerialize, Allocative, StarlarkPagablePanic)]
    pub(in crate::analysis) struct SecretSourceValue(#[allocative(skip)] pub(super) SecretSource);

    /// A declared secret. It holds only the name and sources, so printing it
    /// shows nothing secret.
    #[derive(Debug, Clone, ProvidesStaticType, NoSerialize, Allocative, StarlarkPagablePanic)]
    pub(in crate::analysis) struct SecretHandle(#[allocative(skip)] pub(super) SecretSpec);

    starlark_simple_value!(SecretSourceValue);
    starlark_simple_value!(SecretHandle);

    impl fmt::Display for SecretSourceValue {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match &self.0 {
                SecretSource::Env { name } => write!(f, "secret_from_env({name:?})"),
                SecretSource::Command { argv, .. } => write!(f, "secret_from_command({argv:?})"),
                SecretSource::File { path, .. } => write!(f, "secret_from_file({path:?})"),
                SecretSource::UserConfig => f.write_str("secret_from_user_config()"),
            }
        }
    }

    impl fmt::Display for SecretHandle {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "secret({:?})", self.0.name)
        }
    }

    #[starlark_value(type = "secret_source")]
    impl<'v> StarlarkValue<'v> for SecretSourceValue {
        fn equals(&self, other: Value<'v>) -> starlark::Result<bool> {
            Ok(other
                .downcast_ref::<SecretSourceValue>()
                .is_some_and(|other| other.0 == self.0))
        }
    }

    #[starlark_value(type = "secret")]
    impl<'v> StarlarkValue<'v> for SecretHandle {
        fn equals(&self, other: Value<'v>) -> starlark::Result<bool> {
            Ok(other
                .downcast_ref::<SecretHandle>()
                .is_some_and(|other| other.0 == self.0))
        }
    }
}
