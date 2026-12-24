//! Execution on single-use Tuist macOS sandboxes.
//!
//! Each action boots a sandbox, receives its inputs as one archive, runs its
//! command, and returns its declared outputs as another archive. Struo
//! supervises the command itself, so an action that requires a toolchain
//! runs under the toolchain guard on the sandbox, with the guard's verdict
//! read back before any output is accepted.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use serde::Deserialize;
use serde_json::json;
use struo_cas::{ActionResult, CacheProvider};

use super::archive::{
    create_input_archive_limited, install_output_archive_limited, output_archive_file,
};
use super::infrastructure::supervision;
use super::phase::{self, Deadline};
use super::{join_path, CommandFilesystemSetup, PreparedCommand};
use crate::local::isolation::DENY_NETWORK_RULES;
use crate::stream::{self, Destination};
use crate::toolchain_guard::Manifest;
use crate::{
    resolve_execution_argv, resolve_execution_env, Error, ExecutionPermit, NetworkPolicy,
    RemoteExecution, Result, WorkspacePath, EXECUTION_ROOT_MARKER,
};

mod client;
pub(super) mod orchestrator;

use client::{shell_word, Client};

pub(super) const PROVIDER: &str = "tuist-sandbox";
const GUEST_ROOT: &str = "/tmp/struo/workspace";
const INPUT_ARCHIVE: &str = "/tmp/struo/inputs.tar";
const OUTPUT_ARCHIVE: &str = "/tmp/struo/outputs.tar";
const STDOUT: &str = "/tmp/struo/stdout";
const STDERR: &str = "/tmp/struo/stderr";
const GUARD: &str = "/tmp/struo/struo-toolchain-guard";
const GUARD_MANIFEST: &str = "/tmp/struo/guard-manifest.json";
const GUARD_MARKER: &str = "/tmp/struo/guard-marker.json";
/// The guard build that runs on the sandboxes.
const GUARD_TARGET: &str = "aarch64-apple-darwin";

/// The sandbox an action asks for, from the execution's `sandbox` property.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Spec {
    /// Exact Xcode version the sandbox boots, such as `26.6`.
    #[serde(default)]
    pub xcode: Option<String>,
    /// macOS release next to `xcode`, such as `macos-26`.
    #[serde(default)]
    pub os: Option<String>,
    /// Memory in GB: 8, 16 or 24.
    #[serde(default)]
    pub memory_gb: Option<u64>,
    /// How long a sandbox may live, which bounds a leaked one's cost.
    #[serde(default = "default_lifetime")]
    pub lifetime_minutes: u64,
}

fn default_lifetime() -> u64 {
    60
}

impl Spec {
    pub(super) fn from_binding(remote: &RemoteExecution) -> Result<Self> {
        let invalid = |message: String| Error::RemoteProviderConfig {
            provider: remote.provider.clone(),
            message,
        };
        let spec: Self = serde_json::from_value(
            remote
                .properties
                .get("sandbox")
                .cloned()
                .unwrap_or_else(|| json!({})),
        )
        .map_err(|error| invalid(format!("invalid sandbox property: {error}")))?;
        if !(5..=1440).contains(&spec.lifetime_minutes) {
            return Err(invalid(
                "sandbox.lifetime_minutes must be between 5 and 1440".into(),
            ));
        }
        if spec.memory_gb.is_some_and(|gb| ![8, 16, 24].contains(&gb)) {
            return Err(invalid("sandbox.memory_gb must be 8, 16 or 24".into()));
        }
        Ok(spec)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn execute_command(
    remote: &RemoteExecution,
    command: PreparedCommand<'_>,
    guard: Option<&Manifest>,
    network: NetworkPolicy,
    workspace_root: &Path,
    cache: &CacheProvider,
    stream_to_parent: bool,
    setup: CommandFilesystemSetup<'_>,
) -> Result<ActionResult> {
    let guard = guard
        .map(|manifest| super::toolchain::place(remote, manifest))
        .transpose()?;
    let guard_binary = guard
        .as_ref()
        .map(|_| super::toolchain::worker_binary(GUARD_TARGET))
        .transpose()?;
    let limits = command
        .lease
        .as_ref()
        .map_or_else(crate::RemoteIoLimits::default, ExecutionPermit::io_limits);
    let (spec, client) = connect(remote, cache, limits)?;
    let mut deadline = Deadline::new(command.timeout_ms);
    // The archive is prepared before a paid machine exists.
    let (archive, input_phase) = deadline
        .within(phase::run(
            PROVIDER,
            "prepare",
            create_input_archive_limited(
                workspace_root,
                command.inputs,
                PROVIDER,
                limits,
                command.lease.as_ref(),
            ),
        ))
        .await?;
    let guard = guard.as_ref().zip(guard_binary.as_deref());
    let worker = Worker::of(remote);
    let sandbox = deadline
        .within(supervision().claim(
            worker.borrow(),
            || async {
                let sandbox = phase::run(PROVIDER, "create", client.create(&spec)).await?;
                tracing::debug!(executor = PROVIDER, sandbox = %sandbox.id, "created sandbox");
                Ok(sandbox.id)
            },
            |sandbox| {
                stage(
                    &client,
                    sandbox,
                    &command,
                    guard,
                    workspace_root,
                    setup,
                    &archive,
                )
            },
            |sandbox| discard(&client, sandbox),
        ))
        .await?;
    drop(archive);
    drop(input_phase);
    let result = deadline
        .within(Box::pin(run_in_sandbox(
            &client,
            &sandbox,
            &command,
            guard.is_some(),
            network,
            workspace_root,
            cache,
            stream_to_parent,
        )))
        .await;
    supervision().record(
        &worker.key,
        matches!(&result, Err(error) if error.is_infrastructure() && !error.is_refused()),
    );
    // Cleanup runs outside the action's budget, even when it is spent. A
    // sandbox that outlives a failed delete expires with its lifetime, so the
    // action's own result stands.
    if let Err(cleanup_error) = phase::run(PROVIDER, "cleanup", client.delete(&sandbox)).await {
        tracing::warn!(executor = PROVIDER, %sandbox, %cleanup_error, "failed to delete sandbox after execution");
    }
    result
}

/// The sandboxes one infrastructure boots, which share an image, as one
/// worker for the circuit breaker.
struct Worker {
    key: String,
    label: String,
}

impl Worker {
    fn of(remote: &RemoteExecution) -> Self {
        Self {
            key: serde_json::to_string(remote).unwrap_or_else(|_| remote.provider.clone()),
            label: format!("the sandboxes of infrastructure `{}`", remote.provider),
        }
    }

    fn borrow(&self) -> (&str, &str, &str) {
        (&self.key, PROVIDER, &self.label)
    }
}

/// Delete a sandbox that failed before running anything.
async fn discard(client: &Client, sandbox: String) {
    if let Err(error) = phase::run(PROVIDER, "cleanup", client.delete(&sandbox)).await {
        tracing::warn!(executor = PROVIDER, %sandbox, %error, "failed to delete a sandbox that failed staging");
    }
}

/// The sandbox spec and a client signed with the cache's Tuist session.
fn connect(
    remote: &RemoteExecution,
    cache: &CacheProvider,
    limits: crate::RemoteIoLimits,
) -> Result<(Spec, Client)> {
    let spec = Spec::from_binding(remote)?;
    if let Some(error) = cache.missing_credential() {
        return Err(Error::Cas(error));
    }
    let CacheProvider::Tuist(tuist) = cache else {
        return Err(Error::RemoteProviderConfig {
            provider: remote.provider.clone(),
            message: "Tuist sandboxes authenticate with the project's Tuist cache session; set infrastructure.cache to the same Tuist infrastructure".into(),
        });
    };
    if let Some(account) = &remote.account {
        if tuist.config().account.as_ref() != Some(account) {
            return Err(Error::RemoteProviderConfig {
                provider: remote.provider.clone(),
                message: format!(
                    "execution targets account `{account}` but the cache uses account `{}`; both must name the same Tuist account",
                    tuist.config().account.as_deref().unwrap_or("none")
                ),
            });
        }
    }
    Ok((spec, Client::new(cache.clone(), limits)))
}

/// One sandbox kept for several guard runs, so a survey and the digest of
/// the installation it found run on the same machine.
pub(super) struct Session {
    client: Client,
    sandbox: String,
    identity: String,
}

impl Session {
    /// The platform the sandboxes run, in the vocabulary of `toolchain(...)`.
    pub(super) const PLATFORM: &'static str = "macos-arm64";

    pub(super) async fn open(remote: &RemoteExecution, cache: &CacheProvider) -> Result<Self> {
        let binary = super::toolchain::worker_binary(GUARD_TARGET)?;
        let (spec, client) = connect(remote, cache, crate::RemoteIoLimits::default())?;
        let worker = Worker::of(remote);
        let len = tokio::fs::metadata(&binary)
            .await
            .map_err(|source| Error::FileAction {
                action: "read_worker_toolchain_guard",
                path: binary.display().to_string(),
                source,
            })?
            .len();
        let sandbox = supervision()
            .claim(
                worker.borrow(),
                || async { phase::run(PROVIDER, "create", client.create(&spec)).await },
                |sandbox| {
                    let (client, binary) = (&client, &binary);
                    async move {
                        client.put_file(&sandbox.id, binary, len, GUARD).await?;
                        client
                            .run_checked(
                                &sandbox.id,
                                &format!("chmod +x {}", shell_word(GUARD)),
                                "installing the toolchain guard",
                            )
                            .await
                            .map(drop)
                    }
                },
                |sandbox| discard(&client, sandbox.id),
            )
            .await?;
        supervision().record(&worker.key, false);
        // The image digest the service reports, or else the image the
        // infrastructure asks for.
        let identity = match &sandbox.template_tag {
            Some(image) => format!("{PROVIDER} image {image}"),
            None => format!(
                "{PROVIDER} xcode {} on {}",
                spec.xcode.as_deref().unwrap_or("default"),
                spec.os.as_deref().unwrap_or("default")
            ),
        };
        Ok(Self {
            client,
            sandbox: sandbox.id,
            identity,
        })
    }

    /// The image this session's worker booted.
    pub(super) fn identity(&self) -> &str {
        &self.identity
    }

    /// Run the guard's `mode` over `request` and return what it printed.
    pub(super) async fn guard(&self, mode: &str, request: &[u8]) -> Result<Vec<u8>> {
        let scratch = |action: &'static str| {
            move |source| Error::FileAction {
                action,
                path: "temporary file".into(),
                source,
            }
        };
        let local = tempfile::NamedTempFile::new().map_err(scratch("write_guard_request"))?;
        std::fs::write(local.path(), request).map_err(scratch("write_guard_request"))?;
        let request_path = format!("/tmp/struo/guard-{mode}.json");
        let (stdout, stderr) = ("/tmp/struo/guard.out", "/tmp/struo/guard.err");
        self.client
            .put_file(
                &self.sandbox,
                local.path(),
                request.len() as u64,
                &request_path,
            )
            .await?;
        let finished = self
            .client
            .run(
                &self.sandbox,
                json!({
                    "command": "/bin/sh",
                    "args": ["-c", "exec >\"$1\" 2>\"$2\"; shift 2; exec \"$@\"", "struo-guard", stdout, stderr, GUARD, mode, request_path],
                }),
            )
            .await?;
        let read = |path: &'static str| async move {
            let file = tempfile::NamedTempFile::new().map_err(scratch("read_guard_output"))?;
            self.client
                .get_file(&self.sandbox, path, file.path(), 64 * 1024 * 1024, None)
                .await?;
            std::fs::read(file.path()).map_err(scratch("read_guard_output"))
        };
        if finished.status == "exited" && finished.exit_code == Some(0) {
            return read(stdout).await;
        }
        let stderr = read(stderr).await.unwrap_or_default();
        Err(Error::ToolchainGuard {
            code: crate::toolchain_guard::MarkerCode::ToolchainGuardError.as_str(),
            message: format!(
                "the toolchain guard's `{mode}` ended with status `{}` on the sandbox: {}",
                finished.status,
                String::from_utf8_lossy(&stderr).trim()
            ),
        })
    }

    pub(super) async fn close(self) -> Result<()> {
        phase::run(PROVIDER, "cleanup", self.client.delete(&self.sandbox)).await
    }
}

/// Upload the inputs, the guard and its manifest to `sandbox` and unpack
/// them into a fresh workspace.
async fn stage(
    client: &Client,
    sandbox: String,
    command: &PreparedCommand<'_>,
    guard: Option<(&Manifest, &Path)>,
    workspace_root: &Path,
    setup: CommandFilesystemSetup<'_>,
    archive: &super::archive::TempArchive,
) -> Result<()> {
    let sandbox = sandbox.as_str();
    phase::run(PROVIDER, "upload", async {
        client
            .put_file(sandbox, archive.path(), archive.len(), INPUT_ARCHIVE)
            .await?;
        if let Some((manifest, binary)) = guard {
            let len = tokio::fs::metadata(binary)
                .await
                .map_err(|source| Error::FileAction {
                    action: "read_worker_toolchain_guard",
                    path: binary.display().to_string(),
                    source,
                })?
                .len();
            client.put_file(sandbox, binary, len, GUARD).await?;
            let manifest = Manifest {
                outputs: command
                    .outputs
                    .iter()
                    .map(|path| path.as_str().into())
                    .collect(),
                measurements: None,
                ..manifest.clone()
            };
            let bytes = serde_json::to_vec(&manifest).map_err(|error| Error::ToolchainGuard {
                code: crate::toolchain_guard::MarkerCode::ToolchainGuardError.as_str(),
                message: format!("the toolchain guard failed encoding its manifest: {error}"),
            })?;
            let file = output_archive_file(workspace_root)?;
            std::fs::write(file.path(), &bytes).map_err(|source| Error::FileAction {
                action: "write_toolchain_guard_manifest",
                path: ".struo/tmp".into(),
                source,
            })?;
            client
                .put_file(sandbox, file.path(), bytes.len() as u64, GUARD_MANIFEST)
                .await?;
        }
        client
            .run_checked(
                sandbox,
                &stage_command(setup, guard.is_some()),
                "staging declared inputs",
            )
            .await
            .map(drop)
    })
    .await
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn run_in_sandbox(
    client: &Client,
    sandbox: &str,
    command: &PreparedCommand<'_>,
    guarded: bool,
    network: NetworkPolicy,
    workspace_root: &Path,
    cache: &CacheProvider,
    stream_to_parent: bool,
) -> Result<ActionResult> {
    let mut argv: Vec<String> = Vec::new();
    // The guard and everything it starts run under the same Seatbelt rules
    // that deny a local action the network.
    if network.is_denied() {
        argv.extend([
            "/usr/bin/sandbox-exec".into(),
            "-p".into(),
            format!("(version 1) (allow default){DENY_NETWORK_RULES}"),
            "--".into(),
        ]);
    }
    if guarded {
        argv.extend([
            GUARD.into(),
            "run".into(),
            GUARD_MANIFEST.into(),
            GUARD_MARKER.into(),
            EXECUTION_ROOT_MARKER.into(),
            "--".into(),
        ]);
    }
    argv.extend(command.argv.iter().cloned());
    let argv = resolve_execution_argv(&argv, Path::new(GUEST_ROOT));
    if argv.is_empty() {
        return Err(Error::EmptyArgv);
    }
    let env = resolve_execution_env(command.env, Path::new(GUEST_ROOT));
    let (stdout_path, stderr_path) = (STDOUT.to_string(), STDERR.to_string());
    let mut wrapper = vec![
        "-c".to_string(),
        redirect_script(command),
        "struo-command".into(),
    ];
    let redirected = |path: Option<&WorkspacePath>, capture: &str| {
        path.map_or_else(
            || capture.to_string(),
            |path| join_path(GUEST_ROOT, path.as_str()),
        )
    };
    wrapper.push(redirected(command.redirect.stdout, &stdout_path));
    wrapper.push(redirected(command.redirect.stderr, &stderr_path));
    wrapper.extend(argv);
    let mut request = json!({
        "command": "/bin/sh",
        "args": wrapper,
        "cwd": command.cwd.map_or_else(|| GUEST_ROOT.into(), |cwd| join_path(GUEST_ROOT, cwd.as_str())),
        "env": env,
    });
    if let Some(timeout_ms) = command.timeout_ms {
        request["timeout_ms"] = timeout_ms.clamp(1, 21_600_000).into();
    }
    let finished = phase::run(PROVIDER, "execute", client.run(sandbox, request)).await?;
    let exit_code = match (finished.status.as_str(), finished.exit_code) {
        ("exited", Some(code)) => code,
        ("timed_out", _) => {
            return Err(Error::Timeout(std::time::Duration::from_millis(
                command.timeout_ms.unwrap_or_default(),
            )))
        }
        (status, _) => {
            return Err(Error::RemoteProviderApi {
                provider: PROVIDER.into(),
                message: format!("the command ended with status `{status}` and no exit code"),
            })
        }
    };
    if guarded {
        let file = output_archive_file(workspace_root)?;
        if client
            .get_file(
                sandbox,
                GUARD_MARKER,
                file.path(),
                1024 * 1024,
                command.lease.as_ref(),
            )
            .await?
            .is_some()
        {
            let bytes = std::fs::read(file.path()).map_err(|source| Error::FileAction {
                action: "read_toolchain_guard_marker",
                path: ".struo/tmp".into(),
                source,
            })?;
            return super::toolchain::verdict(&bytes).map(|()| unreachable!());
        }
    }

    let capture = |destination, path: String, consumed: u64| async move {
        let file = output_archive_file(workspace_root)?;
        let limit = client
            .limits
            .max_archive_bytes
            .min(client.limits.max_capture_bytes.saturating_sub(consumed));
        let phase = client
            .get_file(sandbox, &path, file.path(), limit, command.lease.as_ref())
            .await?;
        let reader =
            tokio::fs::File::open(file.path())
                .await
                .map_err(|source| Error::FileAction {
                    action: "read_remote_capture",
                    path: ".struo/tmp".into(),
                    source,
                })?;
        let len = reader.metadata().await.map_or(0, |metadata| metadata.len());
        let digest = stream::to_cache(reader, destination, cache, stream_to_parent).await?;
        drop(phase);
        Ok::<_, Error>((digest, len))
    };
    let (stdout, stdout_len) = capture(Destination::Stdout, stdout_path, 0).await?;
    let (stderr, _) = capture(Destination::Stderr, stderr_path, stdout_len).await?;

    if command.accepts_exit_code(exit_code) && !command.outputs.is_empty() {
        phase::run(PROVIDER, "outputs", async {
            client
                .run_checked(
                    sandbox,
                    &pack_outputs_command(command.outputs),
                    "packing declared outputs",
                )
                .await?;
            let archive = output_archive_file(workspace_root)?;
            let output_phase = client
                .get_file(
                    sandbox,
                    OUTPUT_ARCHIVE,
                    archive.path(),
                    client.limits.max_archive_bytes,
                    command.lease.as_ref(),
                )
                .await?
                .ok_or_else(|| Error::RemoteProviderApi {
                    provider: PROVIDER.into(),
                    message: "the output archive is missing".into(),
                })?;
            install_output_archive_limited(
                archive.path(),
                workspace_root,
                command.outputs,
                PROVIDER,
                client.limits,
                output_phase,
            )
            .await
        })
        .await?;
    }
    Ok(ActionResult {
        exit_code,
        stdout: Some(stdout),
        stderr: Some(stderr),
        outputs: BTreeMap::new(),
    })
}

/// The script that sends the command's streams to the files in `$1` and
/// `$2`, creating their directories. A redirected stream leaves its capture
/// file absent, so it is captured as empty. When both streams name the same
/// file they share one handle, as in shell `2>&1`.
fn redirect_script(command: &PreparedCommand<'_>) -> String {
    let streams = if command.redirect.stderr.is_some()
        && command.redirect.stderr == command.redirect.stdout
    {
        "exec >\"$1\" 2>&1"
    } else {
        "exec >\"$1\" 2>\"$2\""
    };
    format!("mkdir -p -- \"${{1%/*}}\" \"${{2%/*}}\" && {streams}; shift 2; exec \"$@\"")
}

/// Unpack the inputs into a fresh workspace. The workspace starts empty,
/// so applying the action's filesystem setup first leaves every input,
/// including those restored after setup, in place.
fn stage_command(setup: CommandFilesystemSetup<'_>, guarded: bool) -> String {
    let path = |path: &WorkspacePath| shell_word(&join_path(GUEST_ROOT, path.as_str()));
    let mut script = format!(
        "set -e; rm -rf {root} {marker}; mkdir -p {root}",
        root = shell_word(GUEST_ROOT),
        marker = shell_word(GUARD_MARKER),
    );
    for clean in setup.clean_paths {
        let _ = write!(script, "; rm -rf {}", path(clean));
    }
    for dir in setup.create_dirs {
        let _ = write!(script, "; mkdir -p {}", path(dir));
    }
    let _ = write!(
        script,
        "; tar -xf {} -C {}",
        shell_word(INPUT_ARCHIVE),
        shell_word(GUEST_ROOT)
    );
    if guarded {
        let _ = write!(script, "; chmod +x {}", shell_word(GUARD));
    }
    script
}

fn pack_outputs_command(outputs: &[WorkspacePath]) -> String {
    let paths = outputs
        .iter()
        .map(|path| {
            shell_word(&if path.as_str().is_empty() {
                ".".to_string()
            } else {
                format!("./{}", path.as_str())
            })
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "COPYFILE_DISABLE=1 tar -cf {} -C {} {paths}",
        shell_word(OUTPUT_ARCHIVE),
        shell_word(GUEST_ROOT)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_defaults_and_validates() {
        let mut remote = RemoteExecution::provider("mac");
        let spec = Spec::from_binding(&remote).unwrap();
        assert_eq!(spec.lifetime_minutes, 60);
        remote
            .properties
            .insert("sandbox".into(), json!({"memory_gb": 12}));
        assert!(Spec::from_binding(&remote).is_err());
        remote
            .properties
            .insert("sandbox".into(), json!({"xcode": "26.6", "colour": "red"}));
        assert!(Spec::from_binding(&remote).is_err());
    }

    #[test]
    fn output_paths_cannot_become_options() {
        let outputs = [WorkspacePath::root().join("-rf").unwrap()];
        assert!(pack_outputs_command(&outputs).ends_with("'./-rf'"));
    }
}
