//! Complete read records for confined commands that ask for them.
//!
//! A caller wraps work in [`track_reads`]. Every original-path read-only
//! command that runs inside it executes under the ptrace helper, and the paths
//! it read, probed, listed, or executed become the scope's record, including
//! the ones it looked for and did not find. A command that could not be traced
//! completely, such as on a host without the Linux tracer or one that
//! connected a socket another process could read through, leaves the scope
//! without a record, so a caller never takes a partial answer for a complete
//! one.
//!
//! The record leaves out the command's private scratch and the trace's own
//! files, and the kernel's runtime views under `/proc`, `/sys`, and `/dev`,
//! which describe the running process rather than inputs. Time and randomness
//! are not reads and are not recorded either.

use std::collections::BTreeSet;
use std::future::Future;
use std::io::BufRead as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::{Event, Op};

/// One path a tracked command touched, and whether the call succeeded.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TrackedAccess {
    pub kind: Op,
    pub path: PathBuf,
    pub ok: bool,
}

enum State {
    Empty,
    Recorded(BTreeSet<TrackedAccess>),
    Incomplete,
}

tokio::task_local! {
    static SCOPE: Arc<Mutex<State>>;
}

/// Run `future`, tracing every read-only command it starts. The record is
/// `None` unless at least one command ran and every one was traced
/// completely.
pub async fn track_reads<F: Future>(future: F) -> (F::Output, Option<Vec<TrackedAccess>>) {
    let state = Arc::new(Mutex::new(State::Empty));
    let output = SCOPE.scope(Arc::clone(&state), future).await;
    let state = std::mem::replace(
        &mut *state.lock().expect("tracked reads lock"),
        State::Incomplete,
    );
    let record = match state {
        State::Recorded(accesses) => Some(accesses.into_iter().collect()),
        State::Empty | State::Incomplete => None,
    };
    (output, record)
}

/// Whether the command about to start runs inside a [`track_reads`] scope.
pub(crate) fn requested() -> bool {
    SCOPE.try_with(|_| ()).is_ok()
}

/// Whether this host can trace a confined command completely.
pub(crate) const fn supported() -> bool {
    cfg!(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64"),
        not(test)
    ))
}

/// Add one command's record to the scope, or mark the scope incomplete when
/// the command could not be traced.
pub(crate) fn finish(record: Option<Vec<TrackedAccess>>) {
    let _ = SCOPE.try_with(|state| {
        let mut state = state.lock().expect("tracked reads lock");
        match (&mut *state, record) {
            (State::Incomplete, _) => {}
            (_, None) => *state = State::Incomplete,
            (State::Empty, Some(record)) => *state = State::Recorded(record.into_iter().collect()),
            (State::Recorded(accesses), Some(record)) => accesses.extend(record),
        }
    });
}

/// A trace for a confined command about to start, when the current scope
/// tracks reads. On a host that cannot trace, the scope loses its record.
pub fn start(scratch: &Path) -> std::io::Result<Option<TraceDir>> {
    if !requested() {
        return Ok(None);
    }
    if !supported() {
        finish(None);
        return Ok(None);
    }
    TraceDir::create(scratch).map(Some)
}

/// Add a finished command's trace to the scope.
pub fn complete(trace: Option<TraceDir>, scratch: &Path) {
    if let Some(mut trace) = trace {
        trace.recorded = true;
        finish(trace.record(scratch));
    }
}

/// A private directory for one traced command: its trace spec and event log.
/// It sits outside the command's scratch, where the confined command can
/// write, so the command cannot add to or rewrite its own record.
pub struct TraceDir {
    dir: tempfile::TempDir,
    recorded: bool,
}

/// A command that failed to start or was stopped before its trace was read
/// leaves the scope without a record.
impl Drop for TraceDir {
    fn drop(&mut self) {
        if !self.recorded {
            finish(None);
        }
    }
}

impl TraceDir {
    pub(crate) fn create(scratch: &Path) -> std::io::Result<Self> {
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let dir = builder.prefix("struo-trace").tempdir()?;
        let path = dir.path().canonicalize()?;
        if path.starts_with(scratch) || scratch.starts_with(&path) {
            return Err(std::io::Error::other(
                "the trace directory must be separate from the command's scratch",
            ));
        }
        let spec = super::Spec {
            log: path.join("events.jsonl"),
            execroot: scratch.to_path_buf(),
            workspace: scratch.to_path_buf(),
            readable: Vec::new(),
            deny_network: false,
        };
        std::fs::write(path.join("spec.json"), serde_json::to_vec(&spec)?)?;
        Ok(Self {
            dir,
            recorded: false,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }

    pub(crate) fn spec(&self) -> PathBuf {
        self.dir.path().join("spec.json")
    }

    /// The accesses the command made, or `None` when the log does not show
    /// a complete trace.
    pub(crate) fn record(&self, scratch: &Path) -> Option<Vec<TrackedAccess>> {
        let ignored = [
            scratch.to_path_buf(),
            self.dir.path().to_path_buf(),
            self.dir.path().canonicalize().ok()?,
        ];
        read_record(&self.dir.path().join("events.jsonl"), &ignored)
    }
}

fn read_record(log: &Path, ignored: &[PathBuf]) -> Option<Vec<TrackedAccess>> {
    let file = std::fs::File::open(log).ok()?;
    let mut started = false;
    let mut accesses = BTreeSet::new();
    for line in std::io::BufReader::new(file).lines() {
        let event = serde_json::from_str::<Event>(&line.ok()?).ok()?;
        match event {
            Event::Started { .. } => started = true,
            Event::Unavailable { .. } | Event::Socket { .. } => return None,
            Event::Access { op, path, ok } => {
                if !path.is_absolute() {
                    return None;
                }
                // Paths keep `..` as spelled, so a path is private only when
                // it stays under the root both as spelled and as collapsed.
                let collapsed = super::normalize(&path);
                let under = |root: &Path| path.starts_with(root) && collapsed.starts_with(root);
                if ignored.iter().any(|root| under(root))
                    || RUNTIME.iter().any(|root| under(Path::new(root)))
                {
                    continue;
                }
                accesses.insert(TrackedAccess { kind: op, path, ok });
            }
        }
    }
    started.then(|| accesses.into_iter().collect())
}

/// Kernel views of the running process and the sandbox's private mounts.
const RUNTIME: [&str; 4] = ["/proc", "/sys", "/dev", "/run"];

#[cfg(test)]
mod tests {
    use super::*;

    fn log(lines: &[&str]) -> tempfile::NamedTempFile {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), lines.join("\n")).unwrap();
        file
    }

    #[test]
    fn a_record_keeps_misses_and_drops_private_and_runtime_paths() {
        let file = log(&[
            r#"{"kind":"started","backend":"ptrace","execroot":"/s"}"#,
            r#"{"kind":"access","op":"read","path":"/w/mix.exs","ok":true}"#,
            r#"{"kind":"access","op":"probe","path":"/etc/flag","ok":false}"#,
            r#"{"kind":"access","op":"read","path":"/s/invocation.json","ok":true}"#,
            r#"{"kind":"access","op":"read","path":"/proc/self/maps","ok":true}"#,
            r#"{"kind":"access","op":"exec","path":"/run/struo-read-only-helper","ok":true}"#,
            r#"{"kind":"access","op":"read","path":"/proc/../etc/passwd","ok":true}"#,
        ]);
        let record = read_record(file.path(), &[PathBuf::from("/s")]).unwrap();
        assert_eq!(
            record,
            vec![
                TrackedAccess {
                    kind: Op::Read,
                    path: "/proc/../etc/passwd".into(),
                    ok: true
                },
                TrackedAccess {
                    kind: Op::Read,
                    path: "/w/mix.exs".into(),
                    ok: true
                },
                TrackedAccess {
                    kind: Op::Probe,
                    path: "/etc/flag".into(),
                    ok: false
                },
            ]
        );
    }

    #[test]
    fn an_untraced_or_socket_connected_command_has_no_record() {
        let access = r#"{"kind":"access","op":"read","path":"/w/mix.exs","ok":true}"#;
        for lines in [
            vec![access],
            vec![
                r#"{"kind":"started","backend":"ptrace","execroot":"/s"}"#,
                r#"{"kind":"socket","address":"unix:/tmp/agent"}"#,
                access,
            ],
            vec![
                r#"{"kind":"started","backend":"ptrace","execroot":"/s"}"#,
                r#"{"kind":"unavailable","reason":"ptrace denied"}"#,
            ],
        ] {
            let file = log(&lines);
            assert_eq!(read_record(file.path(), &[]), None, "{lines:?}");
        }
    }
}
