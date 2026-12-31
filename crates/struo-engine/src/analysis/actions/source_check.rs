//! Keep a result out of the cache when a source its key names changed while
//! the action ran. See [`struo_core::SourceCheck`].

use std::path::Path;

use anyhow::Result;
use struo_cas::Digest;
use struo_core::{ExecutionPermit, KeyedSources, SourceCheck};
use struo_frontend::analysis::DeclaredAction;

use super::super::source_digest_cache::SourceDigestCache;
use super::recovery::Producer;
use super::DeclaredActionContext;

/// Start checking the sources in the action's key, before its setup changes
/// anything.
pub(super) async fn begin(
    context: &DeclaredActionContext<'_>,
    declared: &DeclaredAction,
    lease: &ExecutionPermit,
) -> Result<SourceCheck> {
    let sources = context
        .input_fingerprint
        .components
        .iter()
        .filter(|component| component.category == "source")
        .map(|component| (component.label.clone(), component.digest))
        .collect::<Vec<_>>();
    let written = written_paths(context, declared, &sources);
    start(
        context.workspace,
        context.source_digest_cache,
        sources,
        written,
        declared.rewritten_inputs.clone(),
        lease,
    )
    .await
}

/// [`begin`] for a producer that runs again, with the sources its key names.
pub(super) async fn begin_again(
    workspace: &Path,
    digests: Option<&SourceDigestCache>,
    producer: &Producer,
    sources: KeyedSources,
    lease: &ExecutionPermit,
) -> Result<SourceCheck> {
    let mut written = producer
        .outputs
        .keys()
        .chain(producer.inputs.keys())
        .cloned()
        .collect::<Vec<_>>();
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
        .map(|setup| setup.rewritten_inputs.clone())
        .unwrap_or_default();
    start(workspace, digests, sources, written, rewritten, lease).await
}

async fn start(
    workspace: &Path,
    digests: Option<&SourceDigestCache>,
    sources: KeyedSources,
    written: Vec<String>,
    rewritten: Vec<String>,
    lease: &ExecutionPermit,
) -> Result<SourceCheck> {
    let workspace = workspace.to_path_buf();
    let digests = digests.cloned();
    Ok(lease
        .run_blocking(move || {
            match digests {
                Some(digests) => {
                    SourceCheck::begin_with(&workspace, sources, &written, |path, digest| {
                        digests.stamp_source(&workspace, path, *digest)
                    })
                }
                None => SourceCheck::begin(&workspace, sources, &written),
            }
            .allow_changes(&rewritten)
        })
        .await?)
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

/// The paths this action and the ones before it write, which can be inside a
/// directory that the action also reads.
fn written_paths(
    context: &DeclaredActionContext<'_>,
    declared: &DeclaredAction,
    sources: &[(String, Digest)],
) -> Vec<String> {
    let mut written = declared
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
        .collect::<Vec<_>>();
    for (source, _) in sources {
        written.extend(
            super::generated_input_children(context.available_inputs, source)
                .map(|(path, _)| path.clone()),
        );
    }
    written
}
