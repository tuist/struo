//! Calls the configured server's loop run service: starting runs, leases
//! that let one worker at a time advance a run, and grants.

use std::path::Path;

use anyhow::{Context, Result};
use struo_core::Xdg;
use struo_events_client::proto::loop_run_service_client::LoopRunServiceClient;
use struo_events_client::proto::{
    AcquireLoopRunRequest, AnswerLoopStepRequest, CheckLoopGrantRequest, ContinueLoopRunRequest,
    LoopActivation, LoopGrantState, LoopRunHandle, LoopRunLease, PublishLoopActivationRequest,
    SaveLoopRunRequest, StartLoopRunRequest,
};
use tonic::metadata::{Ascii, MetadataValue};
use tonic::service::interceptor::InterceptedService;
use tonic::service::Interceptor;
use tonic::transport::Channel;
use tonic::{Request, Status};

/// Adds the bearer token and project id to every call.
#[derive(Clone)]
struct Credentials {
    authorization: MetadataValue<Ascii>,
    project: Option<MetadataValue<Ascii>>,
}

impl Interceptor for Credentials {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        request
            .metadata_mut()
            .insert("authorization", self.authorization.clone());
        if let Some(project) = &self.project {
            request
                .metadata_mut()
                .insert(struo_events_client::PROJECT_ID_METADATA, project.clone());
        }
        Ok(request)
    }
}

/// Another worker holds the run's lease now.
#[derive(Debug, thiserror::Error)]
#[error("this worker lost the lease on loop run `{0}`; another worker advances it now")]
pub(crate) struct LeaseLost(String);

/// A connection to the server's loop run service.
#[derive(Clone)]
pub(crate) struct LoopServer {
    channel: Channel,
    client: LoopRunServiceClient<InterceptedService<Channel, Credentials>>,
    project_id: String,
}

impl LoopServer {
    /// Connects with the person's or machine's configured credential, for
    /// starting, continuing, and answering runs.
    pub(crate) async fn connect(workspace: &Path, xdg: &Xdg) -> Result<Self> {
        Self::connect_as(workspace, xdg, None).await
    }

    /// Connects with `token` instead of any configured credential.
    pub(crate) async fn connect_as(
        workspace: &Path,
        xdg: &Xdg,
        token: Option<String>,
    ) -> Result<Self> {
        let (channel, token, project_id) =
            crate::live_run_reporter::service_endpoint(workspace, xdg, token).await?;
        Self::over(channel, &token, project_id.unwrap_or_default())
    }

    /// The same connection, signed in with `token`, such as a lease's
    /// worker token.
    pub(crate) fn with_token(&self, token: &str) -> Result<Self> {
        Self::over(self.channel.clone(), token, self.project_id.clone())
    }

    fn over(channel: Channel, token: &str, project_id: String) -> Result<Self> {
        let mut authorization: MetadataValue<Ascii> = format!("Bearer {token}")
            .parse()
            .context("the server token is not valid request metadata")?;
        authorization.set_sensitive(true);
        let project: Option<MetadataValue<Ascii>> = if project_id.is_empty() {
            None
        } else {
            Some(
                project_id
                    .parse()
                    .context("the project id is not valid metadata")?,
            )
        };
        Ok(Self {
            client: LoopRunServiceClient::with_interceptor(
                channel.clone(),
                Credentials {
                    authorization,
                    project,
                },
            ),
            channel,
            project_id,
        })
    }

    pub(crate) async fn start(
        &self,
        loop_target: &str,
        commit: &str,
        inputs: &serde_json::Value,
        request_id: &str,
        restart: bool,
    ) -> Result<LoopRunHandle> {
        let request = StartLoopRunRequest {
            project_id: self.project_id.clone(),
            loop_target: loop_target.to_string(),
            commit: commit.to_string(),
            inputs_json: inputs.to_string(),
            request_id: request_id.to_string(),
            restart,
        };
        Ok(self
            .client
            .clone()
            .start_loop_run(request)
            .await
            .map_err(server_error)?
            .into_inner())
    }

    pub(crate) async fn continue_run(&self, loop_run_id: &str) -> Result<LoopRunHandle> {
        let request = ContinueLoopRunRequest {
            loop_run_id: loop_run_id.to_string(),
        };
        Ok(self
            .client
            .clone()
            .continue_loop_run(request)
            .await
            .map_err(server_error)?
            .into_inner())
    }

    pub(crate) async fn answer(
        &self,
        loop_run_id: &str,
        step: &str,
        answer: &serde_json::Value,
    ) -> Result<LoopRunHandle> {
        let request = AnswerLoopStepRequest {
            loop_run_id: loop_run_id.to_string(),
            step: step.to_string(),
            answer_json: answer.to_string(),
        };
        Ok(self
            .client
            .clone()
            .answer_loop_step(request)
            .await
            .map_err(server_error)?
            .into_inner())
    }

    pub(crate) async fn acquire(&self, loop_run_id: &str) -> Result<LoopRunLease> {
        let request = AcquireLoopRunRequest {
            loop_run_id: loop_run_id.to_string(),
        };
        Ok(self
            .client
            .clone()
            .acquire_loop_run(request)
            .await
            .map_err(server_error)?
            .into_inner())
    }

    /// Writes the run's state under `lease_epoch`. A lost lease is an error
    /// that says so, so the worker stops.
    pub(crate) async fn save(
        &self,
        loop_run_id: &str,
        lease_epoch: u64,
        state_json: String,
        status: &str,
        release: bool,
    ) -> Result<()> {
        let request = SaveLoopRunRequest {
            loop_run_id: loop_run_id.to_string(),
            lease_epoch,
            state_json,
            status: status.to_string(),
            release,
        };
        match self.client.clone().save_loop_run(request).await {
            Ok(_) => Ok(()),
            Err(status) if status.code() == tonic::Code::FailedPrecondition => {
                Err(LeaseLost(loop_run_id.to_string()).into())
            }
            Err(status) => Err(server_error(status)),
        }
    }

    pub(crate) async fn check_grant(
        &self,
        request: CheckLoopGrantRequest,
    ) -> Result<LoopGrantState> {
        Ok(self
            .client
            .clone()
            .check_loop_grant(request)
            .await
            .map_err(server_error)?
            .into_inner())
    }

    pub(crate) async fn publish_activation(
        &self,
        revision: &str,
        loops: Vec<LoopActivation>,
    ) -> Result<()> {
        let request = PublishLoopActivationRequest {
            project_id: self.project_id.clone(),
            revision: revision.to_string(),
            loops,
        };
        self.client
            .clone()
            .publish_loop_activation(request)
            .await
            .map_err(server_error)?;
        Ok(())
    }
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "`map_err` hands the status over by value"
)]
fn server_error(status: Status) -> anyhow::Error {
    match status.code() {
        tonic::Code::Unimplemented => anyhow::anyhow!(
            "the server does not support running loops"
        ),
        tonic::Code::PermissionDenied | tonic::Code::Unauthenticated => anyhow::anyhow!(
            "the server refused the request: {}; ask a project admin for the permission to run loops",
            status.message()
        ),
        _ => anyhow::anyhow!("the server refused the request: {}", status.message()),
    }
}
