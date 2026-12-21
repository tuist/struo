//! Secret declarations: `secret(name, sources = [...])` and the generic
//! sources it takes. A declaration holds where a value comes from, never the
//! value; Struo resolves it on the machine running a loop.

// `starlark_module` wraps every global, including ones that can't fail, in a
// result.
#![allow(clippy::unnecessary_wraps)]

use anyhow::{anyhow, bail, Context};
use starlark::environment::{GlobalsBuilder, Module};
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::syntax::{AstModule, Dialect};
use starlark::values::dict::DictRef;
use starlark::values::list::ListRef;
use starlark::values::{Value, ValueLike};
use struo_core::{SecretSource, SecretSpec};

use crate::analysis::values::{json_to_value, unpack_string_list};

/// The built-in secret provider modules. Each kind in its `SECRET_PROVIDERS`
/// dictionary is a function from `(settings, reference)` to a generic source.
const SECRET_PROVIDERS_PATH: &str = "secret_providers.star";
const SECRET_PROVIDERS_SOURCE: &str = include_str!("../../../prelude/secret_providers.star");

use value::{SecretHandle, SecretSourceValue};

/// The declaration a `secret(...)` value holds, or `None` for any other
/// value. Consumers take the handle itself, never a name string.
#[must_use]
pub fn secret_spec(value: Value<'_>) -> Option<SecretSpec> {
    value
        .downcast_ref::<SecretHandle>()
        .map(|handle| handle.0.clone())
}

/// Evaluates the secret provider modules and passes their
/// `SECRET_PROVIDERS` dictionary to `with`.
fn with_secret_providers<T>(
    with: impl for<'v> FnOnce(DictRef<'v>, &mut Evaluator<'v, '_, '_>) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse(
            SECRET_PROVIDERS_PATH,
            SECRET_PROVIDERS_SOURCE.to_owned(),
            &Dialect::Standard,
        )
        .map_err(|error| anyhow!("{error}"))?;
        let globals = super::globals_for_prelude();
        let mut eval = Evaluator::new(&module);
        eval.eval_module(ast, &globals)
            .map_err(|error| anyhow!("{error}"))?;
        let providers = module
            .get("SECRET_PROVIDERS")
            .context("secret_providers.star defines no SECRET_PROVIDERS")?;
        let providers =
            DictRef::from_value(providers).context("SECRET_PROVIDERS must be a dictionary")?;
        with(providers, &mut eval)
    })
}

/// The kinds a `[secret_providers.<name>]` entry may name, sorted.
#[must_use]
pub fn secret_provider_kinds() -> Vec<String> {
    let mut kinds = with_secret_providers(|providers, _| {
        Ok(providers
            .keys()
            .filter_map(|key| key.unpack_str().map(str::to_owned))
            .collect::<Vec<_>>())
    })
    .expect("the built-in secret provider modules evaluate");
    kinds.sort();
    kinds
}

/// The generic source that reads `reference` from a secret provider of
/// `kind` configured with `settings`.
pub fn secret_provider_source(
    kind: &str,
    settings: &serde_json::Map<String, serde_json::Value>,
    reference: &str,
) -> anyhow::Result<SecretSource> {
    with_secret_providers(|providers, eval| {
        let function = providers
            .get_str(kind)
            .ok_or_else(|| anyhow!("`{kind}` is not a secret provider kind"))?;
        let settings = json_to_value(eval.heap(), &serde_json::Value::Object(settings.clone()));
        let reference = eval.heap().alloc(reference);
        let returned = eval
            .eval_function(function, &[settings, reference], &[])
            .map_err(|error| anyhow!("{error}"))?;
        let source = unpack_source(returned)?;
        source.validate()?;
        Ok(source)
    })
}

/// `run_action(secret_caching = ...)`.
pub(super) fn unpack_secret_caching(
    value: Option<&str>,
) -> anyhow::Result<crate::analysis::SecretCaching> {
    use crate::analysis::SecretCaching;
    Ok(match value {
        None | Some("never") => SecretCaching::Never,
        Some("local") => SecretCaching::Local,
        Some("identity") => SecretCaching::Identity,
        Some(other) => anyhow::bail!(
            "run_action secret_caching must be \"never\", \"local\", or \"identity\", got `{other}`"
        ),
    })
}

/// `run_action(secrets = {...})`: environment variable names to `secret(...)`
/// values.
pub(super) fn unpack_action_secrets(
    value: Option<Value<'_>>,
) -> anyhow::Result<std::collections::BTreeMap<String, SecretSpec>> {
    let Some(value) = value.filter(|value| !value.is_none()) else {
        return Ok(std::collections::BTreeMap::new());
    };
    let dict = DictRef::from_value(value).ok_or_else(|| {
        anyhow!("run_action secrets must be a dict of variable names to secret(...) values")
    })?;
    dict.iter()
        .map(|(key, value)| {
            let variable = key
                .unpack_str()
                .ok_or_else(|| anyhow!("run_action secrets keys must be variable names"))?;
            let valid = !variable.is_empty()
                && !variable.starts_with(|c: char| c.is_ascii_digit())
                && variable.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            anyhow::ensure!(
                valid,
                "run_action secrets key `{variable}` must be a variable name of letters, digits, and underscores"
            );
            // Struo passes loader variables to the sandbox on its command
            // line, which other processes can read.
            anyhow::ensure!(
                !variable.starts_with("LD_") && !variable.starts_with("DYLD_"),
                "run_action secrets key `{variable}` is a dynamic loader variable; give the secret another name"
            );
            let spec = secret_spec(value).ok_or_else(|| {
                anyhow!(
                    "run_action secrets[\"{variable}\"] must be a secret(...) value, got `{}`; declare it with secret(name, sources = [...])",
                    value.get_type()
                )
            })?;
            Ok((variable.to_owned(), spec))
        })
        .collect()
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
    /// its standard output, without a trailing line ending, or one string
    /// field of it with `json_path`. `version_json_path` names the field
    /// holding the value's version, for access records.
    fn secret_from_command<'v>(
        argv: Value<'v>,
        #[starlark(require = named, default = 30)] timeout_seconds: i32,
        #[starlark(require = named)] json_path: Option<String>,
        #[starlark(require = named)] version_json_path: Option<String>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let timeout_seconds = u64::try_from(timeout_seconds)
            .map_err(|_| anyhow!("secret_from_command timeout_seconds must be positive"))?;
        let value = source(SecretSource::Command {
            argv: unpack_string_list(argv, "argv")?,
            timeout_seconds,
            json_path,
            version_json_path,
        })?;
        Ok(eval.heap().alloc(value))
    }

    /// A source that reads a file outside the workspace, or one string field
    /// of a JSON file. `version_json_path` names the field holding the
    /// value's version, for access records.
    fn secret_from_file<'v>(
        path: &str,
        #[starlark(require = named)] json_path: Option<String>,
        #[starlark(require = named)] version_json_path: Option<String>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let value = source(SecretSource::File {
            path: path.into(),
            json_path,
            version_json_path,
        })?;
        Ok(eval.heap().alloc(value))
    }

    /// A source that reads `reference` from the secrets manager the workspace
    /// root declares as `[secret_providers.<provider>]`.
    fn secret_from_provider<'v>(
        provider: &str,
        reference: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let value = source(SecretSource::Provider {
            provider: provider.into(),
            reference: reference.into(),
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
                SecretSource::Provider {
                    provider,
                    reference,
                } => write!(f, "secret_from_provider({provider:?}, {reference:?})"),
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
