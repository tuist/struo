use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};

use futures::stream::{FuturesUnordered, StreamExt};
use struo_frontend::analysis::DeclaredAction;

use super::super::{pending_outputs, AvailableInput};
use super::writes;
use crate::commands::graph::analysis::materialization::paths::{
    has_ancestor, overlaps as overlaps_path, path_footprint,
};

pub(in super::super) fn additional_actions<'a>(
    workspace: &Path,
    batch: &[DeclaredAction],
    pending: impl Iterator<Item = &'a DeclaredAction>,
    available: &BTreeMap<String, AvailableInput>,
) -> usize {
    if cfg!(windows) {
        return 0;
    }
    let deferred = available.values().any(|input| !input.materialized);
    let mut paths = Paths::default();
    let mut add = |action: &DeclaredAction| {
        action.cacheable
            && !action.depends_on_prior_actions
            && action.operation.is_none()
            && action.local_state.is_none()
            && action.input_discovery.is_none()
            && action.ready_outputs.is_empty()
            && (!deferred || !pending_outputs::uses_unmaterialized_inputs(available, action))
            && paths.add(workspace, action)
    };
    if !batch.iter().all(&mut add) {
        return 0;
    }
    pending.take_while(|action| add(action)).count()
}

#[derive(Default)]
struct Paths {
    aliases: HashMap<String, [PathBuf; 2]>,
    seen_reads: HashSet<String>,
    reads: BTreeSet<PathBuf>,
    writes: BTreeSet<PathBuf>,
    cleans: BTreeSet<PathBuf>,
    directories: BTreeSet<PathBuf>,
    creates: BTreeSet<PathBuf>,
}

impl Paths {
    fn add(&mut self, workspace: &Path, action: &DeclaredAction) -> bool {
        let reads = || action.inputs.iter().map(String::as_str);
        let new_reads = || reads().filter(|path| !self.seen_reads.contains(*path));
        let dirs = || {
            action
                .create_dirs
                .iter()
                .chain(&action.cwd)
                .map(String::as_str)
        };
        let creates = || {
            action
                .create_dirs
                .iter()
                .map(String::as_str)
                .filter(|path| !workspace.join(path).is_dir())
        };
        let cleans = || action.clean_paths.iter().map(String::as_str);
        for path in new_reads().chain(writes(action)).chain(dirs()) {
            if !self.aliases.contains_key(path) {
                let Some(footprint) = path_footprint(path, workspace) else {
                    return false;
                };
                self.aliases.insert(path.to_owned(), footprint);
            }
        }
        let aliases = &self.aliases;
        let paths = |path: &str| aliases[path].iter();
        let mutations = writes(action)
            .flat_map(paths)
            .chain(creates().flat_map(paths))
            .collect::<Vec<_>>();
        if writes(action).any(|path| {
            !fresh_write(workspace, path)
                || paths(path).any(|path| {
                    overlaps_path(&self.reads, path)
                        || overlaps_path(&self.writes, path)
                        || has_descendant(&self.directories, path)
                })
        }) || new_reads().flat_map(paths).any(|path| {
            overlaps_path(&self.writes, path)
                || overlaps_path(&self.creates, path)
                || mutations
                    .iter()
                    .any(|mutation| mutation.starts_with(path) || path.starts_with(mutation))
        }) || dirs()
            .flat_map(paths)
            .any(|path| has_ancestor(&self.writes, path) || overlaps_path(&self.cleans, path))
            || cleans()
                .flat_map(paths)
                .any(|path| overlaps_path(&self.directories, path))
            || creates()
                .flat_map(paths)
                .any(|path| overlaps_path(&self.reads, path))
        {
            return false;
        }
        // All future mutations must avoid these reads, so shared source sets need to be indexed only once.
        for path in reads() {
            if !self.seen_reads.contains(path) {
                self.seen_reads.insert(path.to_owned());
                insert_new(&mut self.reads, paths(path));
            }
        }
        insert_new(&mut self.writes, writes(action).flat_map(paths));
        insert_new(&mut self.cleans, cleans().flat_map(paths));
        insert_new(&mut self.directories, dirs().flat_map(paths));
        insert_new(&mut self.creates, creates().flat_map(paths));
        true
    }
}

fn insert_new<'a>(set: &mut BTreeSet<PathBuf>, paths: impl Iterator<Item = &'a PathBuf>) {
    for path in paths {
        if !set.contains(path) {
            set.insert(path.clone());
        }
    }
}

fn has_descendant(paths: &BTreeSet<PathBuf>, path: &Path) -> bool {
    use std::ops::Bound::{Included, Unbounded};
    paths
        .range::<Path, _>((Included(path), Unbounded))
        .next()
        .is_some_and(|descendant| descendant.starts_with(path))
}
fn fresh_write(workspace: &Path, path: &str) -> bool {
    // Existing output trees can contain hard links to paths outside the declaration.
    workspace
        .join(path)
        .symlink_metadata()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

pub(in super::super) async fn run<T, E, F: Future<Output = Result<T, E>>>(
    actions: impl IntoIterator<Item = F>,
    limit: usize,
) -> impl Iterator<Item = Result<T, E>> {
    let mut actions = actions.into_iter().enumerate();
    let mut running = FuturesUnordered::new();
    let mut completed = BTreeMap::new();
    let mut failed = false;
    for (index, action) in actions.by_ref().take(limit) {
        running.push(indexed(index, action));
    }
    while let Some((index, outcome)) = running.next().await {
        failed |= outcome.is_err();
        completed.insert(index, outcome);
        if !failed {
            if let Some((index, action)) = actions.next() {
                running.push(indexed(index, action));
            }
        }
    }
    completed.into_values()
}

async fn indexed<F: Future>(index: usize, future: F) -> (usize, F::Output) {
    (index, future.await)
}

#[cfg(test)]
mod tests;
