//! Portable filesystem actions that need no command.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{anyhow, Context};
use starlark::environment::GlobalsBuilder;
use starlark::starlark_module;
use starlark::values::none::NoneType;
use starlark::values::Value;

use super::observation::observe_host_path;
use super::{
    copy_path_outputs, file_sha256_hex, host_tree_digest_cache, parse_archive_format,
    parse_copy_path_mode, parse_prepare_path_mode, unpack_archive_entries, unpack_copy_sources,
    unpack_write_content,
};
use crate::analysis::presentation::{
    record_action, record_action_once, unpack_presentation, unpack_source_files,
};
use crate::analysis::store::{
    analysis_active, observe, with_store, DeclaredAction, DeclaredActionOperation,
    DeclaredArchiveFormat, DeclaredPreparePathMode, Observation,
};
use crate::analysis::values::{unpack_string_dict, unpack_string_list};

fn validate_zip_paths(source: &str, destination: &str) -> anyhow::Result<()> {
    let source = struo_foundation::WorkspacePath::try_from(source)?;
    let destination = struo_foundation::WorkspacePath::try_from(destination)?;
    let workspace = with_store(|store| store.unwrap().workspace_root.clone());
    let source = source.resolve(&workspace);
    let destination = destination.resolve(&workspace);
    anyhow::ensure!(
        !source.starts_with(&destination) && !destination.starts_with(&source),
        "extract_zip source and destination must not overlap"
    );
    for path in [&source, &destination] {
        for ancestor in path.ancestors().take_while(|part| *part != workspace) {
            anyhow::ensure!(
                std::fs::read_link(ancestor).is_err(),
                "extract_zip path contains a symbolic link: {}",
                ancestor.display()
            );
            observe(Observation::SymlinkTarget {
                path: ancestor.to_string_lossy().into_owned(),
                target: String::new(),
            });
        }
    }
    Ok(())
}

#[starlark_module]
pub(super) fn file_action_globals(builder: &mut GlobalsBuilder) {
    /// Declare a portable action that writes text or bytes at the
    /// workspace-relative `path`. `content` may be a string or a list
    /// of integers in `0..=255`.
    fn write_path<'v>(
        path: &str,
        content: Value<'v>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        let bytes = unpack_write_content(content)?;
        anyhow::ensure!(
            !struo_foundation::toolchain_path::contains_toolchain_placeholder([
                String::from_utf8_lossy(&bytes).as_ref()
            ]),
            "write_path content cannot contain toolchain placeholders; only argv, env and argument files resolve them"
        );
        let action = DeclaredAction {
            secrets: crate::analysis::ActionSecrets::default(),
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: unpack_presentation(presentation),
            history: None,
            resources: struo_foundation::ResourceRequest::default(),
            local_state: None,
            operation: Some(DeclaredActionOperation::WriteFile {
                path: path.to_string(),
                bytes,
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: Vec::new().into(),
            outputs: vec![path.to_string()],
            stdout: None,
            stderr: None,
            clean_paths: Vec::new(),
            create_dirs: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            sandbox: None,
            network: None,
            timeout_ms: None,
            success_exit_codes: vec![0],
            cacheable: true,
            inherit_parent_env: false,
            depends_on_prior_actions: false,
            intermediate: false,
            private_artifact_outputs: false,
            read_only_outputs: false,
            track_reads: false,
            machine: None,
            untracked_entries: Vec::new(),
            rewritten_inputs: Vec::new(),
            toolchain_identity: None,
            toolchain: None,
            identifier: Some(format!("write_path:{path}")),
            display_name: display_name
                .or_else(|| Some(format!("Write {}", path.rsplit('/').next().unwrap_or(path)))),
            source_files: unpack_source_files(source_files)?,
        };
        record_action(action);
        Ok(NoneType)
    }

    /// Declare a portable copy action. The default copies one path by value,
    /// materializing a directory symlink at the destination.
    /// `kind = "executable_file"` copies one file and marks the copy
    /// executable. `kind = "tree"`
    /// copies directory contents and preserves their symlink layout. Tree
    /// copies accept files or directories; an empty list makes an empty tree.
    /// `kind = "files"` copies a list of files into the `destination`
    /// directory as one action, each at its path below `strip_prefix`.
    /// Declaring the same copy again with the same `identifier` is a no-op.
    #[allow(clippy::too_many_arguments)]
    fn copy_path<'v>(
        source: Value<'v>,
        destination: &str,
        kind: Option<String>,
        inputs: Option<Value<'v>>,
        toolchain_identity: Option<String>,
        identifier: Option<String>,
        cacheable: Option<bool>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
        #[starlark(require = named)] strip_prefix: Option<String>,
        #[starlark(require = named)] exclude_names: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        let exclude_names = exclude_names
            .map(|value| unpack_string_list(value, "exclude_names"))
            .transpose()?
            .unwrap_or_default();
        let mode = parse_copy_path_mode(kind.as_deref(), strip_prefix, exclude_names)?;
        let sources = unpack_copy_sources(source, &mode)?;
        let outputs = copy_path_outputs(&sources, destination, &mode)?;
        let mut inputs = inputs
            .map(|value| unpack_string_list(value, "inputs"))
            .transpose()?
            .unwrap_or_default();
        inputs.extend(sources.iter().cloned());
        inputs.sort();
        inputs.dedup();
        let action = DeclaredAction {
            secrets: crate::analysis::ActionSecrets::default(),
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: unpack_presentation(presentation),
            history: None,
            resources: struo_foundation::ResourceRequest::default(),
            local_state: None,
            operation: Some(DeclaredActionOperation::CopyPath {
                sources,
                destination: destination.to_string(),
                mode,
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: inputs.into(),
            outputs,
            stdout: None,
            stderr: None,
            clean_paths: Vec::new(),
            create_dirs: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            sandbox: None,
            network: None,
            timeout_ms: None,
            success_exit_codes: vec![0],
            cacheable: cacheable.unwrap_or(true),
            inherit_parent_env: false,
            depends_on_prior_actions: false,
            intermediate: false,
            private_artifact_outputs: false,
            read_only_outputs: false,
            track_reads: false,
            machine: None,
            untracked_entries: Vec::new(),
            rewritten_inputs: Vec::new(),
            toolchain_identity,
            toolchain: None,
            identifier: Some(identifier.unwrap_or_else(|| format!("copy_path:{destination}"))),
            display_name: display_name.or_else(|| {
                Some(format!(
                    "Copy {}",
                    destination.rsplit('/').next().unwrap_or(destination)
                ))
            }),
            source_files: unpack_source_files(source_files)?,
        };
        record_action_once(action);
        Ok(NoneType)
    }

    /// Snapshot an absolute host toolchain file into a workspace-relative
    /// output. The source digest is captured during analysis and verified
    /// again on execution, so cache identity follows file content.
    fn materialize_host_file<'v>(
        source: &str,
        destination: &str,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        let source_path = Path::new(source);
        if !source_path.is_absolute() {
            return Err(anyhow!(
                "materialize_host_file source must be absolute, got `{source}`"
            ));
        }
        if !source_path.is_file() {
            return Err(anyhow!(
                "materialize_host_file source is not a file: `{source}`"
            ));
        }
        observe_host_path(source_path)?;
        let source_sha256 = file_sha256_hex(source_path)
            .with_context(|| format!("hashing host file `{source}`"))?;
        // The digest is baked into the action, so a replay of this analysis
        // would hand the executor a digest for content that may have moved on.
        // Record it as the answer it is, so the replay is refused instead.
        observe(Observation::FileDigest {
            path: source.to_string(),
            sha256: source_sha256.clone(),
        });
        let source_mode = struo_host_tree::host_file_mode(&std::fs::metadata(source_path)?);
        observe(Observation::FileMode {
            path: source.to_string(),
            mode: source_mode,
        });
        let action = DeclaredAction {
            secrets: crate::analysis::ActionSecrets::default(),
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: unpack_presentation(presentation),
            history: None,
            resources: struo_foundation::ResourceRequest::default(),
            local_state: None,
            operation: Some(DeclaredActionOperation::MaterializeHostFile {
                source: source.to_string(),
                source_sha256,
                source_mode: Some(source_mode),
                destination: destination.to_string(),
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: Vec::new().into(),
            outputs: vec![destination.to_string()],
            stdout: None,
            stderr: None,
            clean_paths: Vec::new(),
            create_dirs: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            sandbox: None,
            network: None,
            timeout_ms: None,
            success_exit_codes: vec![0],
            cacheable: true,
            inherit_parent_env: false,
            depends_on_prior_actions: false,
            intermediate: false,
            private_artifact_outputs: false,
            read_only_outputs: false,
            track_reads: false,
            machine: None,
            untracked_entries: Vec::new(),
            rewritten_inputs: Vec::new(),
            toolchain_identity: None,
            toolchain: None,
            identifier: Some(format!("materialize_host_file:{destination}")),
            display_name: display_name.or_else(|| {
                Some(format!(
                    "Snapshot toolchain file {}",
                    destination.rsplit('/').next().unwrap_or(destination)
                ))
            }),
            source_files: unpack_source_files(source_files)?,
        };
        record_action_once(action);
        Ok(NoneType)
    }

    /// Snapshot an absolute host directory into a workspace-relative output.
    /// The source tree digest is captured during analysis and verified again
    /// on execution, so cache identity follows files, modes, and symlinks.
    fn materialize_host_tree<'v>(
        source: &str,
        destination: &str,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        let source_path = Path::new(source);
        if !source_path.is_absolute() {
            return Err(anyhow!(
                "materialize_host_tree source must be absolute, got `{source}`"
            ));
        }
        if !source_path.is_dir() {
            return Err(anyhow!(
                "materialize_host_tree source is not a directory: `{source}`"
            ));
        }
        observe_host_path(source_path)?;
        // The trees this snapshots are package sources in a dependency
        // cache: large, numerous, and immutable once unpacked. Hashing every
        // one of them on every graph load is the bulk of what an unchanged
        // build spends its time on, so consult the stat-described cache
        // first and only read bytes when the tree looks different.
        let source_sha256 = host_tree_digest_cache()
            .digest("host-tree", source_path, || {
                struo_host_tree::host_tree_sha256_hex(source_path)
            })
            .with_context(|| format!("hashing host directory `{source}`"))?;
        observe(Observation::TreeDigest {
            path: source.to_string(),
            sha256: source_sha256.clone(),
        });
        let action = DeclaredAction {
            secrets: crate::analysis::ActionSecrets::default(),
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: unpack_presentation(presentation),
            history: None,
            resources: struo_foundation::ResourceRequest::default(),
            local_state: None,
            operation: Some(DeclaredActionOperation::MaterializeHostTree {
                source: source.to_string(),
                source_sha256,
                destination: destination.to_string(),
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: Vec::new().into(),
            outputs: vec![destination.to_string()],
            stdout: None,
            stderr: None,
            clean_paths: Vec::new(),
            create_dirs: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            sandbox: None,
            network: None,
            timeout_ms: None,
            success_exit_codes: vec![0],
            cacheable: true,
            inherit_parent_env: false,
            depends_on_prior_actions: false,
            intermediate: false,
            private_artifact_outputs: false,
            read_only_outputs: false,
            track_reads: false,
            machine: None,
            untracked_entries: Vec::new(),
            rewritten_inputs: Vec::new(),
            toolchain_identity: None,
            toolchain: None,
            identifier: Some(format!("materialize_host_tree:{destination}")),
            display_name: display_name.or_else(|| {
                Some(format!(
                    "Snapshot toolchain tree {}",
                    destination.rsplit('/').next().unwrap_or(destination)
                ))
            }),
            source_files: unpack_source_files(source_files)?,
        };
        record_action_once(action);
        Ok(NoneType)
    }

    /// Link one workspace path to another without copying or caching
    /// the linked contents. Downstream actions still hash the linked
    /// tree when they declare it as an input.
    fn link_path<'v>(
        source: &str,
        destination: &str,
        identifier: Option<String>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        if source == destination {
            return Err(anyhow!("link_path source and destination must differ"));
        }
        let action = DeclaredAction {
            secrets: crate::analysis::ActionSecrets::default(),
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: unpack_presentation(presentation),
            history: None,
            resources: struo_foundation::ResourceRequest::default(),
            local_state: None,
            operation: Some(DeclaredActionOperation::LinkPath {
                source: source.to_string(),
                destination: destination.to_string(),
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: vec![source.to_string()].into(),
            outputs: vec![destination.to_string()],
            stdout: None,
            stderr: None,
            clean_paths: Vec::new(),
            create_dirs: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            sandbox: None,
            network: None,
            timeout_ms: None,
            success_exit_codes: vec![0],
            cacheable: false,
            inherit_parent_env: false,
            depends_on_prior_actions: false,
            intermediate: false,
            private_artifact_outputs: false,
            read_only_outputs: false,
            track_reads: false,
            machine: None,
            untracked_entries: Vec::new(),
            rewritten_inputs: Vec::new(),
            toolchain_identity: None,
            toolchain: None,
            identifier: Some(
                identifier.unwrap_or_else(|| format!("link_path:{source}:{destination}")),
            ),
            display_name: display_name.or_else(|| {
                Some(format!(
                    "Link {}",
                    destination.rsplit('/').next().unwrap_or(destination)
                ))
            }),
            source_files: unpack_source_files(source_files)?,
        };
        record_action(action);
        Ok(NoneType)
    }

    /// Declare an uncached portable path preparation action. `kind`
    /// must be `"remove"`, `"directory"`, or `"unlink"`.
    fn prepare_path<'v>(
        path: &str,
        kind: &str,
        identifier: Option<String>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        let mode = parse_prepare_path_mode(kind)?;
        let outputs = match mode {
            DeclaredPreparePathMode::Remove | DeclaredPreparePathMode::Unlink => Vec::new(),
            DeclaredPreparePathMode::Directory => vec![path.to_string()],
        };
        let action = DeclaredAction {
            secrets: crate::analysis::ActionSecrets::default(),
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: unpack_presentation(presentation),
            history: None,
            resources: struo_foundation::ResourceRequest::default(),
            local_state: None,
            operation: Some(DeclaredActionOperation::PreparePath {
                path: path.to_string(),
                mode,
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: Vec::new().into(),
            outputs,
            stdout: None,
            stderr: None,
            clean_paths: Vec::new(),
            create_dirs: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            sandbox: None,
            network: None,
            timeout_ms: None,
            success_exit_codes: vec![0],
            cacheable: false,
            inherit_parent_env: false,
            depends_on_prior_actions: false,
            intermediate: false,
            private_artifact_outputs: false,
            read_only_outputs: false,
            track_reads: false,
            machine: None,
            untracked_entries: Vec::new(),
            rewritten_inputs: Vec::new(),
            toolchain_identity: None,
            toolchain: None,
            identifier: Some(identifier.unwrap_or_else(|| format!("prepare_path:{kind}:{path}"))),
            display_name: display_name.or_else(|| {
                Some(format!(
                    "{} {}",
                    if kind == "remove" {
                        "Remove"
                    } else {
                        "Create directory"
                    },
                    path.rsplit('/').next().unwrap_or(path)
                ))
            }),
            source_files: unpack_source_files(source_files)?,
        };
        record_action(action);
        Ok(NoneType)
    }

    /// Declare a portable action that writes a deterministic digest
    /// listing for a workspace tree. Missing roots produce an empty
    /// file. `include_suffixes` filters files by path suffix when set.
    #[allow(clippy::too_many_arguments)]
    fn write_tree_digest<'v>(
        root: &str,
        output: &str,
        include_suffixes: Option<Value<'v>>,
        inputs: Option<Value<'v>>,
        identifier: Option<String>,
        cacheable: Option<bool>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        let include_suffixes = include_suffixes
            .map(|value| unpack_string_list(value, "include_suffixes"))
            .transpose()?
            .unwrap_or_default();
        let mut inputs = inputs
            .map(|value| unpack_string_list(value, "inputs"))
            .transpose()?
            .unwrap_or_default();
        inputs.push(root.to_string());
        inputs.sort();
        inputs.dedup();
        let action = DeclaredAction {
            secrets: crate::analysis::ActionSecrets::default(),
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: unpack_presentation(presentation),
            history: None,
            resources: struo_foundation::ResourceRequest::default(),
            local_state: None,
            operation: Some(DeclaredActionOperation::WriteTreeDigest {
                root: root.to_string(),
                output: output.to_string(),
                include_suffixes,
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: inputs.into(),
            outputs: vec![output.to_string()],
            stdout: None,
            stderr: None,
            clean_paths: Vec::new(),
            create_dirs: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            sandbox: None,
            network: None,
            timeout_ms: None,
            success_exit_codes: vec![0],
            cacheable: cacheable.unwrap_or(true),
            inherit_parent_env: false,
            depends_on_prior_actions: false,
            intermediate: false,
            private_artifact_outputs: false,
            read_only_outputs: false,
            track_reads: false,
            machine: None,
            untracked_entries: Vec::new(),
            rewritten_inputs: Vec::new(),
            toolchain_identity: None,
            toolchain: None,
            identifier: Some(identifier.unwrap_or_else(|| format!("write_tree_digest:{output}"))),
            display_name: display_name.or_else(|| {
                Some(format!(
                    "Fingerprint {}",
                    root.rsplit('/').next().unwrap_or(root)
                ))
            }),
            source_files: unpack_source_files(source_files)?,
        };
        record_action(action);
        Ok(NoneType)
    }

    /// Declare a portable deterministic archive action. Each entry is
    /// a dict with `kind`, `path`, optional `source`, and explicit
    /// metadata. The initial `tar` format supports files, directories,
    /// and recursively expanded trees.
    #[allow(clippy::too_many_arguments)]
    fn write_archive<'v>(
        entries: Value<'v>,
        output: &str,
        sha256_output: Option<String>,
        format: Option<String>,
        inputs: Option<Value<'v>>,
        identifier: Option<String>,
        cacheable: Option<bool>,
        uncompressed_sha256_output: Option<String>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        let entries = unpack_archive_entries(entries)?;
        let format = parse_archive_format(format.as_deref())?;
        if uncompressed_sha256_output.is_some() && format != DeclaredArchiveFormat::TarGz {
            anyhow::bail!(
                "`write_archive.uncompressed_sha256_output` requires `format = \"tar.gz\"`"
            );
        }
        let mut inputs = inputs
            .map(|value| unpack_string_list(value, "inputs"))
            .transpose()?
            .unwrap_or_default();
        inputs.extend(entries.iter().filter_map(|entry| entry.source.clone()));
        inputs.sort();
        inputs.dedup();
        let mut outputs = vec![output.to_string()];
        for path in [&sha256_output, &uncompressed_sha256_output]
            .into_iter()
            .flatten()
        {
            outputs.push(path.clone());
        }
        let action = DeclaredAction {
            secrets: crate::analysis::ActionSecrets::default(),
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: unpack_presentation(presentation),
            history: None,
            resources: struo_foundation::ResourceRequest::default(),
            local_state: None,
            operation: Some(DeclaredActionOperation::WriteArchive {
                entries,
                output: output.to_string(),
                sha256_output,
                uncompressed_sha256_output,
                format,
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: inputs.into(),
            outputs,
            stdout: None,
            stderr: None,
            clean_paths: Vec::new(),
            create_dirs: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            sandbox: None,
            network: None,
            timeout_ms: None,
            success_exit_codes: vec![0],
            cacheable: cacheable.unwrap_or(true),
            inherit_parent_env: false,
            depends_on_prior_actions: false,
            intermediate: false,
            private_artifact_outputs: false,
            read_only_outputs: false,
            track_reads: false,
            machine: None,
            untracked_entries: Vec::new(),
            rewritten_inputs: Vec::new(),
            toolchain_identity: None,
            toolchain: None,
            identifier: Some(identifier.unwrap_or_else(|| format!("write_archive:{output}"))),
            display_name: display_name.or_else(|| {
                Some(format!(
                    "Archive {}",
                    output.rsplit('/').next().unwrap_or(output)
                ))
            }),
            source_files: unpack_source_files(source_files)?,
        };
        record_action(action);
        Ok(NoneType)
    }

    /// Download content pinned by `integrity` from the first of `urls` that
    /// serves it. `urls` are `http(s)://` or absolute `file://` mirrors,
    /// tried in order. `integrity` is an SRI string such as `sha512-<base64>`
    /// or a one-entry dict `{"sha256": hex}` (also sha1, sha384, sha512).
    /// `extract` is `None` to keep the file, or an archive format; the NAR
    /// formats do not support `strip_components`. With `"nar"` the integrity
    /// pins the uncompressed archive, which may arrive as xz, zstd, or
    /// uncompressed. `executables` marks files below the destination
    /// executable; without `extract` its one entry names the file inside the
    /// destination, which is then a directory. `authorization_env` names an
    /// environment variable holding the whole Authorization header value, or
    /// `SCHEME NAME` for one that holds only the credential, read only when
    /// the action executes. The cache key covers integrity, extract,
    /// `strip_components`, `executables`, and destination, never the URLs,
    /// the headers, or the credential.
    #[allow(clippy::too_many_arguments)]
    fn download<'v>(
        #[starlark(require = named)] urls: Value<'v>,
        #[starlark(require = named)] destination: &str,
        #[starlark(require = named)] integrity: Value<'v>,
        #[starlark(require = named)] extract: Option<Value<'v>>,
        #[starlark(require = named)] strip_components: Option<i32>,
        #[starlark(require = named)] executables: Option<Value<'v>>,
        #[starlark(require = named)] request_headers: Option<Value<'v>>,
        #[starlark(require = named)] authorization_env: Option<String>,
        #[starlark(require = named)] memory_bytes: Option<i64>,
        #[starlark(require = named)] identifier: Option<String>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        let memory_bytes = network_memory(memory_bytes, "download")?;
        let urls = unpack_string_list(urls, "urls")?;
        let integrity = unpack_integrity(integrity)?;
        let extract = match extract.filter(|value| !value.is_none()) {
            None => None,
            Some(value) => Some(parse_extract_format(value.unpack_str().ok_or_else(
                || anyhow!("download extract must be None, zip, tar, tar.gz, tar.xz, tar.zst, nar.xz, or nar"),
            )?)?),
        };
        let strip_components = u32::try_from(strip_components.unwrap_or(0))
            .map_err(|_| anyhow!("download strip_components must not be negative"))?;
        let executables = executables
            .map(|value| unpack_string_list(value, "executables"))
            .transpose()?
            .unwrap_or_default();
        let request_headers = request_headers
            .map(|value| unpack_string_dict(value, "request_headers"))
            .transpose()?
            .unwrap_or_default();
        record_download(
            DownloadDeclaration {
                urls,
                integrity,
                extract,
                strip_components,
                executables,
                destination,
                request_headers,
                authorization_env,
                identifier,
                cacheable: true,
                memory_bytes,
            },
            presentation,
            display_name,
            source_files,
        )
    }

    fn extract_zip(source: &str, destination: &str) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        validate_zip_paths(source, destination)?;
        record_action(DeclaredAction {
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: None,
            history: None,
            resources: struo_foundation::ResourceRequest::default(),
            local_state: None,
            operation: Some(DeclaredActionOperation::ExtractZip {
                source: source.to_string(),
                destination: destination.to_string(),
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: vec![source.to_string()].into(),
            outputs: vec![destination.to_string()],
            stdout: None,
            stderr: None,
            clean_paths: Vec::new(),
            create_dirs: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            secrets: crate::analysis::ActionSecrets::default(),
            sandbox: None,
            network: None,
            timeout_ms: None,
            success_exit_codes: vec![0],
            cacheable: true,
            inherit_parent_env: false,
            depends_on_prior_actions: false,
            intermediate: false,
            private_artifact_outputs: false,
            read_only_outputs: false,
            track_reads: false,
            machine: None,
            untracked_entries: Vec::new(),
            rewritten_inputs: Vec::new(),
            toolchain_identity: None,
            toolchain: None,
            identifier: Some(format!("extract_zip:{destination}")),
            display_name: Some(format!(
                "Extract {}",
                source.rsplit('/').next().unwrap_or(source)
            )),
            source_files: Vec::new(),
        });
        Ok(NoneType)
    }

    #[allow(clippy::too_many_arguments)]
    fn download_file<'v>(
        url: &str,
        sha256: &str,
        destination: &str,
        authorization_env: Option<String>,
        identifier: Option<String>,
        cacheable: Option<bool>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        if url.trim().is_empty() {
            return Err(anyhow!("download_file url must not be empty"));
        }
        struo_foundation::Integrity::new("sha256", sha256).map_err(|_| {
            anyhow!("download_file sha256 must be exactly 64 hexadecimal characters")
        })?;
        if authorization_env
            .as_deref()
            .is_some_and(|name| name.trim().is_empty())
        {
            return Err(anyhow!("download_file authorization_env must not be empty"));
        }
        record_action(DeclaredAction {
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: unpack_presentation(presentation),
            history: None,
            resources: struo_foundation::ResourceRequest::default(),
            local_state: None,
            operation: Some(DeclaredActionOperation::DownloadFile {
                url: url.to_owned(),
                sha256: sha256.to_owned(),
                destination: destination.to_owned(),
                authorization_env,
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: Vec::new().into(),
            outputs: vec![destination.to_owned()],
            stdout: None,
            stderr: None,
            clean_paths: Vec::new(),
            create_dirs: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            secrets: crate::analysis::ActionSecrets::default(),
            sandbox: None,
            network: None,
            timeout_ms: None,
            success_exit_codes: vec![0],
            cacheable: cacheable.unwrap_or(true),
            inherit_parent_env: false,
            depends_on_prior_actions: false,
            intermediate: false,
            private_artifact_outputs: false,
            read_only_outputs: false,
            track_reads: false,
            machine: None,
            untracked_entries: Vec::new(),
            rewritten_inputs: Vec::new(),
            toolchain_identity: None,
            toolchain: None,
            identifier: Some(identifier.unwrap_or_else(|| format!("download_file:{destination}"))),
            display_name: display_name.or_else(|| {
                Some(format!(
                    "Fetch {}",
                    destination.rsplit('/').next().unwrap_or(destination)
                ))
            }),
            source_files: unpack_source_files(source_files)?,
        });
        Ok(NoneType)
    }

    /// Download a checksum-pinned ZIP archive and expand it into a declared
    /// directory output: `download` with one URL, a sha256, and
    /// `extract = "zip"`.
    #[allow(clippy::too_many_arguments)]
    fn download_and_extract<'v>(
        url: &str,
        sha256: &str,
        destination: &str,
        authorization_env: Option<String>,
        identifier: Option<String>,
        cacheable: Option<bool>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        let integrity = struo_foundation::Integrity::new("sha256", sha256).map_err(|_| {
            anyhow!("download_and_extract sha256 must be exactly 64 hexadecimal characters")
        })?;
        record_download(
            DownloadDeclaration {
                urls: vec![url.to_string()],
                integrity,
                extract: Some(struo_foundation::ExtractFormat::Zip),
                strip_components: 0,
                executables: Vec::new(),
                destination,
                request_headers: BTreeMap::new(),
                authorization_env,
                identifier,
                cacheable: cacheable.unwrap_or(true),
                memory_bytes: 0,
            },
            presentation,
            display_name,
            source_files,
        )
    }
}

struct DownloadDeclaration<'a> {
    urls: Vec<String>,
    integrity: struo_foundation::Integrity,
    extract: Option<struo_foundation::ExtractFormat>,
    strip_components: u32,
    executables: Vec<String>,
    destination: &'a str,
    request_headers: BTreeMap<String, String>,
    authorization_env: Option<String>,
    identifier: Option<String>,
    cacheable: bool,
    memory_bytes: u64,
}

/// The memory a network fetch reserves while it waits, from an optional
/// positive `memory_bytes`. Unset keeps the default action estimate.
/// Only the declared memory reaches the network action; leaving it undeclared
/// keeps the stored declaration unchanged.
pub(super) fn network_resources(memory_bytes: u64) -> struo_foundation::ResourceRequest {
    if memory_bytes == 0 {
        struo_foundation::ResourceRequest::default()
    } else {
        struo_foundation::ResourceRequest::network(memory_bytes)
    }
}

pub(super) fn network_memory(memory_bytes: Option<i64>, primitive: &str) -> anyhow::Result<u64> {
    match memory_bytes.map(u64::try_from) {
        None => Ok(0),
        Some(Ok(bytes)) if bytes > 0 => Ok(bytes),
        Some(_) => Err(anyhow!("{primitive} memory_bytes must be positive")),
    }
}

fn record_download(
    declaration: DownloadDeclaration<'_>,
    presentation: Option<Value<'_>>,
    display_name: Option<String>,
    source_files: Option<Value<'_>>,
) -> anyhow::Result<NoneType> {
    let DownloadDeclaration {
        urls,
        integrity,
        extract,
        strip_components,
        executables,
        destination,
        request_headers,
        authorization_env,
        identifier,
        cacheable,
        memory_bytes,
    } = declaration;
    struo_foundation::validate_download_executables(extract, &executables)
        .map_err(|error| anyhow!(error))?;
    if urls.is_empty() || urls.iter().any(|url| url.trim().is_empty()) {
        return Err(anyhow!(
            "download urls must be a non-empty list of non-empty URLs"
        ));
    }
    if extract.is_none() && strip_components > 0 {
        return Err(anyhow!(
            "download strip_components needs an archive to extract"
        ));
    }
    if authorization_env
        .as_deref()
        .is_some_and(|name| name.trim().is_empty())
    {
        return Err(anyhow!("download authorization_env must not be empty"));
    }
    let action = DeclaredAction {
        secrets: crate::analysis::ActionSecrets::default(),
        input_discovery: None,
        ready_outputs: Vec::new(),
        presentation: unpack_presentation(presentation),
        history: None,
        resources: network_resources(memory_bytes),
        local_state: None,
        operation: Some(DeclaredActionOperation::Download {
            urls,
            integrity,
            extract,
            strip_components,
            executables,
            destination: destination.to_string(),
            request_headers,
            authorization_env,
        }),
        argv: Vec::new().into(),
        arg_files: Vec::new(),
        inputs: Vec::new().into(),
        outputs: vec![destination.to_string()],
        stdout: None,
        stderr: None,
        clean_paths: Vec::new(),
        create_dirs: Vec::new(),
        cwd: None,
        env: BTreeMap::new(),
        sandbox: None,
        network: None,
        timeout_ms: None,
        success_exit_codes: vec![0],
        cacheable,
        inherit_parent_env: false,
        depends_on_prior_actions: false,
        intermediate: false,
        private_artifact_outputs: false,
        read_only_outputs: false,
        track_reads: false,
        machine: None,
        untracked_entries: Vec::new(),
        rewritten_inputs: Vec::new(),
        toolchain_identity: None,
        toolchain: None,
        identifier: Some(identifier.unwrap_or_else(|| format!("download:{destination}"))),
        display_name: display_name.or_else(|| {
            Some(format!(
                "Fetch {}",
                destination.rsplit('/').next().unwrap_or(destination)
            ))
        }),
        source_files: unpack_source_files(source_files)?,
    };
    record_action(action);
    Ok(NoneType)
}

pub(super) fn unpack_integrity(value: Value<'_>) -> anyhow::Result<struo_foundation::Integrity> {
    if let Some(sri) = value.unpack_str() {
        return struo_foundation::Integrity::from_sri(sri)
            .map_err(|error| anyhow!("download {error}"));
    }
    let entries = unpack_string_dict(value, "integrity")?;
    let mut entries = entries.into_iter();
    match (entries.next(), entries.next()) {
        (Some((algorithm, hex)), None) => struo_foundation::Integrity::new(&algorithm, &hex)
            .map_err(|error| anyhow!("download {error}")),
        _ => Err(anyhow!(
            "download integrity must be an SRI string or a one-entry dict such as {{\"sha256\": hex}}"
        )),
    }
}

pub(super) fn parse_extract_format(value: &str) -> anyhow::Result<struo_foundation::ExtractFormat> {
    match value {
        "zip" => Ok(struo_foundation::ExtractFormat::Zip),
        "tar" => Ok(struo_foundation::ExtractFormat::Tar),
        "tar.gz" => Ok(struo_foundation::ExtractFormat::TarGz),
        "tar.xz" => Ok(struo_foundation::ExtractFormat::TarXz),
        "tar.zst" => Ok(struo_foundation::ExtractFormat::TarZst),
        "nar.xz" => Ok(struo_foundation::ExtractFormat::NarXz),
        "nar" => Ok(struo_foundation::ExtractFormat::Nar),
        other => Err(anyhow!(
            "archive format must be zip, tar, tar.gz, tar.xz, tar.zst, nar.xz, or nar, got `{other}`"
        )),
    }
}
