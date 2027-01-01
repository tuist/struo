use std::sync::Arc;

use anyhow::{ensure, Context, Result};
use futures_util::{future::LocalBoxFuture, stream::FuturesUnordered, StreamExt};
use js_sys::{Function, Promise};
use rustc_hash::FxHashMap;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

mod manifest;
pub(crate) use manifest::{analysis, modules};

#[path = "../../../crates/struo-engine/src/analysis/scheduler/ranking.rs"]
mod ranking;
#[path = "../../../crates/struo-engine/src/analysis/scheduler/settled.rs"]
mod settled;

struct BrowserDriver<'a> {
    queue: settled::Queue<'a>,
    running: FuturesUnordered<LocalBoxFuture<'static, Result<String>>>,
    execute: Function,
}

fn js_error(value: JsValue) -> anyhow::Error {
    anyhow::anyhow!(
        "{}",
        js_sys::JsString::from(value)
            .as_string()
            .unwrap_or_else(|| "executor rejected action".into())
    )
}

impl settled::Driver for BrowserDriver<'_> {
    fn ready(&mut self) -> &mut settled::Ready {
        self.queue.ready
    }
    fn holding(&self) -> usize {
        self.running.len()
    }
    fn running(&self) -> usize {
        self.running.len()
    }
    fn completed(&self) -> usize {
        self.queue.labels.len() - self.queue.dependents.len()
    }

    fn start(&mut self, id: String, _: usize) -> Result<()> {
        let index = self.queue.ids[id.as_str()];
        let work = self
            .execute
            .call1(&JsValue::NULL, &index.into())
            .map_err(js_error)?;
        self.running.push(Box::pin(async move {
            let status = JsFuture::from(Promise::resolve(&work))
                .await
                .map_err(js_error)?;
            let code = status.as_f64().context("missing exit code")?;
            ensure!(code == 0., "action {id} exited {code}");
            Ok(id)
        }));
        Ok(())
    }

    async fn advance(&mut self) -> Result<()> {
        let id = self.running.next().await.context("missing task")??;
        self.queue.release(&id, None)
    }
}

#[wasm_bindgen]
pub async fn schedule(graph: String, execute: Function, limit: Option<u32>) -> Result<(), JsValue> {
    build(graph, execute, limit.unwrap_or(2).clamp(1, 16) as usize)
        .await
        .map_err(|err| err.to_string().into())
}

async fn build(graph: String, execute: Function, limit: usize) -> Result<()> {
    let nodes: Vec<(String, Vec<String>)> = serde_json::from_str(&graph)?;
    ensure!(
        (1..=256).contains(&nodes.len()),
        "expected 1 to 256 targets"
    );
    let labels: Vec<Arc<str>> = nodes.iter().map(|(id, _)| Arc::from(id.as_str())).collect();
    let ids: FxHashMap<_, _> = labels.iter().cloned().zip(0u32..).collect();
    ensure!(ids.len() == nodes.len(), "duplicate target");
    let mut dependents: FxHashMap<_, _> = nodes
        .iter()
        .map(|(id, _)| (id.clone(), Vec::new()))
        .collect();
    let mut remaining = FxHashMap::default();
    for (id, deps) in &nodes {
        remaining.insert(id.clone(), deps.len());
        for dep in deps {
            dependents
                .get_mut(dep)
                .with_context(|| format!("unknown dependency {dep}"))?
                .push(ids[id.as_str()]);
        }
    }
    let readers = dependents
        .iter()
        .map(|(id, consumers)| (id.clone(), consumers.len()))
        .collect();
    let depths =
        ranking::critical_depths(&labels, &ids, &readers, |i| (nodes[i].1.iter(), None), &[])?;
    let mut queue = settled::Queue {
        labels: &labels,
        depths: &depths,
        deferred: &Default::default(),
        remaining: &mut remaining,
        ready: &mut Default::default(),
        ids: &ids,
        dependents: &mut dependents,
        released: &mut Default::default(),
    };
    queue.initialize();
    let mut driver = BrowserDriver {
        queue,
        running: FuturesUnordered::new(),
        execute,
    };
    settled::run(&mut driver, &labels[labels.len() - 1], nodes.len(), limit).await
}
