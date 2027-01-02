//! Keep a result out of the cache when a source its key names changed while
//! the action ran. See [`struo_core::SourceCheck`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use struo_cas::{ActionResult, CacheProvider, Digest};
use struo_core::{ExecutionPermit, KeyedSources, SourceCheck};
use struo_frontend::analysis::DeclaredAction;

use super::super::source_digest_cache::{ProjectedSources, SourceDigestCache};
use super::recovery::Producer;
use super::DeclaredActionContext;

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(in crate::analysis) struct Inputs {
    sources: KeyedSources,
    paths: BTreeSet<String>,
    generated: BTreeMap<String, Digest>,
    raw_files: BTreeMap<String, u32>,
    fingerprints: KeyedSources,
    fingerprint_children: Vec<String>,
}

pub(super) fn keyed(context: &DeclaredActionContext<'_>) -> Inputs {
    let mut inputs = Inputs::default();
    for component in &context.input_fingerprint.components {
        match component.category.as_str() {
            "source" => inputs
                .sources
                .push((component.label.clone(), component.digest)),
            "generated-input" | "dependency-output" => {
                inputs.paths.insert(component.label.clone());
                // A file inside a tree is keyed by its enclosing output. An
                // overlay combines several blobs, not a digest of the folder.
                for (path, output) in
                    super::available_outputs_of(context.available_inputs, &component.label)
                {
                    inputs.generated.insert(path.clone(), output.blob_digest);
                }
            }
            "dependency" if component.label == "same-target:prior-actions" => {
                for (path, output) in context.available_inputs {
                    if output.same_target {
                        inputs.paths.insert(path.clone());
                        inputs.generated.insert(path.clone(), output.blob_digest);
                    }
                }
            }
            _ => {}
        }
    }
    // A child of an uncached tree has no blob of its own. Watch its whole
    // producer tree so an edit and undo cannot reach an implicit consumer.
    if context.producers.has_fingerprints() {
        inputs.paths.retain(|path| {
            let Some((root, _)) = super::enclosing_available_output(context.available_inputs, path)
                .filter(|(root, output)| {
                    context.producers.has_fingerprint(root, output.blob_digest)
                })
            else {
                return true;
            };
            if root != path {
                inputs.fingerprint_children.push(path.clone());
            }
            false
        });
        inputs.fingerprints = inputs
            .generated
            .extract_if(.., |path, digest| {
                context.producers.has_fingerprint(path, *digest)
            })
            .collect();
    }
    inputs.raw_files = context.producers.raw_files(&inputs.generated);
    inputs
}

/// Start checking the sources in the action's key, before its setup changes
/// anything.
pub(super) async fn begin(
    context: &DeclaredActionContext<'_>,
    declared: &DeclaredAction,
    lease: &ExecutionPermit,
) -> Result<SourceCheck> {
    let inputs = keyed(context);
    let written = written_paths(context, declared);
    // Asked before the files are described, so a producer that ends in between
    // counts as running.
    let early = context.pipeline.map_or_else(BTreeSet::new, |pipeline| {
        let generated = inputs.generated.keys();
        generated
            .filter(|path| pipeline.is_early(context.target_id, path))
            .cloned()
            .collect()
    });
    let check = start(
        context.workspace,
        context.input_cache,
        context.source_digest_cache,
        inputs,
        written,
        declared.rewritten_inputs.clone(),
        lease,
    )
    .await?;
    Ok(check.with_early(|path| early.contains(path)))
}

/// [`begin`] for a producer that runs again, with the sources its key names.
pub(super) async fn begin_again(
    workspace: &Path,
    cache: &CacheProvider,
    digests: Option<&SourceDigestCache>,
    producer: &Producer,
    inputs: Inputs,
    lease: &ExecutionPermit,
) -> Result<SourceCheck> {
    let mut written = producer.outputs.keys().cloned().collect::<Vec<_>>();
    if let Some(setup) = &producer.setup {
        written.extend(setup.clean_paths.iter().cloned());
        written.extend(setup.arg_files.iter().map(|file| file.path.clone()));
        written.extend(new_directories(workspace, &setup.create_dirs));
        if let Some(discovery) = &setup.input_discovery {
            written.extend([discovery.depfile.clone(), discovery.record.clone()]);
        }
    }
    let rewritten = producer
        .setup
        .as_ref()
        .map_or_else(Vec::new, |setup| setup.rewritten_inputs.clone());
    start(workspace, cache, digests, inputs, written, rewritten, lease).await
}

#[allow(clippy::too_many_lines)]
async fn start(
    workspace: &Path,
    cache: &CacheProvider,
    digests: Option<&SourceDigestCache>,
    Inputs {
        sources,
        mut paths,
        mut generated,
        raw_files,
        fingerprints,
        fingerprint_children,
    }: Inputs,
    written: Vec<String>,
    rewritten: Vec<String>,
    lease: &ExecutionPermit,
) -> Result<SourceCheck> {
    let workspace = workspace.to_path_buf();
    let digests = digests.cloned();
    let (raw, files) = generated
        .extract_if(.., |path, _| {
            workspace
                .join(path)
                .symlink_metadata()
                .is_ok_and(|meta| meta.is_file())
                && !path
                    .match_indices('/')
                    .any(|(index, _)| paths.contains(&path[..index]))
                && paths.remove(path)
        })
        .partition(|(path, _)| raw_files.contains_key(path));
    let mut projected = Vec::new();
    while let Some(path) = paths.pop_first() {
        let root = path
            .match_indices('/')
            .map(|(i, _)| &path[..i])
            .find(|parent| generated.contains_key(*parent))
            .unwrap_or(&path)
            .to_owned();
        let prefix = format!("{root}/");
        let mut group = BTreeSet::from([path]);
        let end = format!("{root}0");
        group.extend(paths.extract_if(prefix.clone()..end.clone(), |_| true));
        let outputs = generated
            .extract_if(root.clone()..end, |p, _| {
                p == &root || p.starts_with(&prefix)
            })
            .collect::<BTreeMap<_, _>>();
        let modes = outputs
            .keys()
            .filter_map(|path| raw_files.get(path).map(|mode| (path.clone(), *mode)))
            .collect::<BTreeMap<_, _>>();
        let cell = if let Some(cache) = &digests {
            let mut key = struo_core::InputDigestBuilder::new(b"struo.projection.v1\0");
            key.push_bytes(&(outputs.len() as u64).to_le_bytes());
            for (path, digest) in &outputs {
                key.push_keyed(path.as_bytes(), digest);
                key.push_bytes(&modes.get(path).copied().unwrap_or(u32::MAX).to_le_bytes());
            }
            for path in &group {
                key.push_bytes(path.as_bytes());
            }
            cache.projection(key.finish())
        } else {
            Arc::default()
        };
        // A directory blob can include acquisition metadata or be overlaid by
        // later outputs. Compare the declared paths in the restored view.
        match cell
            .get_or_try_init(|| projected_sources(cache, outputs, modes, &group, lease))
            .await
        {
            Ok(expected) => projected.extend_from_slice(&expected.sources),
            Err(error) => {
                tracing::debug!(%error, "cannot verify generated inputs; bypassing cache");
                projected.extend(
                    group
                        .into_iter()
                        .map(|path| (path, struo_core::unrepeatable_digest())),
                );
            }
        }
    }
    Ok(lease
        .run_blocking(move || {
            match &digests {
                Some(digests) => {
                    SourceCheck::begin_with(&workspace, sources, &written, |path, digest| {
                        digests.stamp_source(&workspace, path, *digest)
                    })
                }
                None => SourceCheck::begin(&workspace, sources, &written),
            }
            .with_outputs(
                files,
                raw,
                projected,
                &written,
                |path, digest| match &digests {
                    Some(digests) => digests.stamp_generated(&workspace, path, *digest),
                    None => SourceCheck::stamp_file(&workspace, path, *digest),
                },
            )
            .with_fingerprints(
                fingerprints,
                fingerprint_children,
                &written,
                &rewritten,
                |path| {
                    let record = super::legacy_outputs::fingerprint(path).ok()??;
                    Some(Digest::of_bytes(&record.bytes))
                },
            )
            .allow_changes(&rewritten)
        })
        .await?)
}

async fn projected_sources(
    cache: &CacheProvider,
    outputs: BTreeMap<String, Digest>,
    modes: BTreeMap<String, u32>,
    paths: &BTreeSet<String>,
    lease: &ExecutionPermit,
) -> Result<ProjectedSources> {
    let tree = tempfile::tempdir()?;
    let result = ActionResult {
        exit_code: 0,
        stdout: None,
        stderr: None,
        outputs,
    };
    struo_core::materialize_outputs_admitted(&result, tree.path(), cache, lease.clone()).await?;
    let paths = paths.clone();
    lease
        .run_blocking(move || {
            #[cfg(unix)]
            for (path, mode) in modes {
                use std::os::unix::fs::PermissionsExt;
                let file = tree.path().join(path);
                anyhow::ensure!(
                    file.symlink_metadata()?.is_file()
                        && file
                            .canonicalize()?
                            .starts_with(tree.path().canonicalize()?)
                );
                std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode))?;
            }
            #[cfg(not(unix))]
            drop(modes);
            let mut projected = ProjectedSources::default();
            for path in paths {
                let source = struo_core::digest_source(tree.path(), &path)?;
                projected.follows_links |= source.follows_links;
                projected.sources.push((path, source.digest));
            }
            Ok(projected)
        })
        .await?
}

/// What stands for the action in the keys of later ones, which is `key` when
/// every source kept the content that `key` names.
pub(super) async fn key_for_later_actions(
    digests: Option<&SourceDigestCache>,
    check: SourceCheck,
    key: Digest,
    (target, identifier): (&str, &str),
    lease: &ExecutionPermit,
) -> Result<Digest> {
    let (later, changed) = lease
        .run_blocking(move || {
            let later = check.key_for_later_steps(key);
            let changed = (later != key).then(|| check.changed().map(str::to_owned));
            (later, changed.flatten())
        })
        .await?;
    let Some(path) = changed else {
        return Ok(later);
    };
    if let Some(digests) = digests {
        digests.forget_source_stamp(&path);
    }
    tracing::info!(%target, %identifier, %path, "source changed while the command ran");
    Ok(later)
}

/// The directories the setup makes from nothing. What is below one that
/// exists stays, so its sources still count.
fn new_directories<'a>(
    workspace: &'a Path,
    directories: &'a [String],
) -> impl Iterator<Item = String> + 'a {
    directories
        .iter()
        .filter(|path| std::fs::symlink_metadata(workspace.join(path)).is_err())
        .cloned()
}

/// Earlier actions' outputs are already on disk and count as inputs.
fn written_paths(context: &DeclaredActionContext<'_>, declared: &DeclaredAction) -> Vec<String> {
    declared
        .outputs
        .iter()
        .chain(&declared.clean_paths)
        .chain(&declared.stdout)
        .chain(&declared.stderr)
        .chain(declared.arg_files.iter().map(|file| &file.path))
        .chain(
            context
                .input_discovery
                .into_iter()
                .flat_map(|discovery| [&discovery.depfile, &discovery.record]),
        )
        .chain(declared.local_state.iter().map(|state| &state.path))
        .cloned()
        .chain(new_directories(context.workspace, &declared.create_dirs))
        .collect()
}
