use std::collections::HashMap;

use rustler::{Encoder, Env, NifMap, NifStruct, ResourceArc, Term};
use struo::{BuildEvent, BuildReport, BuildRequest, Stream};

use crate::cache::CacheHandle;
use crate::error::Failure;
use crate::operation::{start_reporting, Operation};
use crate::term::json;

mod atoms {
    rustler::atoms! {
        planned, target_started, action_finished, target_finished, log, dropped, stdout, stderr,
    }
}

#[derive(NifStruct)]
#[module = "Struo.Build.Result"]
struct ResultTerm {
    targets: HashMap<String, TargetTerm>,
}

#[derive(NifStruct)]
#[module = "Struo.Build.Target"]
struct TargetTerm {
    kind: String,
    cached: bool,
    action_digest: String,
    outputs: HashMap<String, Option<String>>,
}

impl From<BuildReport> for ResultTerm {
    fn from(report: BuildReport) -> Self {
        let targets = report.targets.into_iter().map(|built| {
            let outputs = built
                .outputs
                .into_iter()
                .map(|(path, digest)| (path, digest.map(|digest| digest.to_hex())));
            let target = TargetTerm {
                kind: built.kind,
                cached: built.cached,
                action_digest: built.action_digest.to_hex(),
                outputs: outputs.collect(),
            };
            (built.target, target)
        });
        Self {
            targets: targets.collect(),
        }
    }
}

#[derive(NifMap)]
struct ActionFinished {
    target: String,
    name: String,
    succeeded: bool,
    cached: bool,
    exit_code: i32,
    duration_ms: u64,
}

#[derive(NifMap)]
struct TargetFinished {
    target: String,
    succeeded: bool,
    cached: bool,
    duration_ms: u64,
}

/// A build event as the tagged tuple `Struo.Build` documents.
struct EventTerm(BuildEvent);

impl Encoder for EventTerm {
    fn encode<'a>(&self, env: Env<'a>) -> Term<'a> {
        let milliseconds =
            |duration: std::time::Duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        match self.0.clone() {
            BuildEvent::Planned { count } => (atoms::planned(), count).encode(env),
            BuildEvent::TargetStarted { target } => (atoms::target_started(), target).encode(env),
            BuildEvent::ActionFinished {
                target,
                name,
                succeeded,
                cached,
                exit_code,
                duration,
            } => {
                let finished = ActionFinished {
                    target,
                    name,
                    succeeded,
                    cached,
                    exit_code,
                    duration_ms: milliseconds(duration),
                };
                (atoms::action_finished(), finished).encode(env)
            }
            BuildEvent::Log { stream, text } => {
                let stream = match stream {
                    Stream::Stdout => atoms::stdout(),
                    Stream::Stderr => atoms::stderr(),
                };
                (atoms::log(), stream, text).encode(env)
            }
            BuildEvent::TargetFinished {
                target,
                succeeded,
                cached,
                duration,
            } => {
                let finished = TargetFinished {
                    target,
                    succeeded,
                    cached,
                    duration_ms: milliseconds(duration),
                };
                (atoms::target_finished(), finished).encode(env)
            }
            BuildEvent::Dropped { count } => (atoms::dropped(), count).encode(env),
            _ => (atoms::dropped(), 0).encode(env),
        }
    }
}

/// Which events the calling process receives.
#[derive(Clone, Copy, PartialEq, Eq, rustler::NifUnitEnum)]
enum Events {
    None,
    Progress,
    All,
}

impl Events {
    fn include(self, event: &BuildEvent) -> bool {
        match self {
            Self::None => false,
            Self::Progress => !matches!(event, BuildEvent::Log { .. }),
            Self::All => true,
        }
    }
}

// Reading the graph takes time proportional to its size.
#[rustler::nif(schedule = "DirtyCpu")]
fn build_run<'a>(
    env: Env<'a>,
    reference: Term<'a>,
    cache: Option<ResourceArc<CacheHandle>>,
    request: Term<'a>,
    events: Events,
) -> ResourceArc<Operation> {
    let request = json(request);
    start_reporting(env, reference, move |reporter| async move {
        let request = serde_json::from_value::<BuildRequest>(request?)
            .map_err(|error| Failure::invalid(format!("invalid build: {error}")))?;
        let build = request.build(cache.map(|cache| cache.0.clone()));
        let report = build
            .run(|event| {
                if events.include(&event) {
                    reporter.report(&EventTerm(event));
                }
            })
            .await?;
        Ok(ResultTerm::from(report))
    })
}
