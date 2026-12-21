#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::path::Path;
use std::process::{Command, Output};

#[allow(dead_code)]
#[path = "support/tuist_execution.rs"]
mod remote_cache;

const TOKEN: &str = "reg-tok-8d1f6a2c93";

fn build(root: &Path, home: &Path, target: &str) -> Output {
    build_with(root, home, target, TOKEN)
}

fn build_with(root: &Path, home: &Path, target: &str, token: &str) -> Output {
    struo(root, home, token)
        .env("STRUO_CHANGE_TRACKER", "0")
        .args(["build", target])
        .output()
        .unwrap()
}

fn struo(root: &Path, home: &Path, token: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
    command
        .current_dir(root)
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("CI_REGISTRY_TOKEN", token);
    command
}

fn files_containing(dir: &Path, needle: &str) -> Vec<String> {
    walk(dir)
        .into_iter()
        .filter(|path| {
            std::fs::read(path).is_ok_and(|bytes| {
                bytes
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes())
            })
        })
        .map(|path| path.display().to_string())
        .collect()
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .flat_map(|entry| {
            let path = entry.path();
            if path.is_dir() {
                walk(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

#[test]
fn a_graph_action_receives_its_declared_secret_and_never_reports_it() {
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("publish.star"),
        r#"
registry = secret("registry", source = secret_from_env("CI_REGISTRY_TOKEN"))

def _run(ctx):
    receipt = declare_output("receipt")
    run_action(
        argv = ["/bin/sh", "-c", 'printf "%s" "${TOKEN#reg-}" > "$1"; echo "token=$TOKEN"; echo "token=$TOKEN" >&2; exit "$2"', "sh", receipt, ctx["attr"]["exit"]],
        env = {"PATH": "/usr/bin:/bin"},
        secrets = {"TOKEN": registry},
        outputs = [receipt],
        cacheable = False,
    )
    return {}

publish = target_kind(
    attrs = [attr("exit", "string", required = True)],
    verbs = [verb("build", ["default"])],
    impl = _run,
)
"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join("struo.toml"),
        "[modules]\npaths = [\"publish.star\"]\n\
         [[target]]\nname = \"release\"\nkind = \"publish\"\nattrs = { exit = \"0\" }\n\
         [[target]]\nname = \"broken\"\nkind = \"publish\"\nattrs = { exit = \"3\" }\n",
    )
    .unwrap();

    let output = build(root.path(), home.path(), "release");
    let reported = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{reported}");
    assert_eq!(
        std::fs::read_to_string(root.path().join(".struo/out/release/receipt")).unwrap(),
        TOKEN.trim_start_matches("reg-")
    );
    assert!(!reported.contains(TOKEN), "{reported}");

    let output = build(root.path(), home.path(), "broken");
    let reported = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{reported}");
    assert!(reported.contains("token=***"), "{reported}");
    assert!(!reported.contains(TOKEN), "{reported}");

    // The cache keeps the redacted output, and Struo's own session logs
    // record the grants by name only.
    for dir in ["cache", "state"] {
        assert_eq!(
            files_containing(&home.path().join(dir), TOKEN),
            Vec::<String>::new()
        );
    }
}

#[test]
fn cached_actions_reuse_results_only_as_their_secret_caching_allows() {
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let home = tempfile::tempdir().unwrap();
    let runs = root.path().join("runs.log");
    write_fetch_workspace(root.path(), &runs);
    let other = "reg-tok-55aa0e19f2";
    let ran = || {
        std::fs::read_to_string(&runs)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    for (target, token) in [
        ("by-identity", TOKEN),
        ("by-identity", TOKEN),
        ("by-identity", other),
        ("on-this-machine", TOKEN),
        ("on-this-machine", other),
    ] {
        let output = build_with(root.path(), home.path(), target, token);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    // The identity action reran only for a different credential; the local
    // one reused its result, because its key leaves the secret out.
    assert_eq!(ran(), ["identity", "identity", "local"]);

    // The fingerprint key stays on this machine without a shared one, and
    // nothing Struo keeps holds either value.
    assert!(home
        .path()
        .join("state/struo/secret-fingerprint-key")
        .is_file());
    for dir in ["cache", "state"] {
        for token in [TOKEN, other] {
            assert_eq!(
                files_containing(&home.path().join(dir), token),
                Vec::<String>::new()
            );
        }
    }
    let logs = walk(&home.path().join("state"))
        .into_iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .collect::<String>();
    assert!(
        logs.contains("hmac-sha256:"),
        "no fingerprint in the session logs"
    );
}

/// A workspace whose `fetch` targets log their `secret_caching` mode to `runs`
/// each time they run: `by-identity` and `on-this-machine`.
fn write_fetch_workspace(root: &Path, runs: &Path) {
    std::fs::write(
        root.join("fetch.star"),
        r#"
registry = secret("registry", source = secret_from_env("CI_REGISTRY_TOKEN"))

def _run(ctx):
    out = declare_output("package")
    run_action(
        argv = ["/bin/sh", "-c", 'echo "$2" >> "$3"; printf "package for %s" "${#TOKEN}" > "$1"', "sh", out, ctx["attr"]["mode"], ctx["attr"]["log"]],
        env = {"PATH": "/usr/bin:/bin"},
        secrets = {"TOKEN": registry},
        secret_caching = ctx["attr"]["mode"],
        outputs = [out],
    )
    return {}

fetch = target_kind(
    attrs = [attr("mode", "string", required = True), attr("log", "string", required = True)],
    verbs = [verb("build", ["default"])],
    impl = _run,
)
"#,
    )
    .unwrap();
    let log = runs.display();
    std::fs::write(
        root.join("struo.toml"),
        format!(
            "[modules]\npaths = [\"fetch.star\"]\n\
             [[target]]\nname = \"by-identity\"\nkind = \"fetch\"\nattrs = {{ mode = \"identity\", log = \"{log}\" }}\n\
             [[target]]\nname = \"on-this-machine\"\nkind = \"fetch\"\nattrs = {{ mode = \"local\", log = \"{log}\" }}\n"
        ),
    )
    .unwrap();
}

#[test]
fn a_build_that_skips_unchanged_targets_still_looks_up_identity_results_by_the_current_credential()
{
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let home = tempfile::tempdir().unwrap();
    let runs = home.path().join("runs.log");
    write_fetch_workspace(root.path(), &runs);
    let other = "reg-tok-55aa0e19f2";
    let ran = || {
        std::fs::read_to_string(&runs)
            .unwrap_or_default()
            .lines()
            .count()
    };
    // Nothing on disk changes between builds, but the credential does: a new
    // credential runs the step, and returning to a known one reuses its
    // result. The count is how many times the step has run after each build.
    for (tracker, token, runs_after) in [
        ("1", TOKEN, 1),
        ("1", TOKEN, 1),
        ("1", other, 2),
        ("1", TOKEN, 2),
        ("0", other, 2),
        ("0", "reg-tok-0c4e7b19aa", 3),
    ] {
        let output = struo(root.path(), home.path(), token)
            .env("STRUO_CHANGE_TRACKER", tracker)
            .args(["build", "by-identity"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(ran(), runs_after, "tracker {tracker}, token {token}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_step_that_uses_a_secret_keeps_its_outputs_off_the_shared_cache() {
    let server = remote_cache::start().await;
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("fetch.star"),
        r#"
registry = secret("registry", source = secret_from_env("CI_REGISTRY_TOKEN"))

def _run(ctx):
    out = declare_output("package")
    uses_secret = ctx["attr"]["secret"]
    run_action(
        argv = ["/bin/sh", "-c", 'printf "private package" > "$1"; echo fetched', "sh", out],
        env = {"PATH": "/usr/bin:/bin"},
        secrets = {"TOKEN": registry} if uses_secret else {},
        cacheable = not uses_secret,
        outputs = [out],
    )
    return {}

fetch = target_kind(
    attrs = [attr("secret", "bool", required = True)],
    verbs = [verb("build", ["default"])],
    impl = _run,
)
"#,
    )
    .unwrap();
    let url = &server.url;
    std::fs::write(
        root.path().join("struo.toml"),
        format!(
            "[modules]\npaths = [\"fetch.star\"]\n\
             [infrastructure.cache]\nprovider = 'tuist'\n\
             [infrastructures.tuist]\nkind = 'tuist'\nurl = '{url}'\naccount = 'acme'\nproject = 'app'\n\
             [[target]]\nname = \"private\"\nkind = \"fetch\"\nattrs = {{ secret = true }}\n\
             [[target]]\nname = \"public\"\nkind = \"fetch\"\nattrs = {{ secret = false }}\n"
        ),
    )
    .unwrap();
    let build = |target: &str| {
        let output = struo(root.path(), home.path(), TOKEN)
            .env("STRUO_CACHE_PROVIDER", "tuist")
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("TUIST_TOKEN", "test-token")
            .env("TUIST_CACHE_ENDPOINT", &server.grpc)
            .args(["build", target])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };

    // What a credential fetched stays on the machine that holds it, even
    // when the step never reuses its result.
    build("private");
    assert_eq!(
        server.service.state.lock().await.uploads,
        Vec::<String>::new()
    );
    // The same step without a secret shares its result as usual.
    build("public");
    assert!(!server.service.state.lock().await.uploads.is_empty());
}
