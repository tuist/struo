//! Runs one agent step: a harness process inside the agent sandbox, which
//! reaches the network only through a step proxy that adds credentials.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::Value;
use struo_core::{
    AllowedHost, Attribution, ProxyAuditRecord, ProxyBudgets, ProxyPolicy, Redactor, ResourcePool,
    ResourceRequest, SandboxProfile, SandboxProxy, StepProxy, UpstreamPolicy,
};
use struo_frontend::loops::Agent;
use tokio::io::{AsyncRead, AsyncReadExt};
use tracing::{info, info_span, warn, Instrument};

use super::secrets::Secrets;
use super::state::AccessRecord;
use super::template::Values;

/// One agent invocation.
pub(super) struct AgentRun<'a> {
    pub(super) agent: &'a Agent,
    /// The directory the loop's package lives in, which `agent.prompt` and
    /// output schemas are relative to. Read from the definition revision.
    pub(super) package_dir: PathBuf,
    /// The worktree the agent sees, writable for `edit`, read-only
    /// otherwise.
    pub(super) worktree: PathBuf,
    pub(super) writable: bool,
    /// The task data the harness renders: the step, inputs, reasons, and
    /// what it sees. Written to the `{request}` file.
    pub(super) request: Value,
    /// Absolute path of the JSON Schema the output must match, when any.
    pub(super) output_schema: Option<PathBuf>,
    /// A fresh directory owned by this step, deleted afterwards. Holds the
    /// sandbox's home, temp, request, and output files.
    pub(super) scratch: PathBuf,
    pub(super) attribution: Attribution,
    pub(super) secrets: &'a Secrets,
    /// The command's memory budget, which the harness's declared memory is
    /// reserved from while it runs.
    pub(super) resources: Arc<ResourcePool>,
}

pub(super) struct AgentOutcome {
    /// Whether the harness exited successfully.
    pub(super) succeeded: bool,
    /// The parsed `{output}` file, when the harness wrote valid JSON.
    pub(super) output: Option<Value>,
    /// Why the step has no result, for an infrastructure failure such as a
    /// refused sandbox or a budget the proxy enforced.
    pub(super) infrastructure_error: Option<String>,
    /// The last part of the harness's output, with secrets redacted.
    pub(super) transcript: String,
    pub(super) access: Vec<AccessRecord>,
}

const MAX_PROMPT_BYTES: u64 = 256 * 1024;
const MAX_OUTPUT_BYTES: u64 = 1024 * 1024;
const MAX_SCHEMA_BYTES: u64 = 1024 * 1024;
const MAX_HOME_FILE_BYTES: u64 = 1024 * 1024;
const MAX_TRANSCRIPT_BYTES: usize = 64 * 1024;
const MAX_REQUESTS: u64 = 10_000;
const MAX_BYTES_SENT: u64 = 64 * 1024 * 1024;
const MAX_BYTES_RECEIVED: u64 = 1024 * 1024 * 1024;
/// How long the output readers may keep draining after the harness exits,
/// in case a leftover process holds the pipes open.
const READER_GRACE: Duration = Duration::from_secs(5);
const SANDBOX_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

pub(super) async fn run(run: AgentRun<'_>) -> Result<AgentOutcome> {
    let span = info_span!(
        "loop_agent",
        run_id = %run.attribution.run_id,
        step = %run.attribution.step,
        attempt = run.attribution.attempt,
        harness = %run.agent.harness,
    );
    run_agent(run).instrument(span).await
}

async fn run_agent(run: AgentRun<'_>) -> Result<AgentOutcome> {
    let agent = run.agent;
    let _permit = run
        .resources
        .acquire(ResourceRequest::new(
            1,
            agent.memory_mb.saturating_mul(1024 * 1024),
        ))
        .await;
    let prompt = read_prompt(&run.package_dir, &agent.prompt)?;
    let mut outcome = AgentOutcome {
        succeeded: false,
        output: None,
        infrastructure_error: None,
        transcript: String::new(),
        access: Vec::new(),
    };
    let mut redactor = Redactor::default();
    let proxy = match start_proxy(&run, &mut outcome.access, &mut redactor).await? {
        Ok(proxy) => proxy,
        Err(reason) => {
            outcome.infrastructure_error = Some(reason);
            return Ok(outcome);
        }
    };
    let executed = execute(&run, prompt, &proxy, &redactor, &mut outcome).await;
    let audit = proxy.audit();
    let exceeded = proxy.budget_exceeded();
    drop(proxy);
    for record in &audit {
        outcome.access.push(AccessRecord {
            kind: "request".to_string(),
            record: audit_record(record)?,
        });
    }
    let mut problems = match executed? {
        Ok(problems) => problems,
        Err(reason) => vec![reason],
    };
    problems.extend(exceeded);
    info!(
        succeeded = outcome.succeeded,
        requests = audit.len(),
        infrastructure_error = !problems.is_empty(),
        "agent step finished"
    );
    if !problems.is_empty() {
        outcome.infrastructure_error = Some(problems.join("; "));
    }
    Ok(outcome)
}

/// An infrastructure failure: why the step has no result.
type Refused<T> = std::result::Result<T, String>;

/// Resolves each upstream's credential and starts the step's proxy.
async fn start_proxy(
    run: &AgentRun<'_>,
    access: &mut Vec<AccessRecord>,
    redactor: &mut Redactor,
) -> Result<Refused<StepProxy>> {
    let agent = run.agent;
    let mut upstreams = Vec::with_capacity(agent.upstreams.len());
    for upstream in &agent.upstreams {
        let (value, record) = match run
            .secrets
            .resolve(&upstream.secret, &run.attribution)
            .await
        {
            Ok(resolved) => resolved,
            Err(error) => {
                warn!(upstream = %upstream.name, secret = %upstream.secret.name, "agent upstream secret unavailable");
                return Ok(Err(format!(
                    "the `{}` upstream's credential is unavailable: {error:#}",
                    upstream.name
                )));
            }
        };
        access.push(record);
        redactor.add(&upstream.secret.name, &value);
        upstreams.push(UpstreamPolicy {
            name: upstream.name.clone(),
            url: upstream.url.clone(),
            header: upstream.header.clone(),
            value: upstream.value.clone(),
            secret: value,
            methods: upstream.methods.clone(),
            path_prefixes: upstream.path_prefixes.clone(),
            allow_private: false,
            body: None,
        });
    }
    let allow = agent
        .allow
        .iter()
        .map(|entry| parse_allowed(entry))
        .collect::<Result<Vec<_>>>()?;

    let started = StepProxy::start(ProxyPolicy {
        upstreams,
        allow,
        budgets: ProxyBudgets {
            max_requests: MAX_REQUESTS,
            max_bytes_sent: MAX_BYTES_SENT,
            max_bytes_received: MAX_BYTES_RECEIVED,
            wall_time: Duration::from_secs(agent.timeout_seconds),
        },
        attribution: run.attribution.clone(),
    })
    .await;
    Ok(started.map_err(|error| format!("the step proxy could not start: {error}")))
}

/// The step's private files inside its scratch directory.
struct Layout {
    home: PathBuf,
    temp: PathBuf,
    request_dir: PathBuf,
    output_dir: PathBuf,
    /// The proxy socket, in a short private directory of its own: a socket
    /// path must fit in about 100 bytes, which a scratch directory inside a
    /// deep checkout does not. Removed when the step ends.
    socket: PathBuf,
    _socket_dir: tempfile::TempDir,
    request_file: PathBuf,
    output_file: PathBuf,
}

impl Layout {
    fn create(scratch: &Path) -> Result<Self> {
        let socket_dir = tempfile::Builder::new()
            .prefix("struo-")
            .tempdir()
            .context("creating a directory for the step proxy socket")?;
        let layout = Self {
            home: scratch.join("home"),
            temp: scratch.join("tmp"),
            request_dir: scratch.join("request"),
            output_dir: scratch.join("output"),
            socket: socket_dir.path().join("proxy.sock"),
            _socket_dir: socket_dir,
            request_file: scratch.join("request").join("request.json"),
            output_file: scratch.join("output").join("output.json"),
        };
        for dir in [
            &layout.home,
            &layout.temp,
            &layout.request_dir,
            &layout.output_dir,
        ] {
            create_private_dir(dir)?;
        }
        Ok(layout)
    }
}

#[cfg(unix)]
fn listen(proxy: &StepProxy, socket: &Path) -> Result<(), String> {
    proxy
        .listen_unix(socket)
        .map_err(|error| format!("the step proxy could not listen for the sandbox: {error}"))
}

#[cfg(not(unix))]
fn listen(_proxy: &StepProxy, _socket: &Path) -> Result<(), String> {
    Err("agent steps need a Unix host, because the step proxy reaches the sandbox over a Unix socket".to_owned())
}

/// Runs the harness in the sandbox and fills in the outcome. Returns the
/// infrastructure problems found after it ran.
async fn execute(
    run: &AgentRun<'_>,
    prompt: String,
    proxy: &StepProxy,
    redactor: &Redactor,
    outcome: &mut AgentOutcome,
) -> Result<Refused<Vec<String>>> {
    let agent = run.agent;
    let layout = Layout::create(&run.scratch)?;
    if let Err(problem) = listen(proxy, &layout.socket) {
        return Ok(Err(problem));
    }
    std::fs::write(&layout.request_file, serde_json::to_vec(&run.request)?)
        .with_context(|| format!("writing `{}`", layout.request_file.display()))?;

    let host_home = std::env::var_os("HOME").map(PathBuf::from);
    let host_path = std::env::var_os("PATH");
    let excluded = [run.worktree.clone(), run.scratch.clone()];
    let Some(program) = find_program(&agent.program, host_path.as_deref(), &excluded)
        .and_then(|program| program.canonicalize().ok())
    else {
        return Ok(Err(format!(
            "the `{}` harness needs `{}`, which isn't on this machine's PATH; install it or set the harness's program to an absolute path",
            agent.harness, agent.program
        )));
    };
    let program_text = path_text(&program)?;
    let profile = sandbox_profile(
        run,
        &layout,
        proxy,
        host_home.as_deref(),
        host_path.as_deref(),
        &excluded,
    );
    let (args, env) = command_line(run, prompt, &layout, proxy, &program)?;
    let mut command =
        match struo_core::sandboxed_command(&profile, &program_text, &args, &env, &run.worktree) {
            Ok(command) => command,
            Err(error) => {
                warn!("agent sandbox refused");
                return Ok(Err(format!(
                    "the agent sandbox can't be enforced here, so the step doesn't run: {:#}",
                    anyhow::Error::new(error)
                )));
            }
        };
    // The sandbox insists on an empty home when it checks the profile, so
    // the harness's files go in only after the command is built.
    if let Some(host_home) = &host_home {
        copy_home_files(&agent.home_files, host_home, &layout.home);
    }
    command.kill_on_drop(true);
    let (status, transcript, mut problems) = match supervise(command, agent.timeout_seconds).await {
        Ok(supervised) => supervised,
        Err(reason) => return Ok(Err(reason)),
    };
    if let Err(error) = struo_core::reap_sandboxed_processes(&profile) {
        problems.push(format!(
            "a process the harness started outlived it: {:#}",
            anyhow::Error::new(error)
        ));
    }
    outcome.succeeded = status.is_some_and(|status| status.success());
    let mut transcript = String::from_utf8_lossy(&transcript).into_owned();
    match read_output(&layout.output_file, run.output_schema.as_deref(), redactor) {
        Ok(output) => outcome.output = output,
        Err(note) => {
            warn!("agent output rejected");
            transcript.push_str("\nstruo: ");
            transcript.push_str(&note);
        }
    }
    outcome.transcript = redactor.redact(&transcript).into_owned();
    Ok(Ok(problems))
}

fn sandbox_profile(
    run: &AgentRun<'_>,
    layout: &Layout,
    proxy: &StepProxy,
    host_home: Option<&Path>,
    host_path: Option<&OsStr>,
    excluded: &[PathBuf],
) -> SandboxProfile {
    let mut writable = vec![layout.output_dir.clone()];
    if run.writable {
        writable.push(run.worktree.clone());
    }
    let mut read_only: Vec<PathBuf> = run
        .agent
        .read_only
        .iter()
        .filter_map(|entry| expand_read_only(entry, host_home, host_path, excluded))
        .collect();
    read_only.push(run.package_dir.clone());
    read_only.push(layout.request_dir.clone());
    if let Some(dir) = run.output_schema.as_deref().and_then(Path::parent) {
        read_only.push(dir.to_path_buf());
    }
    if !run.writable {
        read_only.push(run.worktree.clone());
    }
    SandboxProfile {
        read_only: without_covered(read_only, &writable),
        writable,
        home: layout.home.clone(),
        temp: layout.temp.clone(),
        proxy: Some(SandboxProxy {
            socket: layout.socket.clone(),
            port: proxy.address().port(),
            url: proxy.proxy_url(),
        }),
        caches: Vec::new(),
    }
}

/// The harness's arguments and environment with placeholders replaced.
fn command_line(
    run: &AgentRun<'_>,
    prompt: String,
    layout: &Layout,
    proxy: &StepProxy,
    program: &Path,
) -> Result<(Vec<String>, BTreeMap<String, String>)> {
    let agent = run.agent;
    let mut values = Values::default();
    values.fixed.insert("prompt", prompt);
    values
        .fixed
        .insert("request", path_text(&layout.request_file)?);
    values
        .fixed
        .insert("output", path_text(&layout.output_file)?);
    values.fixed.insert(
        "output_schema",
        run.output_schema
            .as_deref()
            .map(path_text)
            .transpose()?
            .unwrap_or_default(),
    );
    values
        .fixed
        .insert("model", agent.model.clone().unwrap_or_default());
    values.prefixed.insert(
        "upstream",
        Box::new(move |name: &str| {
            proxy.upstream_url(name).with_context(|| {
                format!("`{{upstream:{name}}}` names no upstream the harness declares")
            })
        }),
    );
    let args = render_args(&values, &agent.args)?;
    let mut env = BTreeMap::new();
    for (name, value) in &agent.env {
        env.insert(name.clone(), values.substitute(value)?);
    }
    if !env.contains_key("PATH") {
        let path = match program.parent() {
            Some(bin) => format!("{}:{SANDBOX_PATH}", path_text(bin)?),
            None => SANDBOX_PATH.to_string(),
        };
        env.insert("PATH".into(), path);
    }
    Ok((args, env))
}

/// Spawns the sandboxed harness and waits for it within its timeout,
/// keeping the last part of its output. Returns its exit status, when it
/// exited, its output, and any problems.
async fn supervise(
    mut command: tokio::process::Command,
    timeout_seconds: u64,
) -> Refused<(Option<std::process::ExitStatus>, Vec<u8>, Vec<String>)> {
    let started = Instant::now();
    let mut child = struo_core::spawn_sandboxed_command(&mut command)
        .map_err(|error| format!("the agent sandbox could not start: {error}"))?;
    info!("agent harness started");
    let ring = Arc::new(Mutex::new(VecDeque::new()));
    let readers: Vec<_> = [
        child
            .stdout
            .take()
            .map(|out| tokio::spawn(pump(out, Arc::clone(&ring)))),
        child
            .stderr
            .take()
            .map(|err| tokio::spawn(pump(err, Arc::clone(&ring)))),
    ]
    .into_iter()
    .flatten()
    .collect();

    let mut problems = Vec::new();
    let status =
        match tokio::time::timeout(Duration::from_secs(timeout_seconds), child.wait()).await {
            Ok(Ok(status)) => Some(status),
            Ok(Err(error)) => {
                problems.push(format!("waiting for the harness failed: {error}"));
                None
            }
            Err(_) => {
                let _ = child.kill().await;
                problems.push(format!(
                    "the harness timed out after {timeout_seconds} seconds"
                ));
                None
            }
        };
    for reader in readers {
        let abort = reader.abort_handle();
        if tokio::time::timeout(READER_GRACE, reader).await.is_err() {
            abort.abort();
        }
    }
    info!(
        exit_code = status.and_then(|status| status.code()),
        elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "agent harness exited"
    );
    let ring = std::mem::take(&mut *ring.lock().unwrap_or_else(PoisonError::into_inner));
    Ok((status, Vec::from(ring), problems))
}

/// The prompt text, or nothing for a fixed command, which has no prompt.
fn read_prompt(package_dir: &Path, prompt: &str) -> Result<String> {
    if prompt.is_empty() {
        return Ok(String::new());
    }
    let path = package_dir.join(relative_inside(prompt)?);
    let bytes = read_bounded(&path, MAX_PROMPT_BYTES)
        .with_context(|| format!("reading the prompt `{}`", path.display()))?
        .with_context(|| {
            format!(
                "the prompt `{}` is larger than {MAX_PROMPT_BYTES} bytes",
                path.display()
            )
        })?;
    String::from_utf8(bytes).with_context(|| format!("the prompt `{}` isn't UTF-8", path.display()))
}

/// `path` when it is relative and stays inside the directory it is joined to.
fn relative_inside(path: &str) -> Result<&Path> {
    let relative = Path::new(path);
    if path.is_empty()
        || !relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        bail!("`{path}` must be a relative path without `..`");
    }
    Ok(relative)
}

/// The file's contents, or `None` when it is larger than `limit`.
fn read_bounded(path: &Path, limit: u64) -> std::io::Result<Option<Vec<u8>>> {
    read_bounded_from(std::fs::File::open(path)?, limit)
}

fn read_bounded_from(file: std::fs::File, limit: u64) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

fn parse_allowed(entry: &str) -> Result<AllowedHost> {
    let parsed = entry.rsplit_once(':').and_then(|(host, port)| {
        let host = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host);
        Some((host, port.parse::<u16>().ok()?))
    });
    match parsed {
        Some((host, port)) if !host.is_empty() => Ok(AllowedHost {
            host: host.to_string(),
            port,
            allow_private: false,
        }),
        _ => bail!(
            "allowed host `{entry}` must be written as `host:port`, such as `example.com:443`"
        ),
    }
}

/// The program on `path` named `name`, or `name` itself when it is a path.
/// Directories inside `excluded` are skipped, so a program the agent could
/// have written never runs as the harness.
fn find_program(name: &str, path: Option<&OsStr>, excluded: &[PathBuf]) -> Option<PathBuf> {
    if name.contains('/') {
        let program = Path::new(name);
        return (program.is_absolute() && is_executable(program)).then(|| program.to_path_buf());
    }
    let excluded: Vec<PathBuf> = excluded
        .iter()
        .map(|dir| dir.canonicalize().unwrap_or_else(|_| dir.clone()))
        .collect();
    std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .filter(|dir| {
            let dir = dir.canonicalize().unwrap_or_else(|_| dir.clone());
            !excluded.iter().any(|root| dir.starts_with(root))
        })
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

/// A harness's read-only entry as a host path: `~/` under `home`,
/// `{which:<program>}` as the program's real path, and
/// `{which_root:<program>}` two directories above it. Entries that don't
/// exist, and ones the system paths already show, are skipped.
fn expand_read_only(
    entry: &str,
    home: Option<&Path>,
    path: Option<&OsStr>,
    excluded: &[PathBuf],
) -> Option<PathBuf> {
    let which = |program: &str| {
        find_program(program, path, excluded).and_then(|program| program.canonicalize().ok())
    };
    let expanded = if let Some(rest) = entry.strip_prefix("~/") {
        home?.join(relative_inside(rest).ok()?)
    } else if let Some(program) = entry
        .strip_prefix("{which:")
        .and_then(|rest| rest.strip_suffix('}'))
    {
        which(program)?
    } else if let Some(program) = entry
        .strip_prefix("{which_root:")
        .and_then(|rest| rest.strip_suffix('}'))
    {
        which(program)?.parent()?.parent()?.to_path_buf()
    } else {
        PathBuf::from(entry)
    };
    if !expanded.is_absolute() || !expanded.exists() {
        return None;
    }
    let system = struo_core::system_paths()
        .iter()
        .any(|system| Path::new(system).starts_with(&expanded));
    (!system).then_some(expanded)
}

/// `read_only` without duplicates and without paths inside a writable one,
/// which the sandbox shows anyway.
fn without_covered(read_only: Vec<PathBuf>, writable: &[PathBuf]) -> Vec<PathBuf> {
    let mut kept: Vec<PathBuf> = Vec::with_capacity(read_only.len());
    for path in read_only {
        if !writable.iter().any(|root| path.starts_with(root)) && !kept.contains(&path) {
            kept.push(path);
        }
    }
    kept
}

/// Substituted arguments. An argument that was only `{model}` is dropped
/// when no model is set, rather than passed as an empty string.
fn render_args(values: &Values<'_>, args: &[String]) -> Result<Vec<String>> {
    let mut rendered = Vec::with_capacity(args.len());
    for arg in args {
        let value = values.substitute(arg)?;
        if value.is_empty() && arg == "{model}" {
            continue;
        }
        rendered.push(value);
    }
    Ok(rendered)
}

fn path_text(path: &Path) -> Result<String> {
    path.to_str()
        .map(str::to_owned)
        .with_context(|| format!("`{}` must be a UTF-8 path", path.display()))
}

fn create_private_dir(path: &Path) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .with_context(|| format!("creating `{}`", path.display()))
}

/// Copies the harness's files from the user's home into the sandbox's
/// home. Missing entries, non-files, and large files are skipped.
fn copy_home_files(files: &[String], host_home: &Path, home: &Path) {
    for file in files {
        let Ok(relative) = relative_inside(file) else {
            warn!(file = %file, "skipping a home file outside the home directory");
            continue;
        };
        let source = host_home.join(relative);
        let Ok(metadata) = std::fs::metadata(&source) else {
            continue;
        };
        if !metadata.is_file() || metadata.len() > MAX_HOME_FILE_BYTES {
            warn!(file = %file, "skipping a home file that isn't a small regular file");
            continue;
        }
        let Ok(Some(bytes)) = read_bounded(&source, MAX_HOME_FILE_BYTES) else {
            continue;
        };
        let destination = home.join(relative);
        let copied = destination
            .parent()
            .map_or(Ok(()), create_private_dir)
            .and_then(|()| write_private(&destination, &bytes));
        if copied.is_err() {
            warn!(file = %file, "copying a home file into the sandbox failed");
        }
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    std::io::Write::write_all(&mut file, bytes)?;
    Ok(())
}

async fn pump(mut reader: impl AsyncRead + Unpin, ring: Arc<Mutex<VecDeque<u8>>>) {
    let mut buffer = [0_u8; 8192];
    while let Ok(read @ 1..) = reader.read(&mut buffer).await {
        let mut ring = ring.lock().unwrap_or_else(PoisonError::into_inner);
        ring.extend(&buffer[..read]);
        let excess = ring.len().saturating_sub(MAX_TRANSCRIPT_BYTES);
        ring.drain(..excess);
    }
}

/// A proxy audit record as stored with the run, never with a query string.
fn audit_record(record: &ProxyAuditRecord) -> Result<Value> {
    let mut value = serde_json::to_value(record)?;
    strip_query(&mut value);
    Ok(value)
}

fn strip_query(record: &mut Value) {
    if let Some(Value::String(path)) = record.get_mut("path") {
        if let Some(query) = path.find('?') {
            path.truncate(query);
        }
    }
}

/// The harness's output, `None` when it wrote none, or why it was rejected.
fn read_output(
    path: &Path,
    schema: Option<&Path>,
    redactor: &Redactor,
) -> std::result::Result<Option<Value>, String> {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return Ok(None);
    };
    if !metadata.is_file() {
        return Err("the output must be a regular file".into());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let bytes = options
        .open(path)
        .and_then(|file| read_bounded_from(file, MAX_OUTPUT_BYTES))
        .map_err(|error| format!("reading the output failed: {error}"))?
        .ok_or_else(|| format!("the output is larger than {MAX_OUTPUT_BYTES} bytes"))?;
    if let Some(secret) = redactor.find(&bytes) {
        return Err(format!(
            "the output contains the value of secret `{secret}`"
        ));
    }
    let output: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("the output isn't JSON: {error}"))?;
    if let Some(schema) = schema {
        let schema = read_bounded(schema, MAX_SCHEMA_BYTES)
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .ok_or_else(|| format!("the output schema `{}` can't be read", schema.display()))?;
        check_top_level_type(&schema, &output)?;
    }
    Ok(Some(output))
}

/// Checks the output against the schema's top-level `type` only.
fn check_top_level_type(schema: &Value, output: &Value) -> std::result::Result<(), String> {
    let allowed: Vec<&str> = match schema.get("type") {
        Some(Value::String(kind)) => vec![kind.as_str()],
        Some(Value::Array(kinds)) => kinds.iter().filter_map(Value::as_str).collect(),
        _ => return Ok(()),
    };
    let matches = |kind: &str| match kind {
        "object" => output.is_object(),
        "array" => output.is_array(),
        "string" => output.is_string(),
        "number" => output.is_number(),
        "integer" => output.is_i64() || output.is_u64(),
        "boolean" => output.is_boolean(),
        "null" => output.is_null(),
        _ => true,
    };
    if allowed.iter().any(|kind| matches(kind)) {
        Ok(())
    } else {
        Err(format!(
            "the output must be of type {} as its schema says",
            allowed.join(" or ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn executable(dir: &Path, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn program_lookup_skips_excluded_directories() {
        let (workspace, tools) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let planted = workspace.path().join("bin");
        std::fs::create_dir(&planted).unwrap();
        executable(&planted, "harness");
        let real = executable(tools.path(), "harness");
        let path = std::env::join_paths([&planted, &tools.path().to_path_buf()]).unwrap();
        let excluded = [workspace.path().to_path_buf()];
        assert_eq!(
            find_program("harness", Some(&path), &excluded),
            Some(real.clone())
        );
        assert_eq!(
            find_program("harness", Some(&path), &[]),
            Some(planted.join("harness"))
        );
        assert_eq!(find_program("missing", Some(&path), &excluded), None);
        assert_eq!(
            find_program(real.to_str().unwrap(), None, &excluded),
            Some(real)
        );
        assert_eq!(find_program("./harness", Some(&path), &excluded), None);
    }

    #[cfg(unix)]
    #[test]
    fn read_only_entries_expand_home_and_programs() {
        let (home, tools) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir_all(home.path().join(".config/harness")).unwrap();
        let install = tools.path().join("harness/versions");
        std::fs::create_dir_all(&install).unwrap();
        let program = executable(&install, "harness");
        let path = install.clone().into_os_string();
        let expand = |entry: &str| expand_read_only(entry, Some(home.path()), Some(&path), &[]);

        assert_eq!(
            expand("~/.config/harness"),
            Some(home.path().join(".config/harness"))
        );
        assert_eq!(expand("~/.missing"), None);
        assert_eq!(expand("~/../escape"), None);
        assert_eq!(
            expand("{which:harness}"),
            Some(program.canonicalize().unwrap())
        );
        assert_eq!(
            expand("{which_root:harness}"),
            Some(tools.path().join("harness").canonicalize().unwrap())
        );
        assert_eq!(expand("{which:missing}"), None);
        assert_eq!(
            expand(tools.path().to_str().unwrap()),
            Some(tools.path().into())
        );
        assert_eq!(expand("relative/path"), None);
        assert_eq!(expand("/usr"), None);
    }

    #[test]
    fn an_unset_model_drops_its_argument() {
        let args: Vec<String> = ["-p", "{prompt}", "--model", "{model}", "{model}-x"]
            .map(String::from)
            .to_vec();
        let mut values = Values::default();
        values.fixed.insert("prompt", "Fix it".into());
        values.fixed.insert("model", String::new());
        assert_eq!(
            render_args(&values, &args).unwrap(),
            ["-p", "Fix it", "--model", "-x"]
        );
        values.fixed.insert("model", "large".into());
        assert_eq!(
            render_args(&values, &args).unwrap(),
            ["-p", "Fix it", "--model", "large", "large-x"]
        );
    }

    #[test]
    fn audit_paths_never_keep_a_query() {
        let mut record = serde_json::json!({"target": "forge", "path": "/v1/messages?token=x"});
        strip_query(&mut record);
        assert_eq!(record["path"], "/v1/messages");
        let mut tunnel = serde_json::json!({"target": "example.com:443", "path": null});
        strip_query(&mut tunnel);
        assert_eq!(tunnel["path"], Value::Null);
    }

    #[test]
    fn allowed_hosts_need_a_port() {
        let host = parse_allowed("example.com:443").unwrap();
        assert_eq!((host.host.as_str(), host.port), ("example.com", 443));
        assert_eq!(parse_allowed("[::1]:8080").unwrap().host, "::1");
        assert!(parse_allowed("example.com").is_err());
        assert!(parse_allowed(":443").is_err());
    }

    #[test]
    fn read_only_paths_inside_writable_ones_are_dropped() {
        let kept = without_covered(
            vec!["/w/pkg".into(), "/r".into(), "/r".into(), "/w".into()],
            &["/w".into()],
        );
        assert_eq!(kept, [PathBuf::from("/r")]);
    }

    #[test]
    fn a_fixed_command_has_no_prompt() {
        assert_eq!(read_prompt(Path::new("/nonexistent"), "").unwrap(), "");
        assert!(read_prompt(Path::new("/"), "../etc/passwd").is_err());
    }

    #[test]
    fn output_type_follows_the_schema() {
        let object = serde_json::json!({"type": "object"});
        assert!(check_top_level_type(&object, &serde_json::json!({})).is_ok());
        assert!(check_top_level_type(&object, &serde_json::json!([])).is_err());
        let either = serde_json::json!({"type": ["array", "null"]});
        assert!(check_top_level_type(&either, &Value::Null).is_ok());
        assert!(check_top_level_type(&serde_json::json!({}), &serde_json::json!(1)).is_ok());
    }
}
