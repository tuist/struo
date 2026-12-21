#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::path::Path;
use std::process::{Command, Output};

const TOKEN: &str = "reg-tok-8d1f6a2c93";

fn build(root: &Path, home: &Path, target: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root)
        .args(["build", target])
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("CI_REGISTRY_TOKEN", TOKEN)
        .output()
        .unwrap()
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
