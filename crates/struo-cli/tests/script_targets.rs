//! Scripts with `# struo` lines as targets of the graph, named by their path
//! or by a `script` target. Spawns the real binary.
#![cfg(unix)]

use std::process::{Command, Output};

#[allow(dead_code)]
#[path = "support/tuist_execution.rs"]
mod remote_execution;

const GENERATE: &str = r#"#!/bin/sh
# struo input "../src/*.txt"
# struo output "../gen"
echo generate >> ../runs
mkdir -p ../gen
cat ../src/*.txt > ../gen/all.txt
"#;

struct Workspace(tempfile::TempDir);

impl Workspace {
    fn new(files: &[(&str, &str)]) -> Self {
        let workspace = Self(tempfile::tempdir().unwrap());
        for (path, text) in files {
            workspace.write(path, text);
        }
        workspace
    }

    fn root(&self) -> std::path::PathBuf {
        self.0.path().canonicalize().unwrap().join("project")
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.path().join("project").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root().join(path)).unwrap()
    }

    fn struo(&self, arguments: &[&str]) -> Output {
        self.struo_from("home", "", arguments)
    }

    /// Runs as someone with their own home directory and first `PATH` entry,
    /// who shares the cache.
    fn struo_from(&self, user: &str, first: &str, arguments: &[&str]) -> Output {
        let path = std::env::var("PATH").unwrap_or_default();
        let user = self.0.path().join(user);
        std::fs::create_dir_all(&user).unwrap();
        let home = self.0.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(self.root())
            .args(arguments)
            .env_clear()
            .env("PATH", format!("{first}{path}"))
            .env("HOME", &user)
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("TUIST_TOKEN", "test-token")
            .env("FLAVOR", "plain")
            .output()
            .unwrap()
    }

    fn succeed(&self, arguments: &[&str]) -> String {
        let output = self.struo(arguments);
        assert!(output.status.success(), "{arguments:?}: {}", log(&output));
        String::from_utf8(output.stdout).unwrap()
    }

    fn fail(&self, arguments: &[&str]) -> String {
        let output = self.struo(arguments);
        assert!(!output.status.success(), "{arguments:?}: {}", log(&output));
        log(&output)
    }

    fn runs(&self, name: &str) -> usize {
        self.read("runs").lines().filter(|run| *run == name).count()
    }
}

fn log(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn consumer(name: &str) -> String {
    format!(
        "#!/bin/sh\n# struo needs \"generate.sh\"\n# struo output \"../out/{name}.txt\"\necho {name} >> ../runs\nmkdir -p ../out\nsort ../gen/all.txt > ../out/{name}.txt\n"
    )
}

#[test]
fn a_script_is_a_target_without_a_manifest() {
    let workspace = Workspace::new(&[
        ("src/a.txt", "b\na\n"),
        ("scripts/generate.sh", GENERATE),
        ("scripts/one.sh", &consumer("one")),
    ]);

    let listed: serde_json::Value = serde_json::from_str(&workspace.succeed(&[
        "--format",
        "json",
        "query",
        "targets",
        "scripts/one.sh",
    ]))
    .unwrap();
    assert_eq!(listed[0]["id"], "scripts/one.sh");
    assert_eq!(listed[0]["outputs"], serde_json::json!(["out/one.txt"]));
    assert_eq!(
        listed[0]["deps"],
        serde_json::json!(["scripts/generate.sh"])
    );
    assert_eq!(listed[1]["id"], "scripts/generate.sh");
    assert_eq!(
        listed[1]["inputs"],
        serde_json::json!(["scripts/generate.sh", "src/*.txt"])
    );
    assert!(!workspace.root().join("runs").exists(), "a query ran it");

    workspace.succeed(&["build", "scripts/one.sh"]);
    std::fs::remove_dir_all(workspace.root().join("out")).unwrap();
    workspace.succeed(&["build", "scripts/one.sh"]);
    assert_eq!(workspace.read("out/one.txt"), "a\nb\n");
    assert_eq!(workspace.runs("one"), 1);

    workspace.write("src/a.txt", "c\n");
    workspace.succeed(&["build", "scripts/one.sh"]);
    assert_eq!(workspace.read("out/one.txt"), "c\n");
}

#[test]
fn targets_read_script_outputs_and_share_what_scripts_need() {
    let workspace = Workspace::new(&[
        ("src/a.txt", "one\n"),
        ("scripts/generate.sh", GENERATE),
        ("scripts/one.sh", &consumer("one")),
        ("scripts/two.sh", &consumer("two")),
        (
            "struo.star",
            "script(name = 'one', path = 'scripts/one.sh')\nscript(name = 'two', path = 'scripts/two.sh')\ngenrule(name = 'both', srcs = ['./one', './two'], outs = ['both.txt'], cmd = 'cat $(SRCS) > $@')\n",
        ),
    ]);

    workspace.succeed(&["build", "both"]);
    assert_eq!(workspace.read(".struo/out/both/both.txt"), "one\none\n");
    workspace.succeed(&["build", "one"]);
    assert_eq!(workspace.runs("generate"), 1);
    assert_eq!(workspace.runs("one"), 1);

    workspace.write("src/a.txt", "changed\n");
    workspace.succeed(&["build", "both"]);
    assert_eq!(
        workspace.read(".struo/out/both/both.txt"),
        "changed\nchanged\n"
    );
}

#[test]
fn path_and_home_are_compared_only_when_listed() {
    let body = |listed: &str| {
        format!("#!/usr/bin/env bash\n{listed}# struo output \"out.txt\"\nprintf '%s %s' \"$HOME\" \"$PATH\" > out.txt\n")
    };
    let workspace = Workspace::new(&[("plain.sh", &body(""))]);
    for user in ["one", "two"] {
        let output = workspace.struo_from(user, &format!("/{user}:"), &["build", "plain.sh"]);
        assert!(output.status.success(), "{}", log(&output));
        let written = workspace.read("out.txt");
        assert!(written.contains("/one /one:"), "{user}: {written}");
    }

    for (name, expected) in [("PATH", " /two:"), ("HOME", "/two ")] {
        let listed = Workspace::new(&[("listed.sh", &body(&format!("# struo env \"{name}\"\n")))]);
        for user in ["one", "two"] {
            let output = listed.struo_from(user, &format!("/{user}:"), &["build", "listed.sh"]);
            assert!(output.status.success(), "{}", log(&output));
        }
        let written = listed.read("out.txt");
        assert!(written.contains(expected), "{name}: {written}");
    }
}

#[test]
fn a_script_that_cannot_run_as_declared_fails() {
    let workspace = Workspace::new(&[
        ("struo.star", "script(name = 'gone', path = 'gone.sh')\n"),
        ("fails.sh", "#!/bin/sh\nexit 3\n"),
        ("remote.sh", "#!/bin/sh\n# struo remote \"workers\"\n"),
        (
            "links.sh",
            "#!/bin/sh\n# struo output-symlinks \"preserve\"\n",
        ),
    ]);

    assert!(workspace.fail(&["build", "gone"]).contains("gone.sh"));
    assert!(workspace
        .fail(&["build", "fails.sh"])
        .contains("exit code 3"));
    assert!(workspace.fail(&["build", "remote.sh"]).contains("--remote"));
    assert!(workspace
        .fail(&["build", "links.sh"])
        .contains("output-symlinks"));
}

#[test]
fn a_bare_name_reports_a_broken_workspace_instead_of_running_a_script() {
    let script = ("tool", "#!/bin/sh\necho tool >> runs\n");
    for broken in [("struo.star", "broken(\n"), ("Cargo.toml", "[package\n")] {
        let workspace = Workspace::new(&[broken, script]);

        workspace.fail(&["build", "tool"]);
        assert!(!workspace.root().join("runs").exists(), "{broken:?}");
    }

    let workspace = Workspace::new(&[("Cargo.toml", "[package\n"), script]);
    workspace.succeed(&["build", "./tool"]);
    assert_eq!(workspace.runs("tool"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_build_runs_scripts_with_the_workers_own_programs() {
    let server = remote_execution::start().await;
    let manifest = format!(
        "use_infrastructure(cache = {{'provider': 'tuist'}}, execution = {{'provider': 'tuist'}})\ninfrastructure(name = 'tuist', kind = 'tuist', url = '{}', account = 'acme', project = 'app', execution_image = '{}')\n",
        server.url,
        remote_execution::IMAGE
    );
    let workspace = Workspace::new(&[
        ("struo.star", &manifest),
        ("src/a.txt", "one\n"),
        ("scripts/generate.sh", &GENERATE.replace("echo generate >> ../runs\n", "")),
        (
            "scripts/build.sh",
            "#!/usr/bin/env bash\n# struo remote \"tuist\"\n# struo needs \"generate.sh\"\n# struo env \"FLAVOR\"\n# struo output \"../out.txt\"\necho \"$FLAVOR ${HOME:-no home}\" | cat - ../gen/all.txt > ../out.txt\n",
        ),
    ]);

    workspace.succeed(&["build", "--remote", "scripts/build.sh"]);

    assert_eq!(workspace.read("out.txt"), "plain no home\none\n");
    let state = server.service.state.lock().await;
    assert_eq!(state.executed.len(), 2);
    assert!(state.executed[1].contains(&"bash".to_string()));
}
