use std::ffi::OsStr;
use std::process::ExitCode;

use tracing::Instrument;
use usage_rs::Error;

use crate::cli::{self, Cli};
use crate::{dispatch, errors, logging, sound};

pub(crate) fn run() -> ExitCode {
    let process_args = std::env::args_os().collect::<Vec<_>>();
    if process_args
        .get(1)
        .is_some_and(|verb| verb == struo_core::ACCESS_TRACE_VERB)
    {
        return ExitCode::from(struo_core::run_access_trace_helper(&process_args[2..]));
    }
    let argv = process_args
        .iter()
        .map(std::ffi::OsString::as_os_str)
        .collect::<Vec<_>>();
    let cli = match Cli::try_parse_from(&argv) {
        Ok(cli) => cli,
        Err(error) => return handle_parse_error(&argv, &error),
    };
    if let Some(path) = cli.incomplete_command_help_path() {
        return handle_incomplete_command(path);
    }
    if !cli.list
        && matches!(
            cli.command,
            Some(cli::Cmd::Runtime {
                cmd: Some(cli::RuntimeCmd::Worker {
                    private_proc_mounts: true,
                    ..
                })
            })
        )
    {
        #[cfg(target_os = "linux")]
        let result = crate::commands::runtime::worker::mounts::prepare();
        #[cfg(not(target_os = "linux"))]
        let result: anyhow::Result<()> =
            Err(anyhow::anyhow!("private worker mounts require Linux"));
        if let Err(error) = result {
            errors::write_dispatch_error(cli.format, cli.verbose, &error);
            return ExitCode::from(2);
        }
    }
    #[cfg(unix)]
    // Detached helpers must not hold the launching command's pipes open, or a
    // caller waiting for their end of file waits for the helper too.
    if matches!(
        cli.command,
        Some(cli::Cmd::ChangeTracker | cli::Cmd::CacheRetention | cli::Cmd::WarmUp)
    ) && !cli.list
    {
        if let Err(error) = crate::commands::change_tracker::close_inherited_descriptors() {
            errors::write_dispatch_error(cli.format, cli.verbose, &error.into());
            return ExitCode::from(2);
        }
    }
    // Threads and commands inherit it, so it goes before the first of either.
    #[cfg(unix)]
    if matches!(cli.command, Some(cli::Cmd::WarmUp)) && !cli.list {
        dispatch::warm_up::yield_to_everything();
    }
    #[cfg(target_os = "linux")]
    prime_fd_table();
    let cpus = std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get);
    let max_blocking = cpus.saturating_mul(2).clamp(16, 48);
    tokio::runtime::Builder::new_multi_thread()
        .max_blocking_threads(max_blocking)
        .thread_keep_alive(std::time::Duration::from_secs(2))
        .enable_all()
        .build()
        .expect("creating CLI runtime")
        .block_on(run_cli(cli))
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn prime_fd_table() {
    use std::os::fd::{FromRawFd, OwnedFd};

    // Each doubling of a shared table can wait for an RCU grace period.
    // Grow it once before Tokio starts, falling back on low descriptor limits.
    for minimum in [512, 256, 128, 64] {
        // SAFETY: fcntl checks stderr and returns a new owned descriptor on success.
        let fd = unsafe { libc::fcntl(libc::STDERR_FILENO, libc::F_DUPFD_CLOEXEC, minimum) };
        if fd >= 0 {
            // SAFETY: only this process owns the duplicate. Closing it keeps the capacity.
            drop(unsafe { OwnedFd::from_raw_fd(fd) });
            break;
        }
    }
}

async fn run_cli(cli: Cli) -> ExitCode {
    let command = cli.surface_path().join(" ");
    let format = cli.format;
    let verbose = cli.verbose;
    crate::terminal::install_panic_hook();
    sound::init(cli.sound);
    let logging = logging::init(cli.verbose);
    let session_id = logging.session_id();
    let log_path = log_path(&logging);
    let session = tracing::info_span!(target: "struo", "struo_session", session_id = %session_id);
    tracing::info!(
        target: "struo",
        session_id = %session_id,
        command = if command.is_empty() {
            "help"
        } else {
            command.as_str()
        },
        log_path,
        "session started"
    );

    let status = if !cli.list
        && matches!(
            cli.command.as_ref(),
            Some(
                cli::Cmd::Build { .. }
                    | cli::Cmd::Test { .. }
                    | cli::Cmd::Lint { .. }
                    | cli::Cmd::Run { .. }
            )
        ) {
        Some(crate::terminal::StatusGuard::start(
            crate::terminal::Policy::new(
                cli::Output::new(cli.format, cli.quiet)
                    .with_terminal_controls(cli.terminal_controls),
            ),
            &format!("struo {command}"),
        ))
    } else {
        None
    };
    let outcome = Box::pin(dispatch::dispatch(cli).instrument(session)).await;
    // The cache hangs off a process-wide map that nothing drops, so the run
    // has to hand back what it learned before it ends.
    struo_frontend::flush_host_tree_digest_caches();
    let code = match outcome {
        Ok(code) => {
            tracing::info!(target: "struo", session_id = %session_id, exit_code = ?code, "session finished");
            code
        }
        Err(e) => {
            tracing::error!(name: logging::SESSION_FAILED, target: "struo", session_id = %session_id, error = %e, "session failed");
            sound::emit(sound::Event::Failed);
            errors::write_dispatch_error(format, verbose, &e);
            ExitCode::from(2)
        }
    };
    if let Some(status) = status {
        status.finish(code == ExitCode::SUCCESS);
    }
    // Give the last queued note time to reach the speakers before the process
    // ends. No-op when --sound is off.
    sound::wait_for_tail();
    code
}

fn handle_parse_error(argv: &[&OsStr], error: &Error<'static, '_>) -> ExitCode {
    let logging = logging::init(0);
    let log_path = log_path(&logging);
    let code = match error {
        Error::Help { cmd, long } => {
            if let Some(body) = Cli::render_help(cmd, *long) {
                print!("{body}");
            }
            ExitCode::SUCCESS
        }
        Error::HelpAll { cmd } => {
            if let Some(body) = usage_rs::help::render_all(Cli::spec(), cmd) {
                print!("{body}");
            }
            ExitCode::SUCCESS
        }
        Error::Version { .. } => {
            println!("struo {}", cli::CLI_VERSION);
            ExitCode::SUCCESS
        }
        Error::MissingArgsHelp { cmd } => {
            if let Some(body) = Cli::render_help(cmd, false) {
                eprint!("{body}");
            }
            ExitCode::from(2)
        }
        _ => {
            eprint!("{}", Cli::render_failure(argv, error));
            ExitCode::from(2)
        }
    };
    tracing::info!(
        target: "struo",
        session_id = %logging.session_id(),
        log_path,
        exit_code = ?code,
        "argument parsing stopped"
    );
    code
}

fn handle_incomplete_command(path: &[&str]) -> ExitCode {
    let command = path.iter().try_fold(Cli::spec().root, |command, segment| {
        command
            .subcommands
            .iter()
            .copied()
            .find(|subcommand| subcommand.cmd.name == *segment)
    });
    let logging = logging::init(0);
    let log_path = log_path(&logging);
    let code = ExitCode::from(2);
    if let Some(command) = command {
        if let Some(body) = Cli::render_help(command.cmd, false) {
            eprint!("{body}");
        }
    }
    tracing::info!(
        target: "struo",
        session_id = %logging.session_id(),
        log_path,
        exit_code = ?code,
        "argument parsing stopped"
    );
    code
}

fn log_path(logging: &logging::Logging) -> String {
    logging.log_path().map_or_else(
        || "unavailable".to_string(),
        |path| path.display().to_string(),
    )
}
