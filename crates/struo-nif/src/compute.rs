use std::collections::HashMap;
use std::time::Duration;

use rustler::{Env, NifMap, ResourceArc, Term};
use serde::Deserialize;
use struo::{CachePolicy, Compute, Platform, RemoteAction, RemoteExecution, Run};

use crate::cache::{digest, ActionResultMap, CacheHandle};
use crate::error::Failure;
use crate::operation::{start, Operation};
use crate::term::json;

#[derive(Deserialize)]
struct ComputeOptions {
    workspace: Option<String>,
    provider: Option<String>,
    pool: Vec<RemoteExecution>,
    state_root: Option<String>,
}

impl ComputeOptions {
    fn build(self) -> Result<Compute, Failure> {
        let compute = if self.pool.is_empty() {
            let workspace = self
                .workspace
                .ok_or_else(|| Failure::invalid("pass a :pool of providers or a :workspace"))?;
            Compute::from_workspace(workspace, self.provider.as_deref())?
        } else {
            Compute::new(self.pool)
        };
        Ok(match self.state_root {
            Some(root) => compute.with_state_root(root),
            None => compute,
        })
    }
}

#[derive(NifMap)]
struct ActionOptions {
    argv: Vec<String>,
    env: HashMap<String, String>,
    cwd: Option<String>,
    inputs: HashMap<String, String>,
    outputs: Vec<String>,
    cpus: Option<usize>,
    memory_bytes: Option<u64>,
    timeout: Option<u64>,
    platform: Option<String>,
    cache_policy: Policy,
    accept_undeclared_size: bool,
}

#[derive(rustler::NifUnitEnum)]
enum Policy {
    ReadWrite,
    WriteOnly,
    Off,
}

impl ActionOptions {
    fn build(self) -> Result<RemoteAction, Failure> {
        let mut action = RemoteAction::new(self.argv).cache_policy(match self.cache_policy {
            Policy::ReadWrite => CachePolicy::ReadWrite,
            Policy::WriteOnly => CachePolicy::WriteOnly,
            Policy::Off => CachePolicy::Off,
        });
        for (name, value) in self.env {
            action = action.env(name, value);
        }
        for (path, hex) in self.inputs {
            action = action.input(path, digest(&hex)?);
        }
        for path in self.outputs {
            action = action.output(path);
        }
        if let Some(cwd) = self.cwd {
            action = action.cwd(cwd);
        }
        if let Some(cpus) = self.cpus {
            action = action.cpus(cpus);
        }
        if let Some(bytes) = self.memory_bytes {
            action = action.memory_bytes(bytes);
        }
        if let Some(timeout) = self.timeout {
            action = action.timeout(Duration::from_millis(timeout));
        }
        if let Some(platform) = self.platform {
            action = action.platform(Platform::parse(&platform).ok_or_else(|| {
                Failure::invalid(format!(
                    "platform `{platform}` must have the form os/arch, such as linux/aarch64"
                ))
            })?);
        }
        if self.accept_undeclared_size {
            action = action.accept_undeclared_size();
        }
        Ok(action)
    }
}

#[derive(NifMap)]
struct RunMap {
    action_digest: String,
    placement: String,
    cached: bool,
    result: ActionResultMap,
}

impl From<Run> for RunMap {
    fn from(run: Run) -> Self {
        Self {
            action_digest: run.action_digest.to_hex(),
            placement: run.placement,
            cached: run.cached,
            result: run.result.into(),
        }
    }
}

// Reading the arguments takes time proportional to their size.
#[rustler::nif(schedule = "DirtyCpu")]
fn compute_run<'a>(
    env: Env<'a>,
    reference: Term<'a>,
    cache: ResourceArc<CacheHandle>,
    compute: Term<'a>,
    action: ActionOptions,
) -> ResourceArc<Operation> {
    let compute = json(compute);
    start(env, reference, async move {
        // The package's tests check what a panic does to the Erlang VM.
        #[cfg(debug_assertions)]
        assert_ne!(action.argv, ["struo-test-panic"], "a test asked for this");
        let compute = serde_json::from_value::<ComputeOptions>(compute?)
            .map_err(|error| Failure::invalid(format!("invalid execution provider: {error}")))?
            .build()?;
        Ok(RunMap::from(compute.run(&cache.0, action.build()?).await?))
    })
}
