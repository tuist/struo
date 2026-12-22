//! Runs the commands forge and tracker modules declare: an action's
//! `observe` and `apply`, and an observed condition. They run on the loop
//! machine, from the definition's checkout, with only their declared
//! secrets added to the environment.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{bail, Result};
use serde_json::Value;
use struo_core::{Attribution, Redactor};
use struo_frontend::loops::Command as ModuleCommand;
use tokio::io::AsyncReadExt;

use super::secrets::Secrets;
use super::state::AccessRecord;
use super::template::Values;

const OUTPUT_LIMIT: u64 = 1024 * 1024;

pub(super) struct CommandOutcome {
    pub(super) success: bool,
    /// Standard output parsed as JSON, when it is JSON.
    pub(super) json: Option<Value>,
    /// The end of standard error, with secrets redacted.
    pub(super) stderr: String,
    /// Why the command could not tell anything, such as a timeout. The
    /// caller treats this as unknown, never as a "no".
    pub(super) error: Option<String>,
    /// The secrets it read, kept even when it failed.
    pub(super) access: Vec<AccessRecord>,
}

impl CommandOutcome {
    fn failed(error: String, access: Vec<AccessRecord>) -> Self {
        Self {
            success: false,
            json: None,
            stderr: String::new(),
            error: Some(error),
            access,
        }
    }
}

pub(super) async fn run(
    command: &ModuleCommand,
    values: &Values<'_>,
    secrets: &Secrets,
    attribution: &Attribution,
    cwd: &Path,
) -> Result<CommandOutcome> {
    let argv = command
        .argv
        .iter()
        .map(|arg| values.substitute_with(arg, &command.literals))
        .collect::<Result<Vec<_>>>()?;
    let Some((program, rest)) = argv.split_first() else {
        bail!("a module command has an empty argv");
    };
    let mut access = Vec::new();
    let mut redactor = Redactor::default();
    let mut process = tokio::process::Command::new(program);
    process
        .args(rest)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (variable, spec) in &command.secrets {
        let (value, record) = secrets.resolve(spec, attribution).await?;
        redactor.add(&spec.name, &value);
        process.env(variable, value.expose());
        access.push(record);
    }
    tracing::info!(
        program = %program,
        run = %attribution.run_id,
        step = %attribution.step,
        "running a loop module command"
    );
    let mut child = match process.spawn() {
        Ok(child) => child,
        Err(error) => {
            return Ok(CommandOutcome::failed(
                format!("starting `{program}` failed, is it installed on this machine? {error}"),
                access,
            ))
        }
    };
    let (Some(mut stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Ok(CommandOutcome::failed(
            format!("`{program}` has no output pipes"),
            access,
        ));
    };
    let collect = async {
        let (read_out, read_err) = tokio::join!(read_capped(&mut stdout), read_capped(&mut stderr));
        let (out, extra) = read_out?;
        let (err, _) = read_err?;
        let status = child.wait().await?;
        anyhow::Ok((status, out, err, extra))
    };
    let (status, out, err, extra) =
        match tokio::time::timeout(Duration::from_secs(command.timeout_seconds), collect).await {
            Ok(Ok(result)) => result,
            Ok(Err(error)) => {
                return Ok(CommandOutcome::failed(
                    format!("`{program}` failed: {error:#}"),
                    access,
                ))
            }
            Err(_) => {
                return Ok(CommandOutcome::failed(
                    format!(
                        "`{program}` did not finish within {} seconds",
                        command.timeout_seconds
                    ),
                    access,
                ))
            }
        };
    if extra > 0 {
        return Ok(CommandOutcome::failed(
            format!("`{program}` wrote more than {OUTPUT_LIMIT} bytes to standard output"),
            access,
        ));
    }
    // Output is stored with the run and handed to agents, so no secret
    // value survives in it.
    let text = String::from_utf8_lossy(&out);
    let json = serde_json::from_str::<Value>(redactor.redact(text.trim()).trim()).ok();
    let err = String::from_utf8_lossy(&err);
    let tail = tail(&err, 4096);
    Ok(CommandOutcome {
        success: status.success(),
        json,
        stderr: redactor.redact(tail).into_owned(),
        error: None,
        access,
    })
}

/// Reads up to the limit, then drains and counts the rest so the command
/// never blocks on a full pipe. Bytes past the limit mean JSON output was
/// cut, so the caller fails the command.
async fn read_capped(
    reader: &mut (impl tokio::io::AsyncRead + Unpin),
) -> std::io::Result<(Vec<u8>, u64)> {
    let mut bytes = Vec::new();
    (&mut *reader)
        .take(OUTPUT_LIMIT)
        .read_to_end(&mut bytes)
        .await?;
    let extra = tokio::io::copy(reader, &mut tokio::io::sink()).await?;
    Ok((bytes, extra))
}

fn tail(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut start = text.len() - limit;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}
