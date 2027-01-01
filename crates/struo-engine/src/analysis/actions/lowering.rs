//! Lowering of Starlark-declared actions into executable core [`Action`]s,
//! including argument files, archive entries, and the input digest and
//! fingerprint that key each action.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::path::Path;

use anyhow::{Context, Result};
use struo_cas::Digest;
use struo_core::{
    Action, ArchiveEntry, ArchiveEntryKind, ArchiveFormat, CopyPathMode, InputDigestBuilder,
    InputFingerprintComponent, InputFingerprintManifest, NetworkPolicy, OutputSymlinkMode,
    PreparePathMode, SandboxMode, WorkspacePath,
};
use struo_frontend::analysis::{
    DeclaredAction, DeclaredActionOperation, DeclaredArchiveEntryKind, DeclaredArchiveFormat,
    DeclaredArgFile, DeclaredArgFileFormat, DeclaredCopyPathMode, DeclaredPreparePathMode,
};

use crate::analysis::source_digest_cache::SourceDigestCache;
use crate::analysis::AvailableInput;

pub(super) struct PreparedDeclaredAction {
    pub(super) action: Action,
    pub(super) input_fingerprint: InputFingerprintManifest,
}

pub(super) fn declared_to_action(
    workspace: &Path,
    declared: &DeclaredAction,
    module_source_digest: Digest,
    dep_action_digests: &[(String, Digest)],
    sandbox_override: SandboxMode,
) -> Result<Action> {
    Ok(prepare_declared_action_with_inputs(
        workspace,
        declared,
        module_source_digest,
        dep_action_digests,
        &BTreeMap::new(),
        None,
        sandbox_override,
    )?
    .action)
}

/// The spelling the shell uses for the workspace when it reached it through a
/// symlink, such as `/tmp/ws` for `/private/tmp/ws` on macOS, taken from `PWD`
/// when that names the current directory inside the workspace.
fn shell_workspace_spelling(workspace: &Path) -> Option<String> {
    let cwd = env::current_dir().ok()?;
    let relative = cwd.strip_prefix(workspace).ok()?;
    let mut logical = std::path::PathBuf::from(env::var_os("PWD")?);
    if logical.canonicalize().ok()? != cwd {
        return None;
    }
    for _ in relative.components() {
        logical.pop();
    }
    if logical.canonicalize().ok()? != workspace || logical == workspace {
        return None;
    }
    Some(struo_core::command_path(&logical))
}

/// Replace `path` where it appears as a whole path in `value`: at the start
/// or after a list separator, and followed by its end, `/`, or a separator.
fn replace_whole_path(value: &str, path: &str, replacement: &str) -> String {
    let mut replaced = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(index) = rest.find(path) {
        let after = &rest[index + path.len()..];
        let starts = index == 0 || rest[..index].ends_with([':', '=', ' ']);
        let ends = after.is_empty() || after.starts_with(['/', ':', ' ']);
        replaced.push_str(&rest[..index]);
        replaced.push_str(if starts && ends { replacement } else { path });
        rest = after;
    }
    replaced.push_str(rest);
    replaced
}

/// A cacheable action that inherits the parent environment, with that
/// environment resolved into its declared `env`; `None` for any other action.
pub(super) fn with_inherited_env(
    workspace: &Path,
    declared: &DeclaredAction,
    sandbox_override: SandboxMode,
) -> Result<Option<DeclaredAction>> {
    if !(declared.cacheable && declared.inherit_parent_env) {
        return Ok(None);
    }
    anyhow::ensure!(
        effective_sandbox(declared.sandbox.as_deref(), sandbox_override)? == SandboxMode::Off,
        "inherit_parent_env requires sandbox = \"off\""
    );
    let mut effective = declared.clone();
    // The action key hashes the environment as declared, so an inherited
    // value that names the checkout, such as `PWD`, is spelled through the
    // execution root, which resolves to the checkout at launch.
    let roots = std::iter::once(struo_core::command_path(workspace))
        .chain(shell_workspace_spelling(workspace))
        .collect::<Vec<_>>();
    effective.env = env::vars_os()
        .map(|(key, value)| {
            let value = value
                .into_string()
                .map_err(|_| anyhow::anyhow!("inherited environment values must be UTF-8"))?;
            let value = roots.iter().fold(value, |value, root| {
                replace_whole_path(&value, root, struo_core::EXECUTION_ROOT_MARKER)
            });
            Ok((
                key.into_string()
                    .map_err(|_| anyhow::anyhow!("inherited environment names must be UTF-8"))?,
                value,
            ))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    effective.env.extend(declared.env.clone());
    Ok(Some(effective))
}

pub(super) fn prepare_declared_action_with_inputs(
    workspace: &Path,
    declared: &DeclaredAction,
    module_source_digest: Digest,
    dep_action_digests: &[(String, Digest)],
    available_inputs: &BTreeMap<String, AvailableInput>,
    source_digest_cache: Option<&SourceDigestCache>,
    sandbox_override: SandboxMode,
) -> Result<PreparedDeclaredAction> {
    if declared.inherit_parent_env {
        anyhow::ensure!(
            effective_sandbox(declared.sandbox.as_deref(), sandbox_override)? == SandboxMode::Off,
            "inherit_parent_env requires sandbox = \"off\""
        );
        anyhow::ensure!(
            !effective_network(declared.network.as_deref())?.is_denied(),
            "inherit_parent_env cannot be combined with network = \"deny\" or \"bind-only\""
        );
    }
    if effective_sandbox(declared.sandbox.as_deref(), sandbox_override)?
        == SandboxMode::ReadOnlyWorkspace
    {
        let capture = declared.sandbox.as_deref() == Some("read-only-workspace")
            && declared.network.as_deref() == Some("deny")
            && !declared.inputs.is_empty()
            && declared
                .toolchain_identity
                .as_deref()
                .is_some_and(|id| !id.is_empty())
            && declared.stdout.is_some()
            && declared.outputs.as_slice() == declared.stdout.as_slice()
            && declared.local_state.is_none()
            && declared.rewritten_inputs.is_empty()
            && !declared.track_reads;
        anyhow::ensure!(
            declared.operation.is_none() && (!declared.cacheable || capture) && !declared.inherit_parent_env
                && !declared.intermediate && declared.clean_paths.is_empty()
                && declared.create_dirs.is_empty() && declared.arg_files.is_empty(),
            "read-only-workspace requires an uncached command or deterministic stdout capture without setup, inherited environment, or intermediate outputs"
        );
    }
    let inherited = with_inherited_env(workspace, declared, sandbox_override)?;
    let declared = inherited.as_ref().unwrap_or(declared);
    let env_keys = declared.env.keys().cloned().collect::<Vec<_>>();
    tracing::trace!(
        identifier = ?declared.identifier,
        argv_len = declared.argv.len(),
        env_keys = ?env_keys,
        inputs = declared.inputs.len(),
        outputs = declared.outputs.len(),
        "declared graph action"
    );
    let input_fingerprint = compose_input_fingerprint_with_available(
        workspace,
        declared,
        module_source_digest,
        dep_action_digests,
        available_inputs,
        source_digest_cache,
    )?;
    let input_digest = input_fingerprint.input_digest;
    let action = match &declared.operation {
        None => lower_command(declared, Some(input_digest), sandbox_override)?,
        Some(operation) => {
            let mut action = operation_to_action(operation.clone(), input_digest)?;
            action.reserve_network_memory(declared.resources.memory_bytes);
            action
        }
    };
    Ok(PreparedDeclaredAction {
        action,
        input_fingerprint,
    })
}

pub(super) fn lower_command(
    declared: &DeclaredAction,
    input_digest: Option<Digest>,
    sandbox_override: SandboxMode,
) -> Result<Action> {
    let inputs = declared_action_inputs(declared)?;
    let outputs = declared
        .outputs
        .iter()
        .map(|path| {
            WorkspacePath::try_from(path.as_str())
                .with_context(|| format!("invalid declared output path `{path}`"))
        })
        .collect::<Result<Vec<_>>>()?;
    let stdout_path = declared
        .stdout
        .as_deref()
        .map(|path| workspace_path(path, "run_action stdout path"))
        .transpose()?
        .map(Box::new);
    let stderr_path = declared
        .stderr
        .as_deref()
        .map(|path| workspace_path(path, "run_action stderr path"))
        .transpose()?
        .map(Box::new);
    Ok(Action::RunCommand {
        argv: declared
            .argv
            .iter()
            .map(|value| struo_core::portable_host_value(value))
            .collect(),
        env: declared
            .env
            .iter()
            .map(|(key, value)| (key.clone(), struo_core::portable_host_value(value)))
            .collect(),
        cwd: declared
            .cwd
            .as_deref()
            .map(|cwd| workspace_path(cwd, "run_action cwd"))
            .transpose()?,
        input_digest,
        inputs,
        outputs,
        stdout_path,
        stderr_path,
        output_symlink_mode: OutputSymlinkMode::default(),
        resources: declared.resources.clone(),
        sandbox: effective_sandbox(declared.sandbox.as_deref(), sandbox_override)?,
        network: effective_network(declared.network.as_deref())?,
        timeout_ms: declared.timeout_ms,
        success_exit_codes: declared.success_exit_codes.clone(),
        remote: None,
        toolchain_guard: toolchain_guard(declared).map(Box::new),
    })
}

/// What the toolchain guard checks around a command that requires
/// toolchains: every root its requirements allow, with the evidence digest
/// to find there, and the environment their records control.
fn toolchain_guard(declared: &DeclaredAction) -> Option<struo_core::toolchain_guard::Manifest> {
    let toolchain = declared.toolchain.as_ref()?;
    let mut roots = BTreeMap::new();
    let mut action_env = BTreeMap::new();
    for requirement in &toolchain.requirements {
        for root in &requirement.guard_roots {
            roots.insert((root.instance.clone(), root.root.clone()), root.clone());
        }
        action_env.extend(requirement.action_env.clone());
    }
    let roots: Vec<_> = roots.into_values().collect();
    Some(struo_core::toolchain_guard::Manifest {
        protocol: struo_core::toolchain_guard::PROTOCOL,
        roots,
        action_env,
        scratch_tmpdir: !declared.env.contains_key("TMPDIR"),
        scratch_home: false,
        outputs: Vec::new(),
        relocatable: toolchain.relocatable,
        normalize: toolchain.normalize_roots.iter().map(Into::into).collect(),
        measurements: None,
    })
}

/// Whether `action` is a guarded command whose outputs may depend on where
/// its toolchains are installed, so running it here needs
/// `pin_toolchain_roots_to_host` first.
pub(super) fn needs_host_pin(action: &Action) -> bool {
    matches!(action, Action::RunCommand { toolchain_guard: Some(manifest), .. } if !manifest.relocatable)
}

/// Pin every root of such a command to the installation this host has, so
/// its key names the location. Blocks while it hashes installations this
/// process has not seen.
pub(super) fn pin_toolchain_roots_to_host(action: &mut Action) {
    if let Action::RunCommand {
        toolchain_guard: Some(manifest),
        ..
    } = action
    {
        if !manifest.relocatable {
            manifest
                .roots
                .iter_mut()
                .for_each(struo_core::toolchain_path::pin_to_host);
        }
    }
}

pub(super) fn materialize_declared_arg_files(
    workspace: &Path,
    arg_files: &[DeclaredArgFile],
) -> Result<()> {
    for arg_file in arg_files {
        let path = workspace_path(&arg_file.path, "arg_files path")?;
        let absolute = path.resolve(workspace);
        if let Some(parent) = absolute.parent() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("creating parent directory for arg file `{}`", path.as_str())
            })?;
        }
        let content = declared_arg_file_content(arg_file)?;
        std::fs::write(&absolute, content)
            .with_context(|| format!("writing arg file `{}`", path.as_str()))?;
    }
    Ok(())
}

pub(super) fn declared_arg_file_content(arg_file: &DeclaredArgFile) -> Result<Vec<u8>> {
    match arg_file.format {
        DeclaredArgFileFormat::LineDelimited => declared_arg_file_lines(arg_file, |arg| {
            validate_arg_file_line(arg_file, arg)?;
            Ok(arg.to_string())
        }),
    }
}

pub(super) fn declared_arg_file_lines(
    arg_file: &DeclaredArgFile,
    format: impl Fn(&str) -> Result<String>,
) -> Result<Vec<u8>> {
    let mut content = Vec::new();
    for arg in &arg_file.args {
        let line = format(arg)?;
        content.extend_from_slice(line.as_bytes());
        content.push(b'\n');
    }
    Ok(content)
}

pub(super) fn validate_arg_file_line(arg_file: &DeclaredArgFile, arg: &str) -> Result<()> {
    if arg.contains('\n') || arg.contains('\r') {
        anyhow::bail!(
            "{} arg file `{}` contains an argument with a newline",
            declared_arg_file_format_name(arg_file.format),
            arg_file.path
        );
    }
    Ok(())
}

pub(super) fn declared_arg_file_format_name(format: DeclaredArgFileFormat) -> &'static str {
    match format {
        DeclaredArgFileFormat::LineDelimited => "line-delimited",
    }
}

#[allow(clippy::too_many_lines)]
pub(super) fn operation_to_action(
    operation: DeclaredActionOperation,
    input_digest: Digest,
) -> Result<Action> {
    Ok(match operation {
        DeclaredActionOperation::ExpandActions { .. } => {
            anyhow::bail!("deferred actions must be expanded before execution")
        }
        DeclaredActionOperation::WriteFile { path, bytes } => Action::WriteFile {
            path: workspace_path(&path, "write_path path")?,
            bytes: bytes.into(),
            input_digest: Some(input_digest),
        },
        DeclaredActionOperation::CopyPath {
            sources,
            destination,
            mode,
        } => Action::CopyPath {
            sources: sources
                .iter()
                .map(|source| workspace_path(source, "copy_path source"))
                .collect::<Result<Vec<_>>>()?,
            destination: workspace_path(&destination, "copy_path destination")?,
            mode: match mode {
                DeclaredCopyPathMode::File => CopyPathMode::File,
                DeclaredCopyPathMode::ExecutableFile => CopyPathMode::ExecutableFile,
                DeclaredCopyPathMode::Tree => CopyPathMode::Tree,
                DeclaredCopyPathMode::TreeExcept { exclude_names } => {
                    CopyPathMode::TreeExcept { exclude_names }
                }
                DeclaredCopyPathMode::Files { strip_prefix } => CopyPathMode::Files {
                    strip_prefix: workspace_path(&strip_prefix, "copy_path strip_prefix")?,
                },
            },
            input_digest: Some(input_digest),
        },
        DeclaredActionOperation::LinkPath {
            source,
            destination,
        } => Action::LinkPath {
            source: workspace_path(&source, "link_path source")?,
            destination: workspace_path(&destination, "link_path destination")?,
            input_digest: Some(input_digest),
        },
        DeclaredActionOperation::MaterializeHostFile {
            source,
            source_sha256,
            source_mode,
            destination,
        } => {
            let source = std::path::PathBuf::from(source);
            if !source.is_absolute() {
                anyhow::bail!(
                    "invalid materialize_host_file source `{}`: expected an absolute path",
                    source.display()
                );
            }
            Action::MaterializeHostFile {
                source,
                source_sha256,
                source_mode,
                destination: workspace_path(&destination, "materialize_host_file destination")?,
                input_digest: Some(input_digest),
            }
        }
        DeclaredActionOperation::MaterializeHostTree {
            source,
            source_sha256,
            destination,
        } => {
            let source = std::path::PathBuf::from(source);
            if !source.is_absolute() {
                anyhow::bail!(
                    "invalid materialize_host_tree source `{}`: expected an absolute path",
                    source.display()
                );
            }
            Action::MaterializeHostTree {
                source,
                source_sha256,
                destination: workspace_path(&destination, "materialize_host_tree destination")?,
                input_digest: Some(input_digest),
            }
        }
        DeclaredActionOperation::PreparePath { path, mode } => Action::PreparePath {
            path: workspace_path(&path, "prepare_path path")?,
            mode: match mode {
                DeclaredPreparePathMode::Remove => PreparePathMode::Remove,
                DeclaredPreparePathMode::Directory => PreparePathMode::Directory,
                DeclaredPreparePathMode::Unlink => PreparePathMode::Unlink,
            },
            input_digest: Some(input_digest),
        },
        DeclaredActionOperation::WriteTreeDigest {
            root,
            output,
            include_suffixes,
        } => Action::WriteTreeDigest {
            root: workspace_path(&root, "write_tree_digest root")?,
            output: workspace_path(&output, "write_tree_digest output")?,
            include_suffixes,
            input_digest: Some(input_digest),
        },
        DeclaredActionOperation::MergeTestCoverage {
            target,
            inventory,
            results,
            output,
            partial,
        } => Action::MergeTestCoverage {
            target,
            inventory: workspace_path(&inventory, "coverage inventory")?,
            results: results
                .iter()
                .map(|path| workspace_path(path, "coverage observation"))
                .collect::<Result<_>>()?,
            output: workspace_path(&output, "coverage output")?,
            partial,
            input_digest: Some(input_digest),
        },
        DeclaredActionOperation::WriteArchive {
            entries,
            output,
            sha256_output,
            uncompressed_sha256_output,
            format,
        } => archive_to_action(
            entries,
            &output,
            sha256_output.as_deref(),
            uncompressed_sha256_output.as_deref(),
            format,
            input_digest,
        )?,
        DeclaredActionOperation::DownloadFile {
            url,
            sha256,
            destination,
            authorization_env,
        } => Action::DownloadFile {
            url,
            sha256,
            destination: workspace_path(&destination, "download_file destination")?,
            authorization_env,
            input_digest: Some(input_digest),
        },
        DeclaredActionOperation::ExtractArchive {
            source,
            destination,
            format,
            strip_components,
        } => Action::ExtractArchive {
            source: workspace_path(&source, "extract_archive source")?,
            destination: workspace_path(&destination, "extract_archive destination")?,
            format,
            strip_components,
            input_digest: Some(input_digest),
        },
        DeclaredActionOperation::GitAcquire {
            url,
            revision,
            destination,
            submodules,
            omit_absolute_links,
            cache_only,
        } => Action::GitAcquire {
            url,
            revision,
            destination: workspace_path(&destination, "git_acquire destination")?,
            submodules,
            omit_absolute_links,
            cache_only,
            input_digest: Some(input_digest),
        },
        DeclaredActionOperation::FetchResponse {
            url,
            git_revision,
            git_object_prefix,
            destination,
            trust_identity,
            refresh_identity,
            max_bytes,
            request_headers,
            response_headers,
            allow_not_found,
            capture_errors,
            follow_redirects,
            integrity,
            record_sha256,
            authorization_env,
            cache_only,
        } => Action::FetchResponse {
            url,
            git_revision,
            git_object_prefix,
            destination: workspace_path(&destination, "fetch_response destination")?,
            trust_identity,
            refresh_identity,
            max_bytes,
            request_headers,
            response_headers,
            allow_not_found,
            capture_errors,
            follow_redirects,
            integrity,
            record_sha256,
            authorization_env,
            cache_only,
            input_digest: Some(input_digest),
            resources: struo_core::ResourceRequest::network(0),
        },
        DeclaredActionOperation::Download {
            urls,
            integrity,
            extract,
            strip_components,
            executables,
            destination,
            request_headers,
            authorization_env,
        } => Action::Download {
            urls,
            integrity,
            extract,
            strip_components,
            executables,
            destination: workspace_path(&destination, "download destination")?,
            request_headers,
            authorization_env,
            input_digest: Some(input_digest),
            resources: struo_core::ResourceRequest::network(0),
        },
        DeclaredActionOperation::ExtractZip {
            source,
            destination,
        } => Action::ExtractZip {
            source: workspace_path(&source, "extract_zip source")?,
            destination: workspace_path(&destination, "extract_zip destination")?,
            input_digest: Some(input_digest),
        },
    })
}

pub(super) fn archive_to_action(
    entries: Vec<struo_frontend::analysis::DeclaredArchiveEntry>,
    output: &str,
    sha256_output: Option<&str>,
    uncompressed_sha256_output: Option<&str>,
    format: DeclaredArchiveFormat,
    input_digest: Digest,
) -> Result<Action> {
    let entries = entries
        .into_iter()
        .map(|entry| {
            Ok(ArchiveEntry {
                kind: match entry.kind {
                    DeclaredArchiveEntryKind::File => ArchiveEntryKind::File,
                    DeclaredArchiveEntryKind::Directory => ArchiveEntryKind::Directory,
                    DeclaredArchiveEntryKind::Tree => ArchiveEntryKind::Tree,
                    DeclaredArchiveEntryKind::Symlink => ArchiveEntryKind::Symlink,
                },
                source: entry
                    .source
                    .as_deref()
                    .map(|source| workspace_path(source, "write_archive entry source"))
                    .transpose()?,
                path: entry.path,
                target: entry.target,
                mode: entry.mode,
                directory_mode: entry.directory_mode,
                owner_id: entry.owner_id,
                group_id: entry.group_id,
                mtime: entry.mtime,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Action::WriteArchive {
        entries,
        output: workspace_path(output, "write_archive output")?,
        sha256_output: sha256_output
            .map(|path| workspace_path(path, "write_archive sha256_output"))
            .transpose()?,
        uncompressed_sha256_output: uncompressed_sha256_output
            .map(|path| workspace_path(path, "write_archive uncompressed_sha256_output"))
            .transpose()?,
        format: match format {
            DeclaredArchiveFormat::Tar => ArchiveFormat::Tar,
            DeclaredArchiveFormat::TarGz => ArchiveFormat::TarGz,
            DeclaredArchiveFormat::Zip => ArchiveFormat::Zip,
        },
        input_digest: Some(input_digest),
    })
}

pub(super) fn workspace_path(path: &str, context: &str) -> Result<WorkspacePath> {
    WorkspacePath::try_from(path).with_context(|| format!("invalid {context} `{path}`"))
}

/// Declared inputs that do not exist in the workspace. During isolated action
/// validation these are outputs a prior action or dependency target would have
/// produced, which the probe never runs. Malformed paths are left out so
/// `declared_to_action` can surface them as the usual invalid-path error.
pub(super) fn missing_declared_inputs(workspace: &Path, declared: &DeclaredAction) -> Vec<String> {
    declared
        .inputs
        .iter()
        .filter(|input| {
            WorkspacePath::try_from(input.as_str())
                .is_ok_and(|path| !path.resolve(workspace).exists())
        })
        .cloned()
        .collect()
}

pub(super) fn declared_action_inputs(declared: &DeclaredAction) -> Result<Vec<WorkspacePath>> {
    let mut inputs = declared
        .inputs
        .iter()
        .map(|path| workspace_path(path, "run_action input"))
        .collect::<Result<Vec<_>>>()?;
    for arg_file in &declared.arg_files {
        inputs.push(workspace_path(&arg_file.path, "run_action arg file")?);
    }
    inputs.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    inputs.dedup_by(|a, b| a.as_str() == b.as_str());
    Ok(inputs)
}

pub(super) fn effective_sandbox(
    declared: Option<&str>,
    sandbox_override: SandboxMode,
) -> Result<SandboxMode> {
    let declared = match declared {
        Some(raw) => raw
            .parse::<SandboxMode>()
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("parsing sandbox policy `{raw}`"))?,
        None => SandboxMode::Off,
    };
    anyhow::ensure!(
        !matches!(
            (declared, sandbox_override),
            (
                SandboxMode::ReadOnlyWorkspace,
                SandboxMode::Inputs | SandboxMode::CopiedInputs
            ) | (
                SandboxMode::Inputs | SandboxMode::CopiedInputs,
                SandboxMode::ReadOnlyWorkspace
            )
        ),
        "read-only-workspace cannot be combined with input staging"
    );
    Ok(declared.stronger(sandbox_override))
}

pub(super) fn effective_network(declared: Option<&str>) -> Result<NetworkPolicy> {
    match declared {
        Some(raw) => raw
            .parse::<NetworkPolicy>()
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("parsing network policy `{raw}`")),
        // Actions that do not declare a network policy default to
        // unrestricted. The reproducible-build effort meant to switch
        // this to `Deny`, but doing so broke every action that spawns
        // a subprocess needing a socketpair for stdout/stderr (the
        // Linux seccomp filter denies related syscalls) and every
        // action that in turn wraps itself in a macOS Seatbelt profile
        // (nested `sandbox_apply` calls are refused on recent runners).
        // Actions that genuinely need network isolation opt in with
        // `network = "deny"` explicitly.
        None => Ok(NetworkPolicy::Unrestricted),
    }
}

pub(super) fn ensure_output_parent_dirs(workspace: &Path, outputs: &[WorkspacePath]) -> Result<()> {
    for output in outputs {
        let absolute = output.resolve(workspace);
        if let Some(parent) = absolute.parent() {
            let mut directories = parent
                .ancestors()
                .take_while(|directory| *directory != workspace)
                .collect::<Vec<_>>();
            directories.reverse();
            for directory in directories {
                if directory.is_dir() {
                    continue;
                }
                let blocker = std::fs::symlink_metadata(directory).ok();
                if blocker.as_ref().is_some_and(std::fs::Metadata::is_dir) {
                    continue;
                }
                if blocker.is_some() {
                    let path = output.as_str();
                    let managed = path.starts_with(".struo/out/")
                        || path.contains("/.struo/out/")
                        || path.starts_with(".struo/tmp/")
                        || path.contains("/.struo/tmp/");
                    if !managed {
                        anyhow::bail!(
                            "output `{}` has a non-directory parent `{}`",
                            output.as_str(),
                            directory.display()
                        );
                    }
                    std::fs::remove_file(directory).with_context(|| {
                        format!(
                            "removing stale non-directory parent for output `{}`",
                            output.as_str()
                        )
                    })?;
                }
                match std::fs::create_dir(directory) {
                    Ok(()) => {}
                    Err(error)
                        if error.kind() == std::io::ErrorKind::AlreadyExists
                            && directory.is_dir() => {}
                    Err(error) => {
                        return Err(error).with_context(|| {
                            format!("creating parent directory for output `{}`", output.as_str())
                        });
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn compose_input_digest(
    workspace: &Path,
    declared: &DeclaredAction,
    module_source_digest: Digest,
    dep_action_digests: &[(String, Digest)],
) -> Result<Digest> {
    compose_input_digest_with_available(
        workspace,
        declared,
        module_source_digest,
        dep_action_digests,
        &BTreeMap::new(),
        None,
    )
}

#[cfg(test)]
pub(super) fn compose_input_digest_with_available(
    workspace: &Path,
    declared: &DeclaredAction,
    module_source_digest: Digest,
    dep_action_digests: &[(String, Digest)],
    available_inputs: &BTreeMap<String, AvailableInput>,
    source_digest_cache: Option<&SourceDigestCache>,
) -> Result<Digest> {
    Ok(compose_input_fingerprint_with_available(
        workspace,
        declared,
        module_source_digest,
        dep_action_digests,
        available_inputs,
        source_digest_cache,
    )?
    .input_digest)
}

/// Find the action output a declared input comes from: an exact match, or the
/// closest enclosing directory output.
///
/// A rule may declare one file inside a directory that another action emits,
/// such as the build script inside a snapshot of a package's sources. That
/// file is only on disk once the producing action's outputs are materialized,
/// and a cache hit defers materialization until some later action misses. The
/// digest therefore has to come from the producer, not from the filesystem,
/// or hashing the input fails outright on a hit and disagrees with the miss
/// path when it succeeds.
pub(super) fn resolve_available_input<'a>(
    available_inputs: &'a BTreeMap<String, AvailableInput>,
    input: &str,
) -> Option<&'a AvailableInput> {
    enclosing_available_output(available_inputs, input).map(|(_, available)| available)
}

/// The output path whose materialization puts `input` on disk, paired with its
/// blob digest. Mirrors [`resolve_available_input`] for the staging step.
pub(super) fn enclosing_available_output<'a>(
    available_inputs: &'a BTreeMap<String, AvailableInput>,
    input: &str,
) -> Option<(&'a String, &'a AvailableInput)> {
    let (first, _) = available_inputs.first_key_value()?;
    let (last, _) = available_inputs.last_key_value()?;
    // Whole components are not ordered like paths: `a-` sorts before `a/file`.
    if input < first.as_str() || input.as_bytes().first() > last.as_bytes().first() {
        return None;
    }
    if let Some((path, available)) = available_inputs.get_key_value(input) {
        return Some((path, available));
    }
    let mut candidate = input;
    while let Some((parent, _)) = candidate.rsplit_once('/') {
        if let Some((path, available)) = available_inputs.get_key_value(parent) {
            return Some((path, available));
        }
        candidate = parent;
    }
    None
}

pub(super) fn generated_input_children<'a>(
    available: &'a BTreeMap<String, AvailableInput>,
    input: &str,
) -> impl Iterator<Item = (&'a String, &'a AvailableInput)> {
    let prefix = format!("{input}/");
    available
        .range(prefix.clone()..)
        .take_while(move |(path, _)| path.starts_with(&prefix))
}

/// Every output that puts `input` on disk: the one that holds it, and the later
/// ones written inside it. Empty for a directory without an output of its own.
pub(super) fn available_outputs_of<'a>(
    available: &'a BTreeMap<String, AvailableInput>,
    input: &str,
) -> impl Iterator<Item = (&'a String, &'a AvailableInput)> {
    let holder = enclosing_available_output(available, input);
    let held = holder.is_some();
    holder
        .into_iter()
        .chain(generated_input_children(available, input).take_while(move |_| held))
}

/// What `input` holds once the outputs written inside `available` replaced
/// parts of it.
fn generated_input_digest(
    available_inputs: &BTreeMap<String, AvailableInput>,
    input: &str,
    available: &AvailableInput,
) -> Digest {
    let mut children = generated_input_children(available_inputs, input).peekable();
    if children.peek().is_none() {
        return available.blob_digest;
    }
    let mut builder = InputDigestBuilder::new(b"struo.overlaid-input.v1\0");
    builder.push_keyed(b"", &available.blob_digest);
    for (path, child) in children {
        builder.push_keyed(path.as_bytes(), &child.blob_digest);
    }
    builder.finish()
}

pub(super) fn compose_input_fingerprint_with_available(
    workspace: &Path,
    declared: &DeclaredAction,
    _module_source_digest: Digest,
    dep_action_digests: &[(String, Digest)],
    available_inputs: &BTreeMap<String, AvailableInput>,
    source_digest_cache: Option<&SourceDigestCache>,
) -> Result<InputFingerprintManifest> {
    let mut builder = InputDigestBuilder::new(b"struo.declared_action.input.v6\0");
    push_declared_action_metadata(&mut builder, declared, workspace)?;
    // Read-only captures see original paths. A producer's blob digest cannot
    // tell SourceCheck whether someone edited the checkout during the command.
    if declared.is_workspace_capture() {
        builder.push_bytes_component(
            "command",
            "workspace",
            workspace.as_os_str().as_encoded_bytes(),
        );
        for value in declared.argv.iter().chain(declared.env.values()) {
            let resolved = struo_core::resolve_execution_value(value, workspace);
            builder.push_bytes(resolved.as_bytes());
        }
        for input in declared.inputs.iter().collect::<BTreeSet<_>>() {
            if resolve_available_input(available_inputs, input).is_none() {
                continue;
            }
            let digest = struo_core::digest_source_path(workspace, input);
            // A pending restore has no stable preimage to publish against.
            let digest = digest.unwrap_or_else(|_| struo_core::unrepeatable_digest());
            builder.push_keyed_component("source", input, input.as_bytes(), &digest);
        }
    }
    super::input_sets::compose(&declared.inputs, &mut builder, |input| {
        if let Some(available) = resolve_available_input(available_inputs, input) {
            let digest = generated_input_digest(available_inputs, input, available);
            let category = if available.same_target {
                "generated-input"
            } else {
                "dependency-output"
            };
            Ok(InputFingerprintComponent::new(category, input, digest))
        } else {
            let generated_directory = generated_input_children(available_inputs, input)
                .next()
                .is_some();
            let digest = match source_digest_cache {
                Some(cache) if !generated_directory => cache.digest(workspace, input),
                _ => struo_core::digest_source_path(workspace, input),
            }
            .with_context(|| format!("hashing declared input `{input}`"))?;
            Ok(InputFingerprintComponent::new("source", input, digest))
        }
    })?;

    for (label, digest) in dep_action_digests {
        if label.starts_with("same-target:") {
            let key = format!("dep:{label}");
            builder.push_keyed_component("dependency", label, key.as_bytes(), digest);
        }
    }

    Ok(builder.finish_with_fingerprint())
}

pub(super) fn push_declared_action_metadata(
    builder: &mut InputDigestBuilder,
    declared: &DeclaredAction,
    workspace: &Path,
) -> Result<()> {
    let toolchain_identity = declared
        .toolchain_identity
        .as_deref()
        .map(|identity| canonical_action_value(identity, workspace));
    let identities = serde_json::to_vec(&(&toolchain_identity, &declared.identifier))
        .context("serializing declared action identities")?;
    builder.push_bytes(&identities);
    if let Some(identity) = &toolchain_identity {
        builder.record_bytes("toolchain", "identity", identity.as_bytes());
    }
    if let Some(identifier) = &declared.identifier {
        builder.record_bytes("action", "identifier", identifier.as_bytes());
    }
    if let Some(toolchain) = &declared.toolchain {
        let encoded =
            serde_json::to_vec(toolchain).context("serializing declared toolchain use")?;
        builder.push_bytes_component("toolchain", "requirements", &encoded);
    }
    if let Some(operation) = &declared.operation {
        let keyed = keyed_operation(operation);
        let encoded =
            serde_json::to_vec(&keyed).context("serializing declared action operation")?;
        builder.push_bytes_component("command", "operation", &encoded);
    }
    let canonical_argv = serde_json::to_string(
        &declared
            .argv
            .iter()
            .map(|value| canonical_action_value(value, workspace))
            .collect::<Vec<_>>(),
    )
    .context("serializing declared action arguments")?;
    builder.push_bytes(canonical_argv.as_bytes());
    if declared.private_artifact_outputs {
        builder.push_bytes_component("command", "workspace-private-artifacts", b"v1");
    }
    if !declared.argv.is_empty() {
        builder.record_bytes("command", "arguments", canonical_argv.as_bytes());
    }
    if let Some(stdout) = &declared.stdout {
        builder.push_keyed_component(
            "command",
            "stdout-path",
            b"stdout",
            &Digest::of_bytes(stdout.as_bytes()),
        );
    }
    if let Some(stderr) = &declared.stderr {
        builder.push_keyed_component(
            "command",
            "stderr-path",
            b"stderr",
            &Digest::of_bytes(stderr.as_bytes()),
        );
    }
    let encoded_arg_files =
        serde_json::to_vec(&declared.arg_files).context("serializing declared action arg files")?;
    builder.push_bytes(&encoded_arg_files);
    if !declared.arg_files.is_empty() {
        builder.record_bytes("command", "argument-files", &encoded_arg_files);
    }
    let canonical_env = declared
        .env
        .iter()
        .map(|(key, value)| (key, canonical_action_value(value, workspace)))
        .collect::<BTreeMap<_, _>>();
    for (key, value) in &canonical_env {
        builder.push_bytes(key.as_bytes());
        builder.push_bytes(value.as_bytes());
        builder.record_bytes("environment", format!("variable:{key}"), value.as_bytes());
    }
    if !canonical_env.is_empty() {
        let encoded =
            serde_json::to_vec(&canonical_env).context("serializing declared environment")?;
        builder.record_bytes("environment", "declared", &encoded);
    }
    for path in &declared.clean_paths {
        builder.push_bytes(b"clean_path");
        builder.push_bytes(path.as_bytes());
    }
    for path in &declared.create_dirs {
        builder.push_bytes(b"create_dir");
        builder.push_bytes(path.as_bytes());
    }
    if !declared.clean_paths.is_empty() || !declared.create_dirs.is_empty() {
        let encoded = serde_json::to_vec(&(&declared.clean_paths, &declared.create_dirs))
            .context("serializing declared path setup")?;
        builder.record_bytes("command", "path-setup", &encoded);
    }
    if let Some(cwd) = &declared.cwd {
        builder.push_bytes(b"cwd").push_bytes(cwd.as_bytes());
        builder.record_bytes("command", "working-directory", cwd.as_bytes());
    }
    Ok(())
}

fn keyed_operation(operation: &DeclaredActionOperation) -> DeclaredActionOperation {
    // Where a download comes from is not what it is: mirrors and
    // credentials stay out of the key so the pin alone decides a hit.
    let mut keyed = operation.clone();
    if let DeclaredActionOperation::Download {
        urls,
        request_headers,
        authorization_env,
        ..
    } = &mut keyed
    {
        urls.clear();
        request_headers.clear();
        *authorization_env = None;
    }
    if let DeclaredActionOperation::FetchResponse {
        authorization_env,
        cache_only,
        ..
    } = &mut keyed
    {
        *authorization_env = None;
        *cache_only = false;
    }
    if let DeclaredActionOperation::GitAcquire { cache_only, .. } = &mut keyed {
        *cache_only = false;
    }
    if let DeclaredActionOperation::MaterializeHostFile { source, .. }
    | DeclaredActionOperation::MaterializeHostTree { source, .. } = &mut keyed
    {
        source.clear();
    }
    keyed
}

/// Spell workspace, data, and cache paths with markers for fingerprints
/// and for spotting values that name the checkout. Only whole workspace
/// paths match: with workspace `/app`, `/apps/tool` stays as it is.
pub(super) fn canonical_action_value(value: &str, workspace: &Path) -> String {
    let workspace = workspace.to_string_lossy();
    let workspace = workspace.trim_end_matches(['/', '\\']);
    if workspace.is_empty() {
        return struo_core::portable_host_value(value);
    }
    let mut canonical = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(index) = rest.find(workspace) {
        let end = index + workspace.len();
        let whole = rest[end..].chars().next().is_none_or(|next| {
            next.is_whitespace() || matches!(next, '/' | '\\' | '"' | '\'' | ':' | ';' | '=' | ',')
        });
        canonical.push_str(&rest[..index]);
        canonical.push_str(if whole {
            "{{struo.execution_root}}"
        } else {
            workspace
        });
        rest = &rest[end..];
    }
    canonical.push_str(rest);
    struo_core::portable_host_value(&canonical)
}

#[cfg(test)]
mod tests {
    use super::replace_whole_path;

    #[test]
    fn replaces_only_whole_paths() {
        assert_eq!(replace_whole_path("/tmp/ws", "/tmp/ws", "R"), "R");
        assert_eq!(
            replace_whole_path("/tmp/ws/sub:/tmp/ws-old/bin:/data/tmp/ws/x", "/tmp/ws", "R"),
            "R/sub:/tmp/ws-old/bin:/data/tmp/ws/x"
        );
        assert_eq!(replace_whole_path("-I /tmp/ws/a", "/tmp/ws", "R"), "-I R/a");
    }
}

#[cfg(test)]
mod git_tests {
    use super::*;

    #[test]
    fn git_acquire_lowers_with_repository_keyed_fingerprints() {
        let workspace = tempfile::tempdir().unwrap();
        let declared = |url: &str, revision: &str| -> DeclaredAction {
            serde_json::from_value(serde_json::json!({
                "operation": {
                    "kind": "git_acquire", "url": url, "revision": revision,
                    "destination": "out/source", "submodules": "reject"
                },
                "outputs": ["out/source"]
            }))
            .unwrap()
        };
        let prepare = |declared: &DeclaredAction| {
            declared_to_action(
                workspace.path(),
                declared,
                Digest::of_bytes(b"module"),
                &[],
                SandboxMode::Off,
            )
            .unwrap()
        };
        let pin = "ab".repeat(20);
        let base = prepare(&declared("https://example.test/source", &pin));
        assert!(
            matches!(base, Action::GitAcquire { ref submodules, .. } if submodules == "reject")
        );
        for other in [
            prepare(&declared("https://example.test/other", &pin)),
            prepare(&declared("file:///local/source", &pin)),
            prepare(&declared("https://example.test/source", &"cd".repeat(20))),
        ] {
            assert_ne!(base.input_digest(), other.input_digest());
            assert_ne!(base.digest(), other.digest());
        }
    }
}
