//! Which commands run on the configured orchestrator, and with which arguments.

use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result};
use struo_core::Xdg;

use super::{OrchestratedArgs, ORCHESTRATED};
use crate::cli::{Cmd, ColorChoice, Output};

/// The caller's commit and branch, for the live report. The copy on the
/// orchestrator has the files but no Git history.
pub(crate) const REVISION: &str = "STRUO_ORCHESTRATED_REVISION";
pub(crate) const BRANCH: &str = "STRUO_ORCHESTRATED_BRANCH";

/// Whether `command` is a remote build or test that the workspace wants run
/// from its orchestrator.
pub(crate) fn wanted(workspace: &Path, command: &Cmd, output: Output) -> bool {
    let (compute, needs_this_computer) = match command {
        Cmd::Build {
            remote: true,
            no_orchestrator: false,
            compute,
            ..
        } => (compute, false),
        Cmd::Test {
            remote: true,
            no_orchestrator: false,
            compute,
            plan,
            shard_plan,
            coverage_report,
            coverage_selection,
            ..
        } => (
            compute,
            // These read Git history, CI variables, or files outside the worktree.
            plan.is_some() || shard_plan.is_some() || *coverage_report || *coverage_selection,
        ),
        _ => return false,
    };
    if std::env::var_os(ORCHESTRATED).is_some() {
        return false;
    }
    // A manifest that does not load is reported by the command itself.
    let Ok(config) = struo_frontend::load_infrastructure_config(workspace) else {
        return false;
    };
    let Some(orchestrator) = &config.orchestrator else {
        return false;
    };
    // The orchestrator can sign in only to its own provider.
    if compute
        .as_ref()
        .is_some_and(|name| *name != orchestrator.name)
    {
        return false;
    }
    if needs_this_computer {
        output.note("running from this computer, which these test options need");
        return false;
    }
    true
}

/// Run this invocation on the orchestrator and bring its outputs back.
pub(crate) async fn forward(
    directory: &Path,
    workspace: &Path,
    xdg: &Xdg,
    command: &Cmd,
    output: Output,
) -> Result<ExitCode> {
    let within = std::fs::canonicalize(directory)?
        .strip_prefix(std::fs::canonicalize(workspace)?)
        .context("the current directory is outside the workspace")?
        .to_str()
        .context("the current directory is not UTF-8")?
        .to_owned();
    let (Cmd::Build { config, .. } | Cmd::Test { config, .. }) = command else {
        anyhow::bail!("only builds and tests are forwarded");
    };
    // The platform defaults to the computer Struo runs on, which must stay
    // this one.
    let platform = {
        let resolved = crate::commands::graph::resolve_invocation_configuration(workspace, config)?;
        [
            format!("os={}", resolved.configuration.os),
            format!("arch={}", resolved.configuration.arch),
        ]
    };
    let color = output.color == ColorChoice::Auto && console::colors_enabled();
    let mut env = Vec::new();
    for (name, args) in [
        (REVISION, ["rev-parse", "--verify", "HEAD"].as_slice()),
        (
            BRANCH,
            ["symbolic-ref", "--quiet", "--short", "HEAD"].as_slice(),
        ),
    ] {
        let git = tokio::process::Command::new("git")
            .args(args)
            .current_dir(workspace)
            .stdin(std::process::Stdio::null())
            .output()
            .await;
        if let Ok(git) = git {
            if git.status.success() {
                let value = String::from_utf8_lossy(&git.stdout).trim().to_owned();
                env.push((name.to_owned(), value));
            }
        }
    }
    let args = OrchestratedArgs {
        argv: arguments(std::env::args_os().skip(1), &within, color, &platform)?,
        env,
        send: Vec::new(),
        copy_back: Vec::new(),
        outputs: true,
        delete: false,
    };
    let orchestrators = super::provider(workspace, xdg)?;
    super::run(workspace, xdg, &*orchestrators, args, output).await
}

/// The caller's own arguments, with its directory replaced by the same place
/// in the copy, and with the `platform` it builds for spelled out.
fn arguments(
    given: impl Iterator<Item = OsString>,
    within: &str,
    color: bool,
    platform: &[String],
) -> Result<Vec<String>> {
    let mut argv = vec!["struo".to_owned()];
    if !within.is_empty() {
        argv.extend(["-C".to_owned(), within.to_owned()]);
    }
    if color {
        argv.extend(["--color".to_owned(), "always".to_owned()]);
    }
    let mut given = given;
    while let Some(argument) = given.next() {
        let argument = argument
            .into_string()
            .ok()
            .context("an argument is not UTF-8")?;
        if argument == "-C" || argument == "--directory" {
            given.next();
        } else if !argument.starts_with("-C") && !argument.starts_with("--directory=") {
            argv.push(argument);
        }
    }
    let options_end = argv
        .iter()
        .position(|argument| argument == "--")
        .unwrap_or(argv.len());
    let platform = platform
        .iter()
        .flat_map(|value| ["--config".to_owned(), value.clone()])
        .collect::<Vec<_>>();
    argv.splice(options_end..options_end, platform);
    Ok(argv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_directory_is_replaced_and_everything_else_is_kept() {
        for directory in [
            vec!["-C", "/home/me/app/ios"],
            vec!["-C/home/me/app/ios"],
            vec!["--directory", "/home/me/app/ios"],
            vec!["--directory=/home/me/app/ios"],
        ] {
            let mut given = directory;
            given.extend(["build", "--remote", "--config", "os=linux", "./App"]);
            assert_eq!(
                arguments(given.into_iter().map(OsString::from), "ios", true, &[]).unwrap(),
                [
                    "struo", "-C", "ios", "--color", "always", "build", "--remote", "--config",
                    "os=linux", "./App"
                ]
            );
        }
    }

    #[test]
    fn the_platform_is_an_option_and_never_an_operand() {
        let platform = ["os=macos".to_owned(), "arch=aarch64".to_owned()];
        let pinned = ["--config", "os=macos", "--config", "arch=aarch64"];
        let given = ["test", "--remote", "./App"]
            .into_iter()
            .map(OsString::from);
        assert_eq!(
            arguments(given, "", false, &platform).unwrap(),
            [&["struo", "test", "--remote", "./App"], &pinned[..]].concat()
        );
        let given = ["build", "--remote", "--", "./App"]
            .into_iter()
            .map(OsString::from);
        assert_eq!(
            arguments(given, "", false, &platform).unwrap(),
            [
                &["struo", "build", "--remote"],
                &pinned[..],
                &["--", "./App"]
            ]
            .concat()
        );
    }
}
