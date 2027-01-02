use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::sync::Arc;

use anyhow::{Context, Result};
use rustc_hash::{FxHashMap, FxHashSet};

pub(super) type Ready = BinaryHeap<(bool, usize, Reverse<String>)>;

pub(super) struct Queue<'a> {
    pub labels: &'a [Arc<str>],
    pub depths: &'a [usize],
    pub deferred: &'a FxHashSet<String>,
    pub remaining: &'a mut FxHashMap<String, usize>,
    pub ready: &'a mut Ready,
    pub ids: &'a FxHashMap<Arc<str>, u32>,
    pub dependents: &'a mut FxHashMap<String, Vec<u32>>,
    pub released: &'a mut FxHashMap<String, FxHashSet<Arc<str>>>,
}

impl Queue<'_> {
    pub fn initialize(&mut self) {
        // Only unfinished producers retain a dependents entry, even for leaves.
        *self.ready = self
            .remaining
            .iter()
            .filter(|(id, count)| **count == 0 && self.dependents.contains_key(*id))
            .map(|(id, _)| self.priority(self.ids[id.as_str()]))
            .collect();
    }

    fn priority(&self, index: u32) -> (bool, usize, Reverse<String>) {
        let id = &self.labels[index as usize];
        (
            self.deferred.contains(id.as_ref()),
            self.depths[index as usize],
            Reverse(id.to_string()),
        )
    }

    pub fn decrement(&mut self, index: u32) -> Result<()> {
        let id = &self.labels[index as usize];
        let count = self
            .remaining
            .get_mut(id.as_ref())
            .with_context(|| format!("missing dependency count for `{id}`"))?;
        *count -= 1;
        if *count == 0 {
            self.ready.push(self.priority(index));
        }
        Ok(())
    }

    pub fn release(&mut self, id: &str, eligible: Option<&HashSet<String>>) -> Result<()> {
        let next = if eligible.is_none() {
            self.dependents.remove(id)
        } else {
            self.dependents.get(id).cloned()
        };
        let mut early = Vec::new();
        for index in next.into_iter().flatten() {
            let label = &self.labels[index as usize];
            if eligible.is_some_and(|set| !set.contains(label.as_ref()))
                || self.released.get(id).is_some_and(|set| set.contains(label))
            {
                continue;
            }
            if eligible.is_some() {
                early.push(Arc::clone(label));
            }
            self.decrement(index)?;
        }
        if eligible.is_none() {
            self.released.remove(id);
        } else if !early.is_empty() {
            self.released
                .entry(id.to_owned())
                .or_default()
                .extend(early);
        }
        Ok(())
    }
}

pub(super) trait Driver {
    fn ready(&mut self) -> &mut Ready;
    fn holding(&self) -> usize;
    fn running(&self) -> usize;
    fn completed(&self) -> usize;
    fn start(&mut self, id: String, depth: usize) -> Result<()>;
    async fn advance(&mut self) -> Result<()>;
}

pub(super) async fn run(
    driver: &mut impl Driver,
    root: &str,
    total: usize,
    limit: usize,
) -> Result<()> {
    loop {
        while driver.holding() < limit {
            let Some((_, depth, Reverse(id))) = driver.ready().pop() else {
                break;
            };
            driver.start(id, depth)?;
        }
        if driver.completed() >= total {
            return Ok(());
        }
        if driver.running() == 0 {
            anyhow::bail!("cycle detected while building graph target `{root}`");
        }
        driver.advance().await?;
    }
}
