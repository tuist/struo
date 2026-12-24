use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Stdio};

fn struo(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
    command
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("LOCALAPPDATA", root)
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Different commands rewrite `struo.star`, so they have to wait for each
/// other as well as for themselves.
#[test]
fn edits_made_at_the_same_time_all_reach_the_manifest() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::write(root.join("struo.star"), "").unwrap();
    let mut expected = BTreeSet::new();
    let mut running = Vec::new();
    for index in 0..8 {
        let edit = root.join(format!("edit-{index}.json"));
        std::fs::write(
            &edit,
            format!(
                r#"{{"package":"","operations":[{{"op":"create","target":{{"name":"t{index}","kind":"filegroup"}}}}]}}"#
            ),
        )
        .unwrap();
        expected.insert(format!("name = \"t{index}\""));
        running.push(
            struo(root)
                .args(["edit", "apply", "--file"])
                .arg(edit)
                .spawn()
                .unwrap(),
        );
        expected.insert(format!("name = \"compiler-{index}\""));
        running.push(
            struo(root)
                .args(["edit", "toolchain", &format!("compiler-{index}")])
                .args(["--family", "example", "--select", "version=1"])
                .args(["--platform", "linux-x86_64"])
                .args(["--facts", &format!("facts-{index}.json")])
                .spawn()
                .unwrap(),
        );
    }

    for child in running {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let manifest = std::fs::read_to_string(root.join("struo.star")).unwrap();
    let missing = expected
        .iter()
        .filter(|name| !manifest.contains(name.as_str()))
        .collect::<Vec<_>>();
    assert!(missing.is_empty(), "missing {missing:?} in\n{manifest}");
}
