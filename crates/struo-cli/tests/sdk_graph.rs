//! A graph a program builds through the SDK shares cached results with the same
//! graph built by the `struo` executable.
//!
//! One test, because the SDK reads directories and credentials from the
//! environment of its process.

#![cfg(unix)]

use std::path::{Path, PathBuf};

use struo::{Build, BuiltTarget, Graph, Remote, Target};

#[allow(dead_code)]
#[path = "support/tuist_execution.rs"]
mod tuist_execution;

const TARGETS: &str = r#"
def app():
    genrule(name = "words", srcs = ["words.txt"], outs = ["sorted.txt"], cmd = "sort $< > $@")
    genrule(
        name = "count",
        srcs = ["./words"],
        outs = ["count.txt"],
        cmd = "wc -l < $< | tr -d ' ' > $@",
        env = {"LC_ALL": "C"},
    )

directory("app", app)
"#;

/// A directory with the graph's sources and `manifest` as its `struo.star`.
fn sources(root: &Path, name: &str, manifest: &str) -> PathBuf {
    let sources = root.join(name);
    std::fs::create_dir_all(sources.join("app")).unwrap();
    std::fs::write(sources.join("app/words.txt"), "pear\napple\nfig\n").unwrap();
    std::fs::write(sources.join("struo.star"), manifest).unwrap();
    sources
}

fn directories(home: &Path) -> [(&'static str, PathBuf); 5] {
    [
        ("HOME", home.to_path_buf()),
        ("XDG_CACHE_HOME", home.join("cache")),
        ("XDG_CONFIG_HOME", home.join("config")),
        ("XDG_DATA_HOME", home.join("data")),
        ("XDG_STATE_HOME", home.join("state")),
    ]
}

/// What `struo build` reports about `app/count`.
async fn command_line(root: &Path, home: &Path, arguments: &[&str]) -> serde_json::Value {
    let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root)
        .args(["--format", "json", "build", "app/count"])
        .args(arguments)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .envs(directories(home))
        .env("TUIST_TOKEN", "test-token")
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn graph(root: &Path) -> Build {
    Graph::new(root)
        .target(
            Target::new("genrule", "app/words")
                .set("srcs", vec!["words.txt"])
                .set("outs", vec!["sorted.txt"])
                .set("cmd", "sort $< > $@"),
        )
        .target(
            Target::new("genrule", "app/count")
                .set("srcs", vec!["./words"])
                .set("outs", vec!["count.txt"])
                .set("cmd", "wc -l < $< | tr -d ' ' > $@")
                .set("env", serde_json::json!({"LC_ALL": "C"})),
        )
        .build()
        .targets(["app/count"])
}

async fn sdk(build: Build) -> BuiltTarget {
    build.run(|_| {}).await.unwrap().targets.remove(0)
}

#[test]
fn the_sdk_and_the_command_line_reuse_each_others_results() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let home = root.join("sdk-home");
    // Settings of the machine running the test, such as another cache's address.
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy();
        if name.starts_with("TUIST_") || name.starts_with("STRUO_") {
            std::env::remove_var(&*name);
        }
    }
    std::env::set_var("TUIST_TOKEN", "test-token");
    for (name, path) in directories(&home) {
        std::env::set_var(name, path);
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();

    // On this machine, the command line runs the graph first.
    runtime.block_on(async {
        let declared = command_line(&sources(root, "local-cli", TARGETS), &home, &[]).await;
        assert_eq!(declared["cache"], "miss", "{declared}");
        let built = sdk(graph(&sources(root, "local-sdk", ""))).await;
        assert!(built.cached, "{built:?}");
        assert_eq!(declared["action_digest"], built.action_digest.to_hex());
    });

    // On a provider, the program does, and only the provider's cache is shared.
    runtime.block_on(async {
        let server = tuist_execution::start().await;
        let provider = format!(
            r#"
use_infrastructure(cache = {{"provider": "tuist"}}, execution = {{"provider": "tuist"}})

infrastructure(
    name = "tuist",
    kind = "tuist",
    url = "{}",
    account = "acme",
    project = "app",
    execution_image = "{}",
)
"#,
            server.url,
            tuist_execution::IMAGE
        );
        let program = sources(root, "remote-sdk", &provider);
        let built = sdk(graph(&program).remote(Remote::Workspace)).await;
        assert!(!built.cached, "{built:?}");
        let output = built.outputs.keys().next().unwrap();
        assert_eq!(std::fs::read(program.join(output)).unwrap(), b"3\n");
        assert_eq!(server.service.state.lock().await.executed.len(), 2);

        let workspace = sources(root, "remote-cli", &format!("{provider}{TARGETS}"));
        let other_home = root.join("cli-home");
        let declared = command_line(&workspace, &other_home, &["--remote"]).await;
        assert_eq!(declared["cache"], "hit", "{declared}");
        assert_eq!(declared["action_digest"], built.action_digest.to_hex());
        assert_eq!(server.service.state.lock().await.executed.len(), 2);

        // Infrastructure from the program overrides the declared one, and what
        // it finds is the same. Its token is the only one there is.
        std::env::remove_var("TUIST_TOKEN");
        let elsewhere = provider.replace(&server.url, "http://127.0.0.1:1");
        let infrastructure = struo::Infrastructure::new()
            .provider(
                "tuist",
                serde_json::json!({
                    "kind": "tuist",
                    "url": server.url,
                    "account": "acme",
                    "project": "app",
                    "execution_image": tuist_execution::IMAGE,
                }),
            )
            .cache("tuist")
            .execution("tuist")
            .credential("TUIST_TOKEN", "test-token");
        let cache = struo::CacheOptions::new()
            .root(root.join("runtime-cache"))
            .infrastructure(infrastructure)
            .open()
            .unwrap();
        let runtime = graph(&sources(root, "remote-runtime", &elsewhere)).remote(Remote::Workspace);
        let overridden = sdk(runtime.cache(cache)).await;
        assert!(overridden.cached, "{overridden:?}");
        assert_eq!(overridden.action_digest, built.action_digest);
        assert_eq!(server.service.state.lock().await.executed.len(), 2);
    });
}
