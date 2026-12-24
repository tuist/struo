use std::collections::HashMap;
use std::path::PathBuf;

use rustler::{Binary, Encoder, Env, NewBinary, NifMap, Resource, ResourceArc, Term};
use struo::{ActionKeyBuilder, ActionResult, Cache, Digest};

use crate::error::Failure;
use crate::operation::{start, Operation};

pub(crate) struct CacheHandle(pub(crate) Cache);

#[rustler::resource_impl]
impl Resource for CacheHandle {}

type Handle = ResourceArc<CacheHandle>;
type Started = ResourceArc<Operation>;

pub(crate) fn digest(hex: &str) -> Result<Digest, Failure> {
    Ok(struo::digest_from_hex(hex)?)
}

/// Bytes that reach Erlang as a binary instead of a list of integers.
struct Bytes(Vec<u8>);

impl Encoder for Bytes {
    fn encode<'a>(&self, env: Env<'a>) -> Term<'a> {
        let mut binary = NewBinary::new(env, self.0.len());
        binary.as_mut_slice().copy_from_slice(&self.0);
        Binary::from(binary).to_term(env)
    }
}

#[derive(NifMap)]
pub(crate) struct ActionResultMap {
    exit_code: i32,
    stdout: Option<String>,
    stderr: Option<String>,
    outputs: HashMap<String, String>,
}

impl From<ActionResult> for ActionResultMap {
    fn from(result: ActionResult) -> Self {
        Self {
            exit_code: result.exit_code,
            stdout: result.stdout.map(|digest| digest.to_hex()),
            stderr: result.stderr.map(|digest| digest.to_hex()),
            outputs: result
                .outputs
                .into_iter()
                .map(|(path, digest)| (path, digest.to_hex()))
                .collect(),
        }
    }
}

impl TryFrom<ActionResultMap> for ActionResult {
    type Error = Failure;

    fn try_from(result: ActionResultMap) -> Result<Self, Failure> {
        Ok(Self {
            exit_code: result.exit_code,
            stdout: result.stdout.as_deref().map(digest).transpose()?,
            stderr: result.stderr.as_deref().map(digest).transpose()?,
            outputs: result
                .outputs
                .into_iter()
                .map(|(path, hex)| Ok((path, digest(&hex)?)))
                .collect::<Result<_, Failure>>()?,
        })
    }
}

#[derive(NifMap)]
struct StatsMap {
    blob_count: u64,
    blob_bytes: u64,
    action_count: u64,
    action_bytes: u64,
}

#[derive(NifMap)]
struct GarbageMap {
    bytes_before: u64,
    bytes_after: u64,
    removed: u64,
}

#[rustler::nif]
fn cache_open<'a>(
    env: Env<'a>,
    reference: Term<'a>,
    root: Option<String>,
    workspace: Option<String>,
) -> Started {
    start(env, reference, async move {
        let cache = match (root, workspace) {
            (Some(root), None) => Cache::local(root),
            (None, Some(workspace)) => Cache::from_workspace(workspace)?,
            (None, None) => Cache::new(),
            (Some(_), Some(_)) => {
                return Err(Failure::invalid(
                    "pass either :root or :workspace, not both",
                ))
            }
        };
        Ok(ResourceArc::new(CacheHandle(cache)))
    })
}

// Copying the binary takes time proportional to its size.
#[rustler::nif(schedule = "DirtyCpu")]
fn cache_put_blob<'a>(
    env: Env<'a>,
    reference: Term<'a>,
    cache: Handle,
    bytes: Binary<'a>,
) -> Started {
    let bytes = bytes.to_vec();
    start(env, reference, async move {
        Ok(cache.0.put_blob(&bytes).await?.to_hex())
    })
}

#[rustler::nif]
fn cache_put_file<'a>(env: Env<'a>, reference: Term<'a>, cache: Handle, path: String) -> Started {
    start(env, reference, async move {
        Ok(cache.0.put_file(path).await?.to_hex())
    })
}

#[rustler::nif]
fn cache_put_tree<'a>(env: Env<'a>, reference: Term<'a>, cache: Handle, path: String) -> Started {
    start(env, reference, async move {
        Ok(cache.0.put_tree(path).await?.to_hex())
    })
}

#[rustler::nif]
fn cache_get_blob<'a>(env: Env<'a>, reference: Term<'a>, cache: Handle, hex: String) -> Started {
    start(env, reference, async move {
        Ok(Bytes(cache.0.get_blob(digest(&hex)?).await?))
    })
}

#[rustler::nif]
fn cache_get_blob_to_file<'a>(
    env: Env<'a>,
    reference: Term<'a>,
    cache: Handle,
    hex: String,
    path: String,
) -> Started {
    start(env, reference, async move {
        Ok(cache.0.get_blob_to_file(digest(&hex)?, path).await?)
    })
}

#[rustler::nif]
fn cache_get_tree<'a>(
    env: Env<'a>,
    reference: Term<'a>,
    cache: Handle,
    hex: String,
    path: String,
) -> Started {
    start(env, reference, async move {
        cache.0.get_tree(digest(&hex)?, PathBuf::from(path)).await?;
        Ok(true)
    })
}

#[rustler::nif]
fn cache_has_blob<'a>(env: Env<'a>, reference: Term<'a>, cache: Handle, hex: String) -> Started {
    start(env, reference, async move {
        Ok(cache.0.has_blob(digest(&hex)?).await?)
    })
}

// Reading the result takes time proportional to its size.
#[rustler::nif(schedule = "DirtyCpu")]
fn cache_put_action_result<'a>(
    env: Env<'a>,
    reference: Term<'a>,
    cache: Handle,
    action: String,
    result: ActionResultMap,
) -> Started {
    start(env, reference, async move {
        cache
            .0
            .put_action_result(digest(&action)?, &result.try_into()?)
            .await?;
        Ok(true)
    })
}

#[rustler::nif]
fn cache_get_action_result<'a>(
    env: Env<'a>,
    reference: Term<'a>,
    cache: Handle,
    action: String,
) -> Started {
    start(env, reference, async move {
        let result = cache.0.get_action_result(digest(&action)?).await?;
        Ok(result.map(ActionResultMap::from))
    })
}

#[rustler::nif]
fn cache_forget_action<'a>(
    env: Env<'a>,
    reference: Term<'a>,
    cache: Handle,
    action: String,
) -> Started {
    start(env, reference, async move {
        Ok(cache.0.forget_action(digest(&action)?).await?)
    })
}

#[rustler::nif]
fn cache_stats<'a>(env: Env<'a>, reference: Term<'a>, cache: Handle) -> Started {
    start(env, reference, async move {
        let stats = cache.0.stats().await?;
        Ok(StatsMap {
            blob_count: stats.blob_count,
            blob_bytes: stats.blob_bytes,
            action_count: stats.action_count,
            action_bytes: stats.action_bytes,
        })
    })
}

#[rustler::nif]
fn cache_collect_garbage<'a>(
    env: Env<'a>,
    reference: Term<'a>,
    cache: Handle,
    max_bytes: u64,
) -> Started {
    start(env, reference, async move {
        let report = cache.0.collect_garbage(max_bytes).await?;
        Ok(GarbageMap {
            bytes_before: report.bytes_before,
            bytes_after: report.bytes_after,
            removed: report.removed,
        })
    })
}

#[rustler::nif(schedule = "DirtyCpu")]
fn digest_bytes(bytes: Binary) -> String {
    Digest::of_bytes(bytes.as_slice()).to_hex()
}

#[derive(rustler::NifTaggedEnum)]
enum KeyInput<'a> {
    Bytes(String, Binary<'a>),
    Digest(String, String),
}

#[rustler::nif(schedule = "DirtyCpu")]
fn action_key(namespace: String, inputs: Vec<KeyInput>) -> Result<String, Failure> {
    let mut builder = ActionKeyBuilder::new(namespace);
    for input in inputs {
        match input {
            KeyInput::Bytes(label, bytes) => {
                builder.push_bytes(label, bytes.as_slice());
            }
            KeyInput::Digest(label, hex) => {
                builder.push_digest(label, digest(&hex)?);
            }
        }
    }
    Ok(builder.finish().to_hex())
}
