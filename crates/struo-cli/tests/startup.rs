use std::path::Path;
use std::process::{Command, Output};

fn invoke(root: &Path, arguments: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
    command.env_clear();
    for name in ["PATH", "SystemRoot"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
        .args(arguments)
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("LOCALAPPDATA", root)
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .output()
        .unwrap()
}

fn logs(root: &Path) -> Vec<serde_json::Value> {
    [
        root.join("Library/Logs/Struo"),
        root.join("state/struo/logs"),
        root.join("Struo/Logs"),
    ]
    .into_iter()
    .filter(|directory| directory.is_dir())
    .flat_map(|directory| std::fs::read_dir(directory).unwrap().map(Result::unwrap))
    .filter(|entry| {
        entry.file_type().unwrap().is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "log")
    })
    .flat_map(|entry| {
        std::fs::read_to_string(entry.path())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect::<Vec<_>>()
    })
    .collect()
}

fn assert_event_target(records: &[serde_json::Value], message: &str) {
    let event = records
        .iter()
        .find(|record| record["fields"]["message"] == message)
        .unwrap_or_else(|| panic!("missing {message} event in {records:?}"));
    assert_eq!(event["target"], "struo");
    assert!(event["fields"]["session_id"].is_string());
}

#[test]
fn early_parse_paths_preserve_exit_codes_and_log_targets() {
    for (arguments, exit_code) in [
        (vec!["--help"], 0),
        (vec!["cache", "--help"], 0),
        (vec!["--version"], 0),
        (vec![], 2),
        (vec!["cache"], 2),
        (vec!["--not-a-struo-option"], 2),
    ] {
        let root = tempfile::tempdir().unwrap();
        let output = invoke(root.path(), &arguments);
        assert_eq!(output.status.code(), Some(exit_code), "{arguments:?}");
        let records = logs(root.path());
        assert_event_target(&records, "argument parsing stopped");
        assert!(!String::from_utf8_lossy(&output.stderr).contains("argument parsing stopped"));
    }
}

#[test]
fn successful_dispatch_preserves_session_log_targets() {
    let root = tempfile::tempdir().unwrap();
    let output = invoke(root.path(), &["--list"]);
    assert!(output.status.success());
    assert!(!output.stdout.is_empty());
    let records = logs(root.path());
    assert_event_target(&records, "session started");
    assert_event_target(&records, "session finished");
}

#[test]
fn failed_dispatch_preserves_structured_errors_and_session_log_targets() {
    let root = tempfile::tempdir().unwrap();
    let missing = root.path().join("missing-executable");
    let output = invoke(
        root.path(),
        &["--format", "json", "exec", "--", missing.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("struo.error.v1"));
    assert!(stderr.contains(missing.to_str().unwrap()));
    let records = logs(root.path());
    assert_event_target(&records, "session started");
    assert_event_target(&records, "session failed");
}

#[test]
fn schema_queries_survive_restarts_source_edits_and_corrupt_cache_entries() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        r#"modules(
    paths = ["module.star"],
)
"#,
    )
    .unwrap();
    let module = root.path().join("module.star");
    std::fs::write(&module, "fixture = target_kind(docs = \"First\")\n").unwrap();
    let query = || {
        let output = invoke(
            root.path(),
            &["query", "schema", "fixture", "--format", "json"],
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let first = query();
    assert_eq!(first["docs"], "First");
    let cache = root.path().join("cache/struo/schemas");
    assert!(std::fs::read_dir(&cache).unwrap().next().is_some());
    assert_eq!(query(), first);
    for entry in std::fs::read_dir(&cache).unwrap() {
        std::fs::write(entry.unwrap().path(), "{truncated").unwrap();
    }
    assert_eq!(query(), first);
    std::fs::write(&module, "fixture = target_kind(docs = \"Second\")\n").unwrap();
    let second = query();
    assert_eq!(second["docs"], "Second");
    assert_eq!(query(), second);
    std::fs::write(&module, "fixture = target_kind(").unwrap();
    let invalid = invoke(
        root.path(),
        &["query", "schema", "fixture", "--format", "json"],
    );
    assert!(!invalid.status.success());
}

/// A size limit stands in for a disk without room for the copy that the file
/// watcher runs from.
#[cfg(unix)]
#[test]
fn a_helper_copy_that_does_not_fit_is_not_left_on_the_disk() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().join("runtime");
    std::fs::create_dir(&runtime).unwrap();
    std::fs::write(
        root.path().join("kinds.star"),
        r#"
def _impl(ctx):
    write_path(declare_output("value"), "built")
    return {}

written = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        "load(\"kinds.star\", \"written\")\nmodules(paths = [\"kinds.star\"])\nwritten(name = \"app\")\n",
    )
    .unwrap();
    let copies = |limit: &str| {
        let output = Command::new("/bin/sh")
            .args([
                "-c",
                "trap '' XFSZ; ulimit -f \"$1\"; exec \"$2\" build app",
                "sh",
            ])
            .args([limit, env!("CARGO_BIN_EXE_struo")])
            .current_dir(root.path())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", root.path())
            .env("XDG_RUNTIME_DIR", &runtime)
            // A socket path that is too long moves the copy here.
            .env("TMPDIR", &runtime)
            .env("STRUO_CHANGE_TRACKER", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut found = Vec::new();
        let mut directories = vec![runtime.clone()];
        while let Some(directory) = directories.pop() {
            for entry in std::fs::read_dir(directory).unwrap().map(Result::unwrap) {
                if entry.file_type().unwrap().is_dir() {
                    directories.push(entry.path());
                } else if entry.metadata().unwrap().len() > 1024 * 1024 {
                    found.push(entry.file_name());
                }
            }
        }
        found
    };
    assert_eq!(copies("20000"), Vec::<std::ffi::OsString>::new());
    // Otherwise the assertion above would hold without a watcher too.
    if cfg!(target_os = "linux") {
        assert_eq!(copies("unlimited").len(), 1);
    }
}
