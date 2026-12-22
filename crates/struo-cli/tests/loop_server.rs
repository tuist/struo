//! A server runs loops end to end: `struo loop activation --publish` uploads
//! the loops a server may start, `struo loop start` asks it for a run at a
//! commit, and `struo loop work` advances that run as the server's worker,
//! waiting on grants only a person on the server gives, reporting every step,
//! and stopping when another worker takes the run's lease. Spawns the real
//! binary against an in-process discovery document, event service, and loop
//! run service.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

use futures::{SinkExt, Stream};
use serde_json::Value;
use struo_events_client::proto::{
    loop_run_service_server::{LoopRunService, LoopRunServiceServer},
    run_event::Payload,
    run_event_service_server::{RunEventService, RunEventServiceServer},
    AckDisposition, AcquireLoopRunRequest, AnswerLoopStepRequest, ArgvHashKey, BatchAck,
    CheckLoopGrantRequest, ContinueLoopRunRequest, GetArgvHashKeyRequest, GetRunAckRequest,
    GetServerCapabilitiesRequest, LoopGrantState, LoopRunHandle, LoopRunLease,
    PublishLoopActivationRequest, PublishLoopActivationResponse, RunEventAck, RunEventBatch,
    RunFinalization, SaveLoopRunRequest, SaveLoopRunResponse, ServerCapabilities,
    StartLoopRunRequest,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tonic::{Request, Response, Status, Streaming};

#[path = "support/cache_miss.rs"]
mod cache_miss;

const KINDS: &str = r#"
def _impl(ctx):
    run_action(
        argv = ["/bin/sh", "-c", "test $(wc -l < app.txt) -ge 2 && touch ok"],
        inputs = ["app.txt"],
        outputs = ["ok"],
        identifier = "check",
    )
    return {}

line_check = target_kind(verbs = [verb("test", ["default"])], impl = _impl)
"#;

const LOOP: &str = r#"
loop(
    name = "grow",
    inputs = {"issue": "issue.json"},
    key = "issue.number",
    base_branch = "main",
    max_retries = 2,
    steps = [
        require(granted("write-code", by = "maintainers")),
        edit("write", command = ["/bin/sh", "-c", "echo line >> app.txt"]),
        test(["check"]),
        require(passed("test"), else_back_to = "write"),
    ],
)

loop(
    name = "verify",
    inputs = {"issue": "issue.json"},
    key = "issue.number",
    steps = [
        require(granted("run-checks", by = "maintainers")),
        test(["check"]),
        require(observed("forge-green", observe = command(
            ["/bin/sh", "-c", "test -n \"$FORGE_TOKEN\" && printf '{\"state\": \"holds\", \"revision\": \"%s\"}' \"$1\"", "sh", "{revision}"],
            secrets = {"FORGE_TOKEN": secret("forge", source = secret_from_env("FORGE_TOKEN"))},
        ))),
    ],
)

def confirm(inputs):
    permission("send-code", by = "maintainers", agents = [amp(prompt = "write.md")])
    for attempt in range(2):
        answer = ask_person("confirm", question = "Is attempt %d fine?" % attempt)
        if answer.ok:
            return
    fail("declined: " + answer.note)

loop(name = "confirm", inputs = {"issue": "issue.json"}, key = "issue.number", run = confirm)
"#;

#[derive(Default)]
struct ServerRun {
    loop_target: String,
    key: String,
    commit: String,
    definition_revision: String,
    inputs_json: String,
    state_json: String,
    status: String,
    epoch: u64,
    answers: BTreeMap<String, Value>,
    /// The single-use token the next worker acquires the lease with.
    launch_token: String,
    /// The current epoch's worker token.
    worker_token: String,
}

#[derive(Default)]
struct State {
    payloads: Vec<Payload>,
    activation: Option<PublishLoopActivationRequest>,
    runs: BTreeMap<String, ServerRun>,
    /// The latest request per run and grant name, as (digest, request).
    requests: BTreeMap<(String, String), (String, Value)>,
    /// Grants a person gave, as the digest they were given for.
    grants: BTreeMap<(String, String), String>,
    /// Another worker takes the lease on the next save.
    steal_on_save: bool,
    /// The bearer token of each event stream that reported a loop run.
    loop_stream_tokens: Vec<String>,
}

fn bearer<T>(request: &Request<T>) -> String {
    request
        .metadata()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .trim_start_matches("Bearer ")
        .to_string()
}

#[derive(Clone, Default)]
struct Server {
    state: Arc<Mutex<State>>,
}

impl Server {
    /// Starts a worker for `run`: mints the launch token it acquires with.
    fn launch(&self, run: &str) -> String {
        let mut state = self.state.lock().unwrap();
        let run_state = state.runs.get_mut(run).unwrap();
        run_state.launch_token = format!("launch-{run}-{}", run_state.epoch + 1);
        run_state.launch_token.clone()
    }

    /// Fails unless `request` carries the run's current worker token.
    fn check_worker<T>(run: &ServerRun, request: &Request<T>) -> Result<(), Status> {
        let token = bearer(request);
        if !run.worker_token.is_empty() && token == run.worker_token {
            Ok(())
        } else if token.starts_with("worker-") {
            Err(Status::failed_precondition(
                "the lease passed to another worker",
            ))
        } else {
            Err(Status::unauthenticated(
                "loop run state takes only a worker token",
            ))
        }
    }

    /// A maintainer grants exactly what the run asked for last.
    fn grant(&self, run: &str, name: &str) {
        let mut state = self.state.lock().unwrap();
        let key = (run.to_string(), name.to_string());
        let digest = state.requests[&key].0.clone();
        state.grants.insert(key, digest);
    }

    fn request(&self, run: &str, name: &str) -> Value {
        self.state.lock().unwrap().requests[&(run.to_string(), name.to_string())]
            .1
            .clone()
    }

    fn payloads(&self) -> Vec<Payload> {
        self.state.lock().unwrap().payloads.clone()
    }

    fn handle(id: &str, run: &ServerRun) -> LoopRunHandle {
        LoopRunHandle {
            loop_run_id: id.to_string(),
            key: run.key.clone(),
            definition_revision: run.definition_revision.clone(),
            status_url: format!("https://server.test/runs/{id}"),
            status: run.status.clone(),
        }
    }
}

#[tonic::async_trait]
impl LoopRunService for Server {
    async fn start_loop_run(
        &self,
        request: Request<StartLoopRunRequest>,
    ) -> Result<Response<LoopRunHandle>, Status> {
        let request = request.into_inner();
        let mut state = self.state.lock().unwrap();
        let activation = state
            .activation
            .as_ref()
            .ok_or_else(|| Status::failed_precondition("no activated definition"))?;
        let activated = activation
            .loops
            .iter()
            .find(|entry| entry.loop_target == request.loop_target)
            .ok_or_else(|| Status::not_found("the loop is not activated"))?;
        let inputs: Value = serde_json::from_str(&request.inputs_json)
            .map_err(|_| Status::invalid_argument("inputs are not JSON"))?;
        let key = activated
            .key_path
            .split('.')
            .fold(&inputs, |value, part| &value[part])
            .to_string();
        let revision = activation.revision.clone();
        if let Some((id, run)) = state
            .runs
            .iter()
            .find(|(_, run)| run.loop_target == request.loop_target && run.key == key)
        {
            return Ok(Response::new(Self::handle(id, run)));
        }
        let id = format!("run-{}", state.runs.len() + 1);
        let run = ServerRun {
            loop_target: request.loop_target,
            key,
            commit: request.commit,
            definition_revision: revision,
            inputs_json: request.inputs_json,
            status: "queued".to_string(),
            ..ServerRun::default()
        };
        let handle = Self::handle(&id, &run);
        state.runs.insert(id, run);
        Ok(Response::new(handle))
    }

    async fn continue_loop_run(
        &self,
        request: Request<ContinueLoopRunRequest>,
    ) -> Result<Response<LoopRunHandle>, Status> {
        let id = request.into_inner().loop_run_id;
        let state = self.state.lock().unwrap();
        let run = state
            .runs
            .get(&id)
            .ok_or_else(|| Status::not_found("no such run"))?;
        Ok(Response::new(Self::handle(&id, run)))
    }

    async fn answer_loop_step(
        &self,
        request: Request<AnswerLoopStepRequest>,
    ) -> Result<Response<LoopRunHandle>, Status> {
        let request = request.into_inner();
        let mut state = self.state.lock().unwrap();
        let run = state
            .runs
            .get_mut(&request.loop_run_id)
            .ok_or_else(|| Status::not_found("no such run"))?;
        run.answers.insert(
            request.step,
            serde_json::from_str(&request.answer_json).unwrap(),
        );
        Ok(Response::new(Self::handle(&request.loop_run_id, run)))
    }

    async fn acquire_loop_run(
        &self,
        request: Request<AcquireLoopRunRequest>,
    ) -> Result<Response<LoopRunLease>, Status> {
        let token = bearer(&request);
        let id = request.into_inner().loop_run_id;
        let mut guard = self.state.lock().unwrap();
        let state = &mut *guard;
        let run = state
            .runs
            .get_mut(&id)
            .ok_or_else(|| Status::not_found("no such run"))?;
        if run.launch_token.is_empty() || token != run.launch_token {
            return Err(Status::unauthenticated(
                "acquiring a run takes its launch token, once",
            ));
        }
        run.launch_token.clear();
        run.epoch += 1;
        run.worker_token = format!("worker-{id}-{}", run.epoch);
        Ok(Response::new(LoopRunLease {
            loop_run_id: id,
            lease_epoch: run.epoch,
            loop_target: run.loop_target.clone(),
            key: run.key.clone(),
            commit: run.commit.clone(),
            definition_revision: run.definition_revision.clone(),
            inputs_json: run.inputs_json.clone(),
            state_json: run.state_json.clone(),
            answers_json: serde_json::to_string(&run.answers).unwrap(),
            worker_token: run.worker_token.clone(),
            fenced: false,
            definition_digest: state
                .activation
                .as_ref()
                .and_then(|activation| {
                    activation
                        .loops
                        .iter()
                        .find(|entry| entry.loop_target == run.loop_target)
                })
                .map_or_default(|entry| entry.definition_digest.clone()),
        }))
    }

    async fn save_loop_run(
        &self,
        request: Request<SaveLoopRunRequest>,
    ) -> Result<Response<SaveLoopRunResponse>, Status> {
        let mut state = self.state.lock().unwrap();
        let steal = std::mem::take(&mut state.steal_on_save);
        let run = state
            .runs
            .get_mut(&request.get_ref().loop_run_id)
            .ok_or_else(|| Status::not_found("no such run"))?;
        if steal {
            run.epoch += 1;
            run.worker_token = format!("worker-{}-{}", request.get_ref().loop_run_id, run.epoch);
        }
        Self::check_worker(run, &request)?;
        let request = request.into_inner();
        if request.lease_epoch != run.epoch {
            return Err(Status::failed_precondition(
                "the lease passed to another worker",
            ));
        }
        run.state_json = request.state_json;
        run.status = request.status;
        Ok(Response::new(SaveLoopRunResponse {}))
    }

    async fn check_loop_grant(
        &self,
        request: Request<CheckLoopGrantRequest>,
    ) -> Result<Response<LoopGrantState>, Status> {
        let mut state = self.state.lock().unwrap();
        let run = state
            .runs
            .get(&request.get_ref().loop_run_id)
            .ok_or_else(|| Status::not_found("no such run"))?;
        Self::check_worker(run, &request)?;
        let request = request.into_inner();
        let key = (request.loop_run_id.clone(), request.name.clone());
        state.requests.insert(
            key.clone(),
            (
                request.digest.clone(),
                serde_json::from_str(&request.request_json).unwrap(),
            ),
        );
        let granted = state.grants.get(&key) == Some(&request.digest);
        Ok(Response::new(LoopGrantState {
            granted,
            granted_by: if granted {
                "maria".to_string()
            } else {
                String::new()
            },
            granted_at_epoch_ms: 1,
        }))
    }

    async fn publish_loop_activation(
        &self,
        request: Request<PublishLoopActivationRequest>,
    ) -> Result<Response<PublishLoopActivationResponse>, Status> {
        self.state.lock().unwrap().activation = Some(request.into_inner());
        Ok(Response::new(PublishLoopActivationResponse {}))
    }
}

#[tonic::async_trait]
impl RunEventService for Server {
    async fn get_server_capabilities(
        &self,
        _: Request<GetServerCapabilitiesRequest>,
    ) -> Result<Response<ServerCapabilities>, Status> {
        Ok(Response::new(ServerCapabilities {
            supported_protocol_versions: vec!["1.0".into()],
            max_batch_bytes: 65_536,
            max_event_bytes: 8_192,
            max_unacked_events: 4_096,
            max_log_chunk_bytes: 16_384,
            required_features: vec![],
            log_ingestion_available: true,
            raw_event_retention_available: true,
            finalization_grace_ms: 2_000,
            dedup_retention_seconds: 86_400,
            safe_literal_allowlist_version: "2026.09.03-v1".into(),
            supported_features: vec!["loop_runs.v1".into(), "secret_access.v1".into()],
        }))
    }

    async fn get_argv_hash_key(
        &self,
        _: Request<GetArgvHashKeyRequest>,
    ) -> Result<Response<ArgvHashKey>, Status> {
        Ok(Response::new(ArgvHashKey {
            key_id: "test-key".into(),
            key_bytes: vec![0; 32],
            expires_at_epoch_ms: i64::MAX,
            grace_after_expiry_ms: 60_000,
        }))
    }

    type PublishRunEventsStream =
        Pin<Box<dyn Stream<Item = Result<BatchAck, Status>> + Send + 'static>>;

    async fn publish_run_events(
        &self,
        request: Request<Streaming<RunEventBatch>>,
    ) -> Result<Response<Self::PublishRunEventsStream>, Status> {
        let token = bearer(&request);
        let mut inbound = request.into_inner();
        let state = self.state.clone();
        let (mut tx, rx) = futures::channel::mpsc::channel(32);
        tokio::spawn(async move {
            while let Ok(Some(batch)) = inbound.message().await {
                {
                    let mut recorded = state.lock().unwrap();
                    if batch
                        .events
                        .iter()
                        .any(|event| matches!(event.payload, Some(Payload::LoopRunAdvanced(_))))
                    {
                        recorded.loop_stream_tokens.push(token.clone());
                    }
                    recorded.payloads.extend(
                        batch
                            .events
                            .iter()
                            .filter_map(|event| event.payload.clone()),
                    );
                }
                let acked_seq = batch
                    .events
                    .last()
                    .map_or(batch.seq_from.saturating_sub(1), |event| event.seq);
                let ack = BatchAck {
                    run_id: batch.run_id,
                    batch_id: batch.batch_id,
                    disposition: AckDisposition::Accepted as i32,
                    acked_seq,
                    expected_next_seq: acked_seq + 1,
                    observed_high_water_seq: 0,
                    retry_after_ms: 0,
                    max_in_flight_batches: 0,
                    finalization: RunFinalization::Active as i32,
                    dashboard_url: String::new(),
                };
                if tx.send(Ok(ack)).await.is_err() {
                    return;
                }
            }
        });
        Ok(Response::new(Box::pin(rx)))
    }

    async fn get_run_ack(
        &self,
        request: Request<GetRunAckRequest>,
    ) -> Result<Response<RunEventAck>, Status> {
        Ok(Response::new(RunEventAck {
            run_id: request.into_inner().run_id,
            acked_seq: 0,
            expected_next_seq: 1,
            observed_high_water_seq: 0,
            finalization: RunFinalization::Active as i32,
            dashboard_url: String::new(),
        }))
    }
}

/// Serves both services and a discovery document; returns the base URL.
async fn serve(server: Server) -> String {
    let grpc = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let grpc_port = grpc.local_addr().unwrap().port();
    let incoming = futures::stream::unfold(grpc, |listener| async move {
        let accepted = listener.accept().await.map(|(socket, _)| socket);
        Some((accepted, listener))
    });
    tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(RunEventServiceServer::new(server.clone()))
            .add_service(LoopRunServiceServer::new(server))
            .serve_with_incoming(incoming),
    );
    let cache_body = serde_json::json!({"endpoints": [cache_miss::endpoint().await]}).to_string();
    let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_port = http.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = http.accept().await else {
                return;
            };
            let cache_body = cache_body.clone();
            tokio::spawn(async move {
                let mut request = vec![0_u8; 4096];
                let read = socket.read(&mut request).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]);
                let body = if request.starts_with("GET /.well-known/struo ") {
                    format!("{{\"events\":[\"grpc://127.0.0.1:{grpc_port}\"]}}")
                } else {
                    cache_body
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    format!("http://127.0.0.1:{http_port}")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn workspace(url: &str) -> tempfile::TempDir {
    let workspace = tempfile::tempdir().unwrap();
    let dir = workspace.path();
    git(dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join(".gitignore"), ".struo/\n").unwrap();
    fs::write(dir.join("kinds.star"), KINDS).unwrap();
    fs::write(
        dir.join("struo.toml"),
        format!(
            "[modules]\npaths = [\"kinds.star\"]\n\n[infrastructure.cache]\nprovider = \"tuist\"\n\n[infrastructures.tuist]\nkind = \"tuist\"\nurl = \"{url}\"\naccount = \"acme\"\nproject = \"app\"\n\n[[target]]\nname = \"check\"\nkind = \"line_check\"\n"
        ),
    )
    .unwrap();
    fs::write(dir.join("app.txt"), "").unwrap();
    fs::create_dir_all(dir.join("loops")).unwrap();
    fs::write(dir.join("loops/struo.star"), LOOP).unwrap();
    fs::write(dir.join("loops/issue.json"), r#"{"type": "object"}"#).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "init"]);
    workspace
}

async fn struo(dir: &Path, home: &Path, args: &[&str]) -> (Output, Value) {
    let dir: PathBuf = dir.to_path_buf();
    let home: PathBuf = home.to_path_buf();
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    let output = tokio::task::spawn_blocking(move || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(&dir)
            .args(["--format", "json"])
            .args(&args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &home)
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("TUIST_TOKEN", "test-token")
            .env("FORGE_TOKEN", "forge-secret-value")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    let value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
    (output, value)
}

/// Starts a worker for `run` the way a server does: with a launch token in a
/// file the worker deletes.
async fn work(server: &Server, dir: &Path, home: &Path, run: &str) -> (Output, Value) {
    let token_file = home.join(format!("launch-{run}"));
    fs::write(&token_file, server.launch(run)).unwrap();
    let result = struo(
        dir,
        home,
        &[
            "loop",
            "work",
            run,
            "--launch-token-file",
            token_file.to_str().unwrap(),
        ],
    )
    .await;
    assert!(
        !token_file.exists(),
        "the worker leaves its launch token behind"
    );
    result
}

fn sandbox_unavailable(report: &Value) -> bool {
    let unavailable = report["reason"].as_str().is_some_and(|reason| {
        reason.contains("agent sandbox") || reason.contains("sandbox setup failed")
    });
    if unavailable {
        assert!(
            std::env::var_os("STRUO_REQUIRE_AGENT_SANDBOX").is_none(),
            "STRUO_REQUIRE_AGENT_SANDBOX is set, but the sandbox is unavailable: {}",
            report["reason"]
        );
        eprintln!(
            "skipping: the agent sandbox is unavailable here: {}",
            report["reason"]
        );
    }
    unavailable
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_run_waits_for_grants_and_reports_each_step() {
    let server = Server::default();
    let url = serve(server.clone()).await;
    let workspace = workspace(&url);
    let home = tempfile::tempdir().unwrap();
    let (dir, home) = (workspace.path(), home.path());
    let head = git(dir, &["rev-parse", "HEAD"]);

    let (output, activation) = struo(dir, home, &["loop", "activation", "--publish"]).await;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        activation["loops"][0]["loop"], "loops/grow",
        "{activation:#}"
    );
    assert_eq!(activation["loops"][0]["key"], "issue.number");

    let (output, started) = struo(
        dir,
        home,
        &[
            "loop",
            "start",
            "loops/grow",
            "--input",
            r#"issue={"number": 7}"#,
        ],
    )
    .await;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(started["definition_revision"], head.as_str());
    let run = started["run"].as_str().unwrap().to_string();

    // Nothing runs before a maintainer grants what the guarded steps do.
    let (_, report) = work(&server, dir, home, &run).await;
    assert_eq!(report["status"], "waiting", "{report:#}");
    assert!(
        report["reason"].as_str().unwrap().contains("write-code"),
        "{report:#}"
    );
    let request = server.request(&run, "write-code");
    assert_eq!(request["role"], "maintainers");
    assert_eq!(request["commit"], head.as_str());
    assert_eq!(request["steps"][0]["step"], "write");
    assert_eq!(request["steps"][0]["command"], "/bin/sh");

    // The grant covers the first commit. The check fails, the run goes back
    // to `write` from a new commit, and asks again.
    server.grant(&run, "write-code");
    let (_, report) = work(&server, dir, home, &run).await;
    if sandbox_unavailable(&report) {
        return;
    }
    assert_eq!(report["status"], "waiting", "{report:#}");
    assert_eq!(report["retries"], 1, "{report:#}");
    let second = server.request(&run, "write-code");
    assert_ne!(second["commit"], request["commit"]);

    server.grant(&run, "write-code");
    let (output, report) = work(&server, dir, home, &run).await;
    assert_eq!(report["status"], "passed", "{report:#}");
    assert!(output.status.success());

    // HEAD never moved: the run's commits live under the run's refs.
    assert_eq!(git(dir, &["rev-parse", "HEAD"]), head);

    assert_two_rounds_reported(&server.payloads(), &run);
}

/// Three workers advanced the run: one waited for the grant, one sent the run
/// back, and one passed.
fn assert_two_rounds_reported(payloads: &[Payload], run: &str) {
    let epochs: Vec<u64> = payloads
        .iter()
        .filter_map(|payload| match payload {
            Payload::LoopRunAdvanced(advanced) => {
                assert_eq!(advanced.loop_run_id, run);
                Some(advanced.lease_epoch)
            }
            _ => None,
        })
        .collect();
    assert_eq!(epochs, [1, 2, 3]);
    let completed: Vec<(String, String)> = payloads
        .iter()
        .filter_map(|payload| match payload {
            Payload::LoopStepCompleted(step) => Some((
                step.subject.as_ref().unwrap().step.clone(),
                step.status.clone(),
            )),
            _ => None,
        })
        .collect();
    assert!(
        completed.contains(&("write".to_string(), "changed".to_string())),
        "{completed:?}"
    );
    assert!(
        completed.contains(&("test".to_string(), "passed".to_string())),
        "{completed:?}"
    );
    assert!(payloads.iter().any(|payload| matches!(
        payload,
        Payload::LoopSentBack(sent) if sent.to_step == "write" && sent.reasons[0].step == "test"
    )));
    let grants_requested = payloads
        .iter()
        .filter(|payload| matches!(payload, Payload::LoopGrantRequested(_)))
        .count();
    assert_eq!(grants_requested, 2);
    assert!(payloads.iter().any(|payload| matches!(
        payload,
        Payload::LoopGrantObserved(observed) if observed.granted_by == "maria"
    )));
}

/// Needs no agent sandbox, so it runs on every host: a grant lets a check
/// run at the person's commit, and every step reaches the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_run_checks_a_commit_once_a_person_grants_it() {
    let server = Server::default();
    let url = serve(server.clone()).await;
    let workspace = workspace(&url);
    let home = tempfile::tempdir().unwrap();
    let (dir, home) = (workspace.path(), home.path());
    fs::write(dir.join("app.txt"), "one\ntwo\n").unwrap();
    git(dir, &["commit", "-q", "-am", "two lines"]);
    struo(dir, home, &["loop", "activation", "--publish"]).await;
    let (_, started) = struo(
        dir,
        home,
        &[
            "loop",
            "start",
            "loops/verify",
            "--input",
            r#"issue={"number": 3}"#,
        ],
    )
    .await;
    let run = started["run"].as_str().unwrap().to_string();

    let (_, report) = work(&server, dir, home, &run).await;
    assert_eq!(report["status"], "waiting", "{report:#}");
    let request = server.request(&run, "run-checks");
    assert_eq!(request["steps"][0]["step"], "test");
    assert!(server
        .payloads()
        .iter()
        .all(|payload| !matches!(payload, Payload::LoopStepStarted(_))));

    server.grant(&run, "run-checks");
    let (output, report) = work(&server, dir, home, &run).await;
    assert_eq!(report["status"], "passed", "{report:#}");
    assert!(output.status.success());

    let payloads = server.payloads();
    let epochs: Vec<u64> = payloads
        .iter()
        .filter_map(|payload| match payload {
            Payload::LoopRunAdvanced(advanced) => Some(advanced.lease_epoch),
            _ => None,
        })
        .collect();
    assert_eq!(epochs, [1, 2]);
    let test = payloads
        .iter()
        .find_map(|payload| match payload {
            Payload::LoopStepCompleted(step) if step.subject.as_ref().unwrap().step == "test" => {
                Some(step.clone())
            }
            _ => None,
        })
        .expect("test step completed");
    assert_eq!(test.status, "passed");
    assert_eq!(test.subject.as_ref().unwrap().loop_run_id, run);
    assert_eq!(test.subject.as_ref().unwrap().lease_epoch, 2);
    assert!(test.actions >= 1, "{test:?}");
    assert!(payloads.iter().any(|payload| matches!(
        payload,
        Payload::LoopWaiting(waiting) if waiting.on == "run-checks"
    )));
    assert!(payloads.iter().any(|payload| matches!(
        payload,
        Payload::LoopGrantObserved(observed) if observed.granted_by == "maria"
    )));
    // The forge token's read reaches the server attributed to its step,
    // without its value.
    let access = payloads
        .iter()
        .find_map(|payload| match payload {
            Payload::SecretAccessed(access) => Some(access.clone()),
            _ => None,
        })
        .expect("secret access reported");
    assert_eq!(access.secret, "forge");
    assert_eq!(access.source_kind, "env");
    match access.subject {
        Some(struo_events_client::proto::secret_accessed::Subject::Step(step)) => {
            assert_eq!(step.loop_run_id, run);
            assert_eq!(step.step, "forge-green");
            assert_eq!(step.lease_epoch, 2);
        }
        other => panic!("{other:?}"),
    }
    assert!(!format!("{payloads:?}").contains("forge-secret-value"));
    let saved: Value =
        serde_json::from_str(&server.state.lock().unwrap().runs[&run].state_json).unwrap();
    assert_eq!(saved["status"], "passed");
    assert_eq!(saved["grants"]["run-checks"]["provenance"], "server");
}

/// A loop function on a server: a permission names the agents it covers, and
/// the server keeps one answer per question although one step asks both.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_run_of_a_loop_function_keeps_each_answer_with_its_question() {
    let server = Server::default();
    let url = serve(server.clone()).await;
    let workspace = workspace(&url);
    let home = tempfile::tempdir().unwrap();
    let (dir, home) = (workspace.path(), home.path());
    struo(dir, home, &["loop", "activation", "--publish"]).await;
    let input = r#"issue={"number": 4}"#;
    let start = ["loop", "start", "loops/confirm", "--input", input];
    let (_, started) = struo(dir, home, &start).await;
    let run = started["run"].as_str().unwrap().to_string();

    let (_, report) = work(&server, dir, home, &run).await;
    assert_eq!(report["status"], "waiting", "{report:#}");
    let request = server.request(&run, "send-code");
    assert_eq!(request["role"], "maintainers");
    assert_eq!(
        request["steps"][0]["agent"]["sends_to"][0],
        "https://ampcode.com"
    );
    server.grant(&run, "send-code");

    let answer = |step: &'static str, arguments: &'static [&'static str]| {
        let mut args = vec!["loop", "answer", "loops/confirm", step];
        args.extend(arguments);
        args.extend(["--run", run.as_str()]);
        let args: Vec<String> = args.into_iter().map(str::to_string).collect();
        async move {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            assert!(struo(dir, home, &args).await.0.status.success());
        }
    };
    let (_, report) = work(&server, dir, home, &run).await;
    assert_eq!(report["question"]["step"], "confirm", "{report:#}");
    answer("confirm", &["no"]).await;
    let (_, report) = work(&server, dir, home, &run).await;
    assert_eq!(report["question"]["step"], "confirm:2", "{report:#}");
    // Neither a late change of the first answer nor an unclear one settles
    // the second question.
    answer("confirm", &["yes"]).await;
    answer("confirm:2", &["maybe"]).await;
    let (_, report) = work(&server, dir, home, &run).await;
    assert_eq!(report["status"], "waiting", "{report:#}");
    assert_eq!(report["question"]["step"], "confirm:2", "{report:#}");
    answer("confirm:2", &["no", "--note", "too risky"]).await;
    let (_, report) = work(&server, dir, home, &run).await;
    assert_eq!(report["status"], "failed", "{report:#}");
    assert_eq!(report["reason"], "declined: too risky", "{report:#}");

    let waits: Vec<String> = server
        .payloads()
        .into_iter()
        .filter_map(|payload| match payload {
            Payload::LoopWaiting(waiting) => Some(waiting.on),
            _ => None,
        })
        .collect();
    assert_eq!(waits, ["send-code", "confirm", "confirm:2", "confirm:2"]);
}

/// The worker uses only the login its run gave it: a spent launch token is
/// refused, its event stream carries its worker token, and `struo run` on the
/// same machine never advances the server's run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_uses_only_its_runs_own_login() {
    let server = Server::default();
    let url = serve(server.clone()).await;
    let workspace = workspace(&url);
    let home = tempfile::tempdir().unwrap();
    let (dir, home) = (workspace.path(), home.path());
    struo(dir, home, &["loop", "activation", "--publish"]).await;
    let (_, started) = struo(
        dir,
        home,
        &[
            "loop",
            "start",
            "loops/verify",
            "--input",
            r#"issue={"number": 3}"#,
        ],
    )
    .await;
    let run = started["run"].as_str().unwrap().to_string();
    let (_, report) = work(&server, dir, home, &run).await;
    assert_eq!(report["status"], "waiting", "{report:#}");

    // The worker reported with its per-run worker tokens only, never with the
    // general credential it also had in its environment.
    let tokens = server.state.lock().unwrap().loop_stream_tokens.clone();
    assert!(
        !tokens.is_empty()
            && tokens
                .iter()
                .all(|token| token.starts_with(&format!("worker-{run}-"))),
        "{tokens:?}"
    );

    // A launch token works once: a copy a step might have read is useless.
    let token = server.launch(&run);
    let file = home.join("spent");
    fs::write(&file, &token).unwrap();
    let args = [
        "loop",
        "work",
        run.as_str(),
        "--launch-token-file",
        file.to_str().unwrap(),
    ];
    assert!(struo(dir, home, &args).await.0.status.success());
    fs::write(&file, &token).unwrap();
    let (output, _) = struo(dir, home, &args).await;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("launch token"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    // `struo run` on the worker's machine never advances the server's run
    // without its lease.
    let (output, _) = struo(
        dir,
        home,
        &["run", "loops/verify", "--input", r#"issue={"number": 3}"#],
    )
    .await;
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!("struo loop continue {run}")),
        "{stderr}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_loses_the_lease_stops_without_overwriting_the_run() {
    let server = Server::default();
    let url = serve(server.clone()).await;
    let workspace = workspace(&url);
    let home = tempfile::tempdir().unwrap();
    let (dir, home) = (workspace.path(), home.path());
    struo(dir, home, &["loop", "activation", "--publish"]).await;
    let (_, started) = struo(
        dir,
        home,
        &[
            "loop",
            "start",
            "loops/grow",
            "--input",
            r#"issue={"number": 8}"#,
        ],
    )
    .await;
    let run = started["run"].as_str().unwrap().to_string();

    server.state.lock().unwrap().steal_on_save = true;
    let (output, _) = work(&server, dir, home, &run).await;
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("lost the lease"), "{stderr}");
    let state = server.state.lock().unwrap();
    assert!(state.runs[&run].state_json.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_local_run_waits_for_a_grant_given_at_a_terminal() {
    let server = Server::default();
    let url = serve(server.clone()).await;
    let workspace = workspace(&url);
    let home = tempfile::tempdir().unwrap();
    let (dir, home) = (workspace.path(), home.path());
    let (_, report) = struo(
        dir,
        home,
        &["run", "loops/grow", "--input", r#"issue={"number": 9}"#],
    )
    .await;
    assert_eq!(report["status"], "waiting", "{report:#}");
    assert!(
        report["reason"]
            .as_str()
            .unwrap()
            .contains("struo loop grant loops/grow write-code"),
        "{report:#}"
    );
    // A script cannot grant for a person.
    let (output, _) = struo(
        dir,
        home,
        &[
            "loop",
            "grant",
            "loops/grow",
            "write-code",
            "--input",
            r#"issue={"number": 9}"#,
        ],
    )
    .await;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("interactive terminal"));
}
