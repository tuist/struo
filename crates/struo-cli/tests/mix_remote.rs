#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};

#[allow(dead_code)]
#[path = "support/tuist_execution.rs"]
mod remote_cache;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mix_restores_hex_sources_from_remote_cache_for_a_changed_consumer() {
    restore_sources(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mix_restores_git_sources_from_remote_cache_for_a_changed_consumer() {
    restore_sources(true).await;
}

#[allow(clippy::too_many_lines)]
async fn restore_sources(git: bool) {
    let server = remote_cache::start().await;
    let first = tempfile::tempdir().unwrap();
    let first_home = tempfile::tempdir().unwrap();
    let fixture = Command::new("elixir")
        .args(["-e", r#"
Mix.start()
Mix.Local.append_archives()
[root, home] = System.argv()
archive = Path.join(home, "hex/packages/hexpm/remote_dep-1.0.0.tar")
File.mkdir_p!(Path.dirname(archive))
files = [
  {"mix.exs", "defmodule RemoteDep.Project do\n use Mix.Project\n def project, do: [app: :remote_dep, version: \"1.0.0\"]\nend\n"},
  {"lib/value.ex", "defmodule RemoteDep do\n def value, do: 42\nend\n"}
]
result = Hex.Tar.create!(%{"name" => "remote_dep", "version" => "1.0.0", "build_tools" => ["mix"]}, files, archive)
lock = %{remote_dep: {:hex, :remote_dep, "1.0.0", Base.encode16(result.inner_checksum, case: :lower), [:mix], [], "hexpm", Base.encode16(result.outer_checksum, case: :lower)}}
File.write!(Path.join(root, "mix.lock"), inspect(lock, limit: :infinity))
File.write!(Path.join(root, "mix.exs"), "defmodule Root.Project do\n use Mix.Project\n def project, do: [app: :root, version: \"1.0.0\", deps: [{:remote_dep, \"1.0.0\"}]]\nend\n")
IO.binwrite(System.get_env("MIX_HOME") || Path.dirname(Mix.path_for(:archives)))
"#, "--"])
        .arg(first.path()).arg(first_home.path()).output().unwrap();
    assert!(
        fixture.status.success(),
        "{}",
        String::from_utf8_lossy(&fixture.stderr)
    );
    let mix_home = String::from_utf8(fixture.stdout).unwrap();
    if git {
        let repository = first_home.path().join("repository");
        std::fs::create_dir_all(repository.join("app/lib")).unwrap();
        std::fs::write(repository.join("version.txt"), "1.0.0\n").unwrap();
        std::fs::write(repository.join("app/mix.exs"), "defmodule RemoteDep.Project do\n use Mix.Project\n def project, do: [app: :remote_dep, version: String.trim(File.read!(\"../version.txt\"))]\nend\n").unwrap();
        std::fs::write(
            repository.join("app/lib/value.ex"),
            "defmodule RemoteDep do\n def value, do: 42\nend\n",
        )
        .unwrap();
        for args in [
            vec!["init", "--quiet", "-b", "main"],
            vec!["add", "."],
            vec![
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.com",
                "commit",
                "--quiet",
                "-m",
                "fixture",
            ],
        ] {
            let output = Command::new("git")
                .current_dir(&repository)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let output = Command::new("git")
            .current_dir(&repository)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let revision = String::from_utf8(output.stdout).unwrap().trim().to_owned();
        let url = format!("file://{}", repository.canonicalize().unwrap().display());
        let url = serde_json::to_string(&url).unwrap();
        std::fs::write(first.path().join("mix.exs"), format!("defmodule Root.Project do\n use Mix.Project\n def project, do: [app: :root, version: \"1.0.0\", deps: [{{:remote_dep, git: {url}, ref: \"{revision}\", subdir: \"app\"}}]]\nend\n")).unwrap();
        std::fs::write(first.path().join("mix.lock"), format!("%{{remote_dep: {{:git, {url}, \"{revision}\", [ref: \"{revision}\", subdir: \"app\"]}}}}\n")).unwrap();
    }
    let manifest = format!(
        r#"
mix_dependencies(
    name = "deps",
    srcs = ["mix.exs"],
    resolver_inputs = ["mix.exs", "mix.lock"],
)

elixir_library(
    name = "consumer",
    srcs = ["consumer.ex"],
    deps = ["./deps"],
    app_name = "consumer",
)

use_infrastructure(cache = {{"provider": "tuist"}})

infrastructure(
    name = "tuist",
    kind = "tuist",
    url = {:?},
    account = "test",
    project = "mix",
)
"#,
        server.url
    );
    std::fs::write(first.path().join("struo.star"), &manifest).unwrap();
    write_consumer(first.path(), "first");
    let run = |root: &Path, home: &Path, remote: bool, offline: bool| -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .arg("-C")
            .arg(root)
            .args(["build", "consumer"])
            .env("HOME", home)
            .env("MIX_HOME", &mix_home)
            .env("HEX_HOME", home.join("hex"))
            .env("HEX_OFFLINE", if offline { "true" } else { "false" })
            .env("HEX_CACHE_HOME", home.join("hex"))
            .env("HEX_CONFIG_HOME", home.join("hex"))
            .env("HEX_DATA_HOME", home.join("hex"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("STRUO_CHANGE_TRACKER", "0");
        if remote {
            command
                .env_remove("STRUO_CACHE_PROVIDER")
                .env("TUIST_TOKEN", "test-token")
                .env("TUIST_CACHE_ENDPOINT", &server.grpc);
        } else {
            command
                .env("STRUO_CACHE_PROVIDER", "local")
                .env_remove("TUIST_TOKEN");
        }
        command.output().unwrap()
    };
    let output = tokio::task::block_in_place(|| run(first.path(), first_home.path(), true, !git));
    assert!(
        output.status.success(),
        "seed: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let reads_before = server.service.state.lock().await.batch_reads.len();
    std::fs::remove_dir_all(first_home.path().join("hex")).unwrap();
    let second = tempfile::tempdir().unwrap();
    let second_home = tempfile::tempdir().unwrap();
    for file in ["struo.star", "mix.exs", "mix.lock"] {
        std::fs::copy(first.path().join(file), second.path().join(file)).unwrap();
    }
    write_consumer(second.path(), "second");
    first.close().unwrap();
    first_home.close().unwrap();
    let output = tokio::task::block_in_place(|| run(second.path(), second_home.path(), true, true));
    assert!(
        output.status.success(),
        "restore: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        server.service.state.lock().await.batch_reads.len() > reads_before,
        "no remote CAS read occurred"
    );
    let restored_source = if git {
        std::fs::read_dir(second.path().join(".struo/out"))
            .unwrap()
            .map(|entry| entry.unwrap().path().join("source/app/lib/value.ex"))
            .find(|path| path.is_file())
            .expect("Git source tree was not restored")
    } else {
        second
            .path()
            .join(".struo/out/mix-remote-dep-source/source/lib/value.ex")
    };
    assert_eq!(
        std::fs::read_to_string(restored_source).unwrap(),
        "defmodule RemoteDep do\n def value, do: 42\nend\n"
    );
    let probe = Command::new("elixir").arg("-pa").arg(second.path().join(".struo/out/consumer/ebin"))
        .arg("-pa").arg(second.path().join(".struo/out/mix-remote-dep/mix/prod/lib/remote_dep/ebin"))
        .args(["-e", "unless RemoteConsumer.value() == {42, :second}, do: raise(inspect(RemoteConsumer.value()))"])
        .output().unwrap();
    assert!(
        probe.status.success(),
        "{}",
        String::from_utf8_lossy(&probe.stderr)
    );
    let control = tempfile::tempdir().unwrap();
    let control_home = tempfile::tempdir().unwrap();
    for file in ["struo.star", "mix.exs", "mix.lock", "consumer.ex"] {
        std::fs::copy(second.path().join(file), control.path().join(file)).unwrap();
    }
    let output =
        tokio::task::block_in_place(|| run(control.path(), control_home.path(), false, true));
    assert!(
        !output.status.success(),
        "source-free local-only control unexpectedly succeeded"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(if git {
            "git_acquire"
        } else {
            "download"
        }),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!second_home
        .path()
        .join("hex/packages/hexpm/remote_dep-1.0.0.tar")
        .exists());
    assert!(!second.path().join("deps").exists());
}

fn write_consumer(root: &Path, marker: &str) {
    std::fs::write(root.join("consumer.ex"), format!("defmodule RemoteConsumer do\n @value {{RemoteDep.value(), :{marker}}}\n def value, do: @value\nend\n")).unwrap();
}
