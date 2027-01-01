use futures_util::{future::LocalBoxFuture, stream::FuturesUnordered, StreamExt};
use js_sys::{Function, Promise};
use std::future::Future;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

mod manifest;
use manifest::{analysis, modules};

#[path = "../../../crates/struo-core/src/plan/topology.rs"]
mod topology;
mod scheduler {
    include!(concat!(env!("OUT_DIR"), "/scheduler.rs"));
}

struct JoinSet<T>(FuturesUnordered<LocalBoxFuture<'static, T>>);

impl<T> JoinSet<T> {
    fn new() -> Self {
        Self(FuturesUnordered::new())
    }
    fn len(&self) -> usize {
        self.0.len()
    }
    fn spawn(&self, task: impl Future<Output = T> + 'static) {
        self.0.push(Box::pin(task));
    }
    async fn join_next(&mut self) -> Option<Result<T>> {
        self.0.next().await.map(Ok)
    }
}

// Only the fields the shared scheduler consumes. The host retains action payloads.
type Result<T> = std::result::Result<T, JsValue>;
struct Plan {
    nodes: Vec<PlanNode>,
}
struct PlanNode {
    label: String,
    deps: Vec<usize>,
    index: usize,
}
struct Outcome {
    result: Status,
    cache: (),
}
struct Status {
    exit_code: i32,
}
#[allow(dead_code)]
struct PlanOutcome {
    index: usize,
    label: String,
    outcome: Outcome,
}
#[derive(Debug)]
enum PlanError {
    Cycle,
    BadDep(usize, usize),
    Failed { label: String, exit_code: i32 },
    Task(JsValue),
    Core(JsValue),
}

#[wasm_bindgen]
pub async fn schedule(edges: String, slots: usize, execute: Function) -> Result<()> {
    let deps: Vec<Vec<usize>> = serde_json::from_str(&edges).map_err(|e| e.to_string())?;
    let nodes = deps
        .into_iter()
        .enumerate()
        .map(|(index, deps)| PlanNode {
            index,
            deps,
            label: index.to_string(),
        })
        .collect();
    scheduler::run(&Plan { nodes }, slots, |node| {
        let work = execute.call1(&JsValue::NULL, &node.index.into());
        async move {
            let status = JsFuture::from(Promise::resolve(&work?)).await?;
            let exit_code = status.as_f64().ok_or("missing exit code")? as i32;
            Ok(Outcome {
                result: Status { exit_code },
                cache: (),
            })
        }
    })
    .await
    .map(|_| ())
    .map_err(|err| match err {
        PlanError::Core(e) | PlanError::Task(e) => e,
        PlanError::Cycle => "dependency cycle".into(),
        PlanError::BadDep(i, n) => format!("dependency {i} outside plan of {n}").into(),
        PlanError::Failed { label, exit_code } => {
            format!("action {label} exited {exit_code}").into()
        }
    })
}
