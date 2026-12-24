#![cfg(unix)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::Digest as _;

#[test]
#[cfg(target_os = "macos")]
fn mix_commands_reevaluate_external_declaration_reads_with_and_without_the_tracker() {
    for tracker in ["0", "1"] {
        for args in [
            &["build"][..],
            &["query", "targets"],
            &["test", "--changed-path", "lib/fresh.ex"],
        ] {
            let root = tempfile::tempdir().unwrap();
            let workspace = root.path().join("work");
            std::fs::create_dir_all(workspace.join("lib")).unwrap();
            std::fs::create_dir(workspace.join("test")).unwrap();
            std::fs::write(workspace.join("test/test_helper.exs"), "ExUnit.start()\n").unwrap();
            std::fs::write(workspace.join("test/fresh_test.exs"), "defmodule FreshTest do\n  use ExUnit.Case\n  test \"value\", do: assert(Fresh.value() == 1)\nend\n").unwrap();
            std::fs::create_dir(root.path().join("runtime")).unwrap();
            std::fs::set_permissions(
                root.path().join("runtime"),
                std::os::unix::fs::PermissionsExt::from_mode(0o700),
            )
            .unwrap();
            assert!(Command::new("git")
                .args(["init", "-q"])
                .current_dir(&workspace)
                .status()
                .unwrap()
                .success());
            std::fs::write(
                workspace.join("lib/fresh.ex"),
                "defmodule Fresh do\n  def value, do: 1\nend\n",
            )
            .unwrap();
            std::fs::write(
                workspace.join("mix.exs"),
                r#"defmodule Fresh.MixProject do
  use Mix.Project
  def project do
    status = "../status" |> Path.expand(__DIR__) |> File.read!() |> String.trim()
    if status != "ok", do: raise(status)
    [app: :fresh, version: "0.1.0"]
  end
end
"#,
            )
            .unwrap();
            let status = root.path().join("status");
            std::fs::write(&status, "ok\n").unwrap();
            let run = |args: &[&str]| {
                Command::new(env!("CARGO_BIN_EXE_struo"))
                    .current_dir(&workspace)
                    .args(["--format", "json"])
                    .args(args)
                    .env("STRUO_CHANGE_TRACKER", tracker)
                    .env("STRUO_CACHE_PROVIDER", "local")
                    .env("XDG_CACHE_HOME", root.path().join("cache"))
                    .env("XDG_STATE_HOME", root.path().join("state"))
                    .env("XDG_RUNTIME_DIR", root.path().join("runtime"))
                    .output()
                    .unwrap()
            };
            let seed = run(&["test"]);
            let warm = run(&["test"]);
            std::fs::write(&status, "fresh external status failure\n").unwrap();
            let changed = run(args);
            let _ = run(&["change-tracker", "stop"]);
            for output in [seed, warm] {
                assert!(
                    output.status.success(),
                    "tracker={tracker}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            assert!(
                !changed.status.success(),
                "tracker={tracker}, args={args:?}: reused a declaration after its external input changed"
            );
            assert!(
                String::from_utf8_lossy(&changed.stderr).contains("fresh external status failure"),
                "tracker={tracker}, args={args:?}: {}",
                String::from_utf8_lossy(&changed.stderr)
            );
        }
    }
}

#[test]
fn mix_compiles_a_settled_package_while_an_unrelated_hex_fetch_is_pending() {
    acquire_and_compile(true, None);
}

#[test]
fn mix_compiles_a_transitive_dependency_while_its_parent_source_is_pending() {
    acquire_and_compile(true, Some("demand"));
}

#[test]
#[cfg(target_os = "macos")]
fn mix_production_resolver_starter_builds_offline_through_the_public_cli() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    assert!(Command::new("cp")
        .arg("-R")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../struo-frontend/prelude/examples/mix-dependencies-graph/."
        ))
        .arg(root.path())
        .status()
        .unwrap()
        .success());
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root.path())
        .args(["build", "greeting"])
        .env("HEX_OFFLINE", "true")
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("XDG_CACHE_HOME", cache.path().join("cache"))
        .env("XDG_STATE_HOME", cache.path().join("state"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let beam = walkdir::WalkDir::new(root.path().join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .find(|entry| entry.file_name() == "Elixir.GraphGreeting.beam")
        .unwrap();
    let output = Command::new("elixir")
        .arg("-pa")
        .arg(beam.path().parent().unwrap())
        .args(["-e", "42 = GraphGreeting.value(); IO.puts(:ready)"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "ready");
    assert_eq!(
        std::fs::read_to_string(root.path().join("mix.lock")).unwrap(),
        "%{}\n"
    );
    assert!(!root.path().join("deps").exists());
}

#[test]
fn mix_resolves_authenticated_hex_metadata_without_a_lock_or_source_mutation() {
    acquire_and_compile(false, None);
}

#[test]
fn mix_upgrades_legacy_hex_checksums_through_authenticated_graph_metadata() {
    acquire_and_compile(true, Some("legacy"));
}

#[test]
fn mix_converges_path_manifests_and_hex_before_publishing_compile_targets() {
    acquire_and_compile(true, Some("path"));
}

#[test]
fn mix_compiles_a_local_rebar_source_without_a_mix_manifest() {
    acquire_and_compile(true, Some("path_rebar"));
}

#[test]
fn mix_converges_git_manifests_with_hex_and_replays_without_the_git_origin() {
    acquire_and_compile(true, Some("git"));
}

#[test]
fn mix_compiles_a_git_rebar_source_without_a_native_dependency_resolve() {
    acquire_and_compile(true, Some("git_rebar"));
}

#[test]
fn mix_git_submodules_preserve_native_locks_and_replay_without_origins() {
    acquire_and_compile(true, Some("git_submodules"));
}

#[test]
fn mix_umbrella_shares_root_solution_across_child_manifests() {
    acquire_and_compile(true, Some("umbrella"));
}

#[test]
#[cfg(target_os = "macos")]
fn mix_native_umbrella_without_a_lock_resolves_builds_and_selects_tests() {
    acquire_and_compile(false, Some("native_umbrella"));
}

#[test]
#[cfg(target_os = "macos")]
fn mix_native_project_without_a_lock_resolves_builds_and_selects_tests() {
    acquire_and_compile(false, Some("native_project"));
}

#[test]
#[cfg(target_os = "macos")]
fn mix_automatic_umbrella_builds_and_discovers_tests_with_root_owned_path_dependencies() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    std::fs::create_dir(root.path().join(".git")).unwrap();
    write(
        "mix.exs",
        "defmodule Root.MixProject do\n use Mix.Project\n def project, do: [apps_path: \"apps\", version: \"0.1.0\", deps: []]\nend\n",
    );
    write("mix.lock", "%{}\n");
    write("config/config.exs", "import Config\n");
    for (app, deps) in [
        ("helper", "[]"),
        (
            "greeter",
            "[{:helper, in_umbrella: true}, {:local, path: \"../../local\", env: Mix.env()}, {:disabled, path: \"../../disabled\", compile: false, app: false, only: :test}]",
        ),
    ] {
        write(
            &format!("apps/{app}/mix.exs"),
            &format!(
                "defmodule {}.MixProject do\n use Mix.Project\n def project, do: [app: :{app}, version: \"0.1.0\", build_path: \"../../_build\", config_path: \"../../config/config.exs\", deps_path: \"../../deps\", lockfile: \"../../mix.lock\", deps: {deps}]\nend\n",
                if app == "helper" { "Helper" } else { "Greeter" }
            ),
        );
    }
    write(
        "local/mix.exs",
        "defmodule Local.MixProject do\n use Mix.Project\n def project, do: [app: :local, version: \"0.1.0\", deps: [{:helper, path: \"../apps/helper\", env: Mix.env()}]]\nend\n",
    );
    write(
        "local/lib/local.ex",
        "defmodule Local do\n @value Helper.value() - 32\n def value, do: @value\nend\n",
    );
    write(
        "disabled/mix.exs",
        "defmodule Disabled.MixProject do\n use Mix.Project\n def project, do: [app: :disabled, version: \"0.1.0\"]\nend\n",
    );
    write(
        "disabled/lib/disabled.ex",
        "raise \"compile:false dependency was compiled\"\n",
    );
    write(
        "apps/helper/lib/helper.ex",
        "defmodule Helper do\n def value, do: 37\nend\n",
    );
    write(
        "apps/greeter/lib/greeter.ex",
        "defmodule Greeter do\n def value, do: Helper.value() + Local.value()\nend\n",
    );
    write("apps/greeter/test/test_helper.exs", "ExUnit.start()\n");
    let invoke = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(["--format", "json"])
            .args(args)
            .env("HEX_OFFLINE", "true")
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("XDG_CACHE_HOME", cache.path().join("cache"))
            .env("XDG_STATE_HOME", cache.path().join("state"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}\n{}\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
            std::fs::read_to_string(
                root.path()
                    .join(".struo/out/apps/greeter/mix_tests/test/elixir-test.log")
            )
            .unwrap_or_default()
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    write(
        "apps/greeter/test/greeter_test.exs",
        "defmodule GreeterTest do\n use ExUnit.Case\n test \"dependency value\", do: assert(Greeter.value() == 42)\nend\n",
    );
    invoke(&["build"]);
    assert!(walkdir::WalkDir::new(root.path().join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|entry| entry.file_name() == "Elixir.Greeter.beam"));
    for args in [
        vec!["test"],
        vec!["test", "--all"],
        vec!["test", "--changed-path", "apps/helper/lib/helper.ex"],
    ] {
        let result = invoke(&args);
        assert_eq!(result["runs"][0]["target"], "apps/greeter/mix_tests");
        assert_eq!(result["runs"][0]["results"]["summary"]["passed"], 1);
    }
    write(
        "local/lib/local.ex",
        "defmodule Local do\n @value Helper.value() - 31\n def value, do: @value\nend\n",
    );
    write(
        "apps/greeter/test/greeter_test.exs",
        "defmodule GreeterTest do\n use ExUnit.Case\n test \"dependency value\", do: assert(Greeter.value() == 43)\nend\n",
    );
    let result = invoke(&["test", "--changed-path", "local/lib/local.ex"]);
    assert_eq!(result["runs"][0]["results"]["summary"]["passed"], 1);
    assert_eq!(
        std::fs::read_to_string(root.path().join("mix.lock")).unwrap(),
        "%{}\n"
    );
    assert!(!root.path().join("struo.star").exists());
}

#[test]
fn mix_path_projection_checks_compiler_configuration() {
    check_compiler_projection("", "local", false);
}

#[test]
#[cfg(target_os = "macos")]
fn mix_graph_preserves_explicit_path_dependency_targets() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    for directory in ["local/lib", "custom"] {
        std::fs::create_dir_all(root.path().join(directory)).unwrap();
    }
    let config = r"mix_dependencies(name = 'deps', srcs = ['mix.exs'], resolver_inputs = ['mix.exs', 'mix.lock'], path_dependencies = {'local': './custom'})
elixir_library(name = 'custom', srcs = ['custom/**/*.ex'], app_name = 'local')
";
    std::fs::write(root.path().join("struo.star"), config).unwrap();
    std::fs::write(root.path().join("mix.exs"), "defmodule Root.MixProject do\n use Mix.Project\n def project, do: [app: :root, version: \"0.1.0\", deps: [{:local, path: \"local\"}]]\nend\n").unwrap();
    std::fs::write(root.path().join("local/mix.exs"), "defmodule Local.MixProject do\n use Mix.Project\n def project, do: [app: :local, version: \"0.1.0\"]\nend\n").unwrap();
    std::fs::write(
        root.path().join("local/lib/local.ex"),
        "raise \"the mapped source must not compile\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("custom/local.ex"),
        "defmodule Local do\n def value, do: 43\nend\n",
    )
    .unwrap();
    let invoke = || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root.path())
            .args(["build", "deps"])
            .env("HEX_OFFLINE", "true")
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("XDG_CACHE_HOME", cache.path().join("cache"))
            .env("XDG_STATE_HOME", cache.path().join("state"))
            .output()
            .unwrap()
    };
    let output = invoke();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let beam = walkdir::WalkDir::new(root.path().join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .find(|entry| entry.file_name() == "Elixir.Local.beam")
        .unwrap();
    let output = Command::new("elixir")
        .arg("-pa")
        .arg(beam.path().parent().unwrap())
        .args(["-e", "43 = Local.value(); IO.puts(:mapped)"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "mapped");
    std::fs::write(
        root.path().join("struo.star"),
        config.replace("{'local':", "{'inactive':"),
    )
    .unwrap();
    let output = invoke();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not an active Mix path dependency"));
}

#[test]
fn mix_path_projection_works_in_a_workspace_child_package() {
    check_compiler_projection("app", "local", false);
}

#[test]
fn mix_path_projection_preserves_native_config_types() {
    check_compiler_projection("", "local", true);
}

#[test]
fn mix_path_projection_treats_native_paths_literally() {
    check_compiler_projection("", "loc*", false);
}

#[test]
fn mix_path_mapping_rejects_unix_backslashes_without_selecting_a_decoy() {
    check_native_path_mapping(true);
}

#[test]
fn mix_path_mapping_accepts_lexical_workspace_reentry() {
    check_native_path_mapping(false);
}

fn check_native_path_mapping(backslash: bool) {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let (source, declaration) = if backslash {
        ("loc\\al", "loc\\\\al".to_owned())
    } else {
        (
            "local",
            format!(
                "../{}/local",
                root.path().file_name().unwrap().to_str().unwrap()
            ),
        )
    };
    for (directory, value) in [(source, "native"), ("loc/al", "wrong")] {
        std::fs::create_dir_all(root.path().join(directory).join("lib")).unwrap();
        std::fs::write(root.path().join(directory).join("mix.exs"), "defmodule Local.Project do\n use Mix.Project\n def project, do: [app: :local, version: \"1.0.0\"]\nend\n").unwrap();
        std::fs::write(
            root.path().join(directory).join("lib/value.ex"),
            format!("defmodule NativePathValue do\n def value, do: :{value}\nend\n"),
        )
        .unwrap();
    }
    std::fs::write(
        root.path().join("struo.star"),
        r#"mix_dependencies(
    name = "deps",
    srcs = ["mix.exs"],
)
"#,
    )
    .unwrap();
    std::fs::write(root.path().join("mix.exs"), format!("defmodule Root.Project do\n use Mix.Project\n def project, do: [app: :root, version: \"1.0.0\", deps: [{{:local, path: \"{declaration}\"}}]]\nend\n")).unwrap();
    let native = Command::new("elixir").current_dir(root.path())
        .args(["-e", &format!("path = Path.expand(\"{declaration}\"); unless path == Path.join(File.cwd!(), \"{}\") and File.regular?(Path.join(path, \"mix.exs\")), do: raise(path)", source.replace('\\', "\\\\"))])
        .output().unwrap();
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root.path())
            .args(["build", "deps"])
            .env("HEX_OFFLINE", "true")
            .env("XDG_CACHE_HOME", cache.path().join("cache"))
            .env("XDG_STATE_HOME", cache.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .output()
            .unwrap()
    };
    let output = build();
    if backslash {
        assert!(
            !output.status.success(),
            "Unix backslash selected another package"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("backslash"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    } else {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let probe = Command::new("elixir")
            .arg("-pa").arg(root.path().join(".struo/out/mix-local/mix/prod/lib/local/ebin"))
            .args(["-e", "unless NativePathValue.value() == :native, do: raise(inspect(NativePathValue.value()))"])
            .output().unwrap();
        assert!(
            probe.status.success(),
            "{}",
            String::from_utf8_lossy(&probe.stderr)
        );
        let manifest = root.path().join("mix.exs");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(manifest, text.replace(&declaration, "../")).unwrap();
        let escaped = build();
        assert!(
            !escaped.status.success(),
            "outside workspace source accepted"
        );
        assert!(
            String::from_utf8_lossy(&escaped.stderr).contains("escapes the Struo workspace"),
            "{}",
            String::from_utf8_lossy(&escaped.stderr)
        );
    }
    assert!(!root.path().join("mix.lock").exists());
}

#[test]
fn mix_rejects_literal_supporting_input_links() {
    check_supporting_input_links("", "support/marker");
}

#[test]
fn mix_rejects_wildcard_supporting_input_links() {
    check_supporting_input_links("", "support/m*");
}

#[test]
fn mix_child_package_rejects_literal_supporting_input_links() {
    check_supporting_input_links("app", "support/marker");
}

#[test]
fn mix_child_package_rejects_wildcard_supporting_input_links() {
    check_supporting_input_links("app", "support/m*");
}

fn declare_dependencies(workspace: &std::path::Path, package: &str, resolver_inputs: &str) {
    let targets = format!(
        "mix_dependencies(name = 'deps', srcs = ['mix.exs'], resolver_inputs = {resolver_inputs})"
    );
    let source = if package.is_empty() {
        targets
    } else {
        format!("directory({package:?}, lambda: {targets})")
    };
    std::fs::write(workspace.join("struo.star"), source + "\n").unwrap();
}

fn check_supporting_input_links(package: &str, pattern: &str) {
    let workspace = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = workspace.path().join(package);
    for directory in ["local/lib", "support"] {
        std::fs::create_dir_all(root.join(directory)).unwrap();
    }
    declare_dependencies(
        workspace.path(),
        package,
        &format!("['mix.exs', '{pattern}']"),
    );
    std::fs::write(root.join("mix.exs"), "defmodule Root.Project do\n use Mix.Project\n def project, do: [app: :root, version: \"1.0.0\", deps: [{:local, path: \"local\"}]]\nend\n").unwrap();
    std::fs::write(root.join("local/mix.exs"), "defmodule Local.Project do\n use Mix.Project\n def project, do: [app: :local, version: \"1.0.0\"]\nend\n").unwrap();
    std::fs::write(root.join("local/lib/value.ex"), "defmodule ContextValue do\n @value File.exists?(\"../support/marker\")\n def value, do: @value\nend\n").unwrap();
    std::fs::write(root.join("support/marker"), "regular").unwrap();
    std::fs::write(cache.path().join("external"), "outside workspace").unwrap();
    std::os::unix::fs::symlink(
        cache.path().join("external"),
        root.join("support/unselected"),
    )
    .unwrap();
    let target = if package.is_empty() {
        "deps"
    } else {
        "app/deps"
    };
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(workspace.path())
            .args(["build", target])
            .env("HEX_OFFLINE", "true")
            .env("XDG_CACHE_HOME", cache.path().join("cache"))
            .env("XDG_STATE_HOME", cache.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .output()
            .unwrap()
    };
    let control = build();
    assert!(
        control.status.success(),
        "unmatched link rejected: {}",
        String::from_utf8_lossy(&control.stderr)
    );
    let marker = root.join("support/marker");
    std::fs::remove_file(&marker).unwrap();
    for destination in [cache.path().join("external"), cache.path().join("absent")] {
        std::os::unix::fs::symlink(destination, &marker).unwrap();
        let rejected = build();
        assert!(
            !rejected.status.success(),
            "selected context link was silently omitted: {package}/{pattern}"
        );
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains("symlink"),
            "{}",
            String::from_utf8_lossy(&rejected.stderr)
        );
        std::fs::remove_file(&marker).unwrap();
    }
    std::fs::remove_file(root.join("support/unselected")).unwrap();
    std::fs::remove_dir(root.join("support")).unwrap();
    std::fs::create_dir(cache.path().join("external-directory")).unwrap();
    std::fs::write(
        cache.path().join("external-directory/marker"),
        "outside workspace",
    )
    .unwrap();
    std::os::unix::fs::symlink(
        cache.path().join("external-directory"),
        root.join("support"),
    )
    .unwrap();
    let rejected = build();
    assert!(
        !rejected.status.success(),
        "selected context link prefix was silently omitted"
    );
    let error = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        error.contains("symlink") || error.contains("resolves outside its owner package"),
        "{error}"
    );
}

#[allow(clippy::too_many_lines)]
fn check_compiler_projection(package: &str, source: &str, typed: bool) {
    let workspace = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = workspace.path().join(package);
    for directory in ["lib", "extra", "resources/deps"] {
        std::fs::create_dir_all(root.join(source).join(directory)).unwrap();
    }
    std::fs::write(
        root.join(source).join("resources/deps/excluded-sentinel"),
        "generated",
    )
    .unwrap();
    std::fs::write(root.join(source).join("resources/keep"), "included").unwrap();
    std::fs::create_dir_all(root.join("local_private")).unwrap();
    std::fs::write(
        root.join("local_private/unrelated-sentinel"),
        "not selected",
    )
    .unwrap();
    declare_dependencies(workspace.path(), package, "['mix.exs']");
    std::fs::write(root.join("mix.exs"), format!("defmodule Root.Project do\n use Mix.Project\n def project, do: [app: :root, version: \"1.0.0\", deps: [{{:local, path: \"{source}\"}}]]\nend\n")).unwrap();
    std::fs::write(root.join("marker"), "present").unwrap();
    let configuration = if typed {
        "review_mode: if(File.exists?(\"../marker\"), do: :native, else: \"native\")"
    } else {
        "elixirc_paths: if(File.exists?(\"../marker\"), do: [\"extra\"], else: [\"lib\"])"
    };
    std::fs::write(root.join(source).join("mix.exs"), format!("defmodule Local.Project do\n use Mix.Project\n def project, do: [app: :local, version: \"1.0.0\", {configuration}]\nend\n")).unwrap();
    for (directory, value) in [("lib", "projection"), ("extra", "native")] {
        let value = if typed {
            "Mix.Project.config()[:review_mode]".to_owned()
        } else {
            format!(":{value}")
        };
        std::fs::write(
            root.join(source).join(format!("{directory}/value.ex")),
            format!("defmodule ProjectionValue do\n @value {value}\n def value, do: @value\nend\n"),
        )
        .unwrap();
    }
    let target = if package.is_empty() {
        "deps"
    } else {
        "app/deps"
    };
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(workspace.path())
            .args(["build", target])
            .env("HEX_OFFLINE", "true")
            .env("XDG_CACHE_HOME", cache.path().join("cache"))
            .env("XDG_STATE_HOME", cache.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .output()
            .unwrap()
    };
    let rejected = build();
    assert!(
        !rejected.status.success(),
        "undeclared compiler configuration was accepted"
    );
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("resolver_inputs"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
    declare_dependencies(workspace.path(), package, "['mix.exs', 'marker']");
    for _ in 0..2 {
        let output = build();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let output = Command::new("elixir").arg("-pa")
            .arg(workspace.path().join(".struo/out").join(package).join("mix-local/mix/prod/lib/local/ebin"))
            .args(["-e", "unless ProjectionValue.value() == :native, do: raise(inspect(ProjectionValue.value()))"])
            .output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        for entry in walkdir::WalkDir::new(workspace.path().join(".struo")) {
            let entry = entry.unwrap();
            assert!(
                !["excluded-sentinel", "unrelated-sentinel"]
                    .iter()
                    .any(|name| entry.file_name() == *name),
                "unselected file entered projection: {}",
                entry.path().display()
            );
        }
        let keep = root.join(source).join("resources/keep");
        if keep.exists() {
            std::fs::remove_file(keep).unwrap();
        }
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn mix_path_sources_preserve_workspace_probes_and_selected_system_environment() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    for directory in ["local/lib", "shared/lib"] {
        std::fs::create_dir_all(root.path().join(directory)).unwrap();
    }
    std::fs::write(root.path().join(".env"), "REVIEW_FAKE_SECRET=sentinel").unwrap();
    std::fs::create_dir_all(cache.path().join("external")).unwrap();
    std::fs::write(cache.path().join("external/undeclared-sentinel"), "private").unwrap();
    std::os::unix::fs::symlink(
        cache.path().join("external"),
        root.path().join("unrelated-link"),
    )
    .unwrap();
    std::fs::create_dir_all(root.path().join("local/resources/deps")).unwrap();
    std::fs::write(root.path().join("local/resources/keep"), "included").unwrap();
    std::fs::write(
        root.path().join("local/resources/deps/excluded-sentinel"),
        "generated",
    )
    .unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        r#"mix_dependencies(
    name = "deps",
    srcs = ["mix.exs"],
    resolver_inputs = ["mix.exs", "mix.lock"],
)
"#,
    )
    .unwrap();
    std::fs::write(root.path().join("local/mix.exs"), r#"defmodule Local.Project do
  use Mix.Project
  def project do
    deps = if File.exists?("../shared/marker") and System.get_env("MIX_GRAPH_FEATURE") in ["1", "2"] and System.get_env("MIX_ENV") == "test" and is_nil(System.get_env("REVIEW_REMOVE")),
      do: [{:shared, path: Path.expand("../shared", __DIR__)}], else: []
    [app: :local_dep, version: "0.1.0", deps: deps]
  end
end
"#).unwrap();
    std::fs::write(root.path().join("local/lib/value.ex"), r#"defmodule LocalDep do
  @value if File.exists?("../shared/marker"),
    do: {Shared.value(), System.get_env("MIX_GRAPH_FEATURE"), File.read!("../shared/marker"), Mix.env(), System.get_env("MIX_ENV"), System.get_env("REVIEW_REMOVE")},
    else: {:missing, System.get_env("MIX_GRAPH_FEATURE"), Mix.env(), System.get_env("MIX_ENV"), System.get_env("REVIEW_REMOVE")}
  def value, do: @value
end
"#).unwrap();
    std::fs::write(root.path().join("shared/mix.exs"), "defmodule Shared.Project do\n use Mix.Project\n def project, do: [app: :shared, version: \"1.0.0\"]\nend\n").unwrap();
    std::fs::write(
        root.path().join("shared/lib/value.ex"),
        "defmodule Shared do\n def value, do: :shared\nend\n",
    )
    .unwrap();
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root.path())
            .args(["build", "deps"])
            .env("HEX_OFFLINE", "true")
            .env("REVIEW_REMOVE", "parent")
            .env("XDG_CACHE_HOME", cache.path().join("cache"))
            .env("XDG_STATE_HOME", cache.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .output()
            .unwrap()
    };
    let mut declared_context = false;
    for (feature, marker, reverse) in [
        ("1", Some("first"), false),
        ("1", Some("second"), false),
        ("1", Some("second"), true),
        ("2", Some("second"), true),
        ("2", None, true),
    ] {
        let active = format!(
            "{{:local_dep, path: \"local\", only: :prod, env: :prod, system_env: [{{\"MIX_GRAPH_FEATURE\", \"{feature}\"}}, {{\"MIX_ENV\", \"test\"}}, {{\"REVIEW_REMOVE\", nil}}]}}"
        );
        let inactive = "{:unused, path: \"local\", only: :dev, env: :dev}";
        let deps = if reverse {
            format!("{inactive}, {active}")
        } else {
            format!("{active}, {inactive}")
        };
        std::fs::write(root.path().join("mix.exs"), format!("defmodule Root.Project do\n use Mix.Project\n def project, do: [app: :root, version: \"1.0.0\", deps: [{deps}]]\nend\n")).unwrap();
        if let Some(marker) = marker {
            std::fs::write(root.path().join("shared/marker"), marker).unwrap();
            if reverse && root.path().join("local/resources/keep").exists() {
                std::fs::remove_file(root.path().join("local/resources/keep")).unwrap();
            }
        } else {
            std::fs::remove_file(root.path().join("shared/marker")).unwrap();
            std::fs::remove_dir_all(root.path().join(".struo/out/mix-shared")).unwrap();
        }
        if !declared_context {
            let rejected = build();
            assert!(
                !rejected.status.success(),
                "undeclared probe changed the graph without a diagnostic"
            );
            assert!(
                String::from_utf8_lossy(&rejected.stderr).contains("resolver_inputs"),
                "{}",
                String::from_utf8_lossy(&rejected.stderr)
            );
            std::fs::write(
                root.path().join("struo.star"),
                r#"mix_dependencies(
    name = "deps",
    srcs = ["mix.exs"],
    resolver_inputs = ["mix.exs", "mix.lock", "shared/marker", "shared/mix.exs"],
)
"#,
            )
            .unwrap();
            declared_context = true;
        }
        let output = build();
        assert!(
            output.status.success(),
            "feature={feature}, marker={marker:?}, reverse={reverse}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let expected = if let Some(marker) = marker {
            format!("{{:shared, \"{feature}\", \"{marker}\", :prod, \"test\", nil}}")
        } else {
            assert!(
                !root.path().join(".struo/out/mix-shared").exists(),
                "removed dependency was still scheduled"
            );
            format!("{{:missing, \"{feature}\", :prod, \"test\", nil}}")
        };
        let probe = Command::new("elixir")
            .arg("-pa")
            .arg(
                root.path()
                    .join(".struo/out/mix-local-dep/mix/prod/lib/local_dep/ebin"),
            )
            .args([
                "-e",
                &format!(
                    "unless LocalDep.value() == {expected}, do: raise(inspect(LocalDep.value()))"
                ),
            ])
            .output()
            .unwrap();
        assert!(
            probe.status.success(),
            "{}",
            String::from_utf8_lossy(&probe.stderr)
        );
        for entry in walkdir::WalkDir::new(root.path().join(".struo")) {
            let entry = entry.unwrap();
            assert!(
                ![".env", "undeclared-sentinel", "excluded-sentinel"]
                    .iter()
                    .any(|name| entry.file_name() == *name),
                "undeclared bytes entered Struo outputs: {}",
                entry.path().display()
            );
        }
        for path in [
            "deps",
            "_build",
            "local/_build",
            "shared/_build",
            "mix.lock",
            "local/mix.lock",
        ] {
            assert!(!root.path().join(path).exists(), "source mutation: {path}");
        }
    }
}

#[test]
fn mix_acquisition_rejects_untrusted_or_incompatible_inputs_without_source_mutation() {
    for failure in [
        "offline",
        "signature",
        "registry_identity",
        "checksum",
        "identity",
        "compile",
        "source_link",
        "isolation",
    ] {
        acquire_and_compile(
            !matches!(failure, "signature" | "registry_identity"),
            Some(failure),
        );
    }
}

#[allow(clippy::too_many_lines)]
fn acquire_and_compile(locked: bool, failure: Option<&str>) {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let fixture = Command::new("elixir")
        .args(["-e", r#"
Mix.start()
Mix.Local.append_archives()
Application.ensure_all_started(:hex)
[root, url, failure] = System.argv()
private = :public_key.generate_key({:rsa, 2048, 65537})
public = {:RSAPublicKey, elem(private, 2), elem(private, 3)}
pem = :public_key.pem_encode([:public_key.pem_entry_encode(:RSAPublicKey, public)])
Hex.Config.update_repos(%{"hexpm" => %{url: url, public_key: pem, auth_key: nil}})
signing_key = if failure == "signature", do: :public_key.generate_key({:rsa, 2048, 65537}), else: private
entries = for {name, module, manager} <- [{"fast_dep", "FastDep", "mix"}, {"slow_dep", "SlowDep", "mix"}, {"rebar_dep", "RebarDep", "rebar3"}, {"disabled_dep", "DisabledDep", "mix"}], into: %{} do
  transitive = failure == "demand" and name == "slow_dep"
  declarations = if transitive, do: [{:fast_dep, "~> 1.0"}], else: []
  manifest = "defmodule #{module}.Project do\n use Mix.Project\n def project, do: [app: :#{name}, version: \"1.0.0\", deps: #{inspect(declarations)}]\nend\n"
  environment = if transitive, do: "FastDep.value()", else: "Mix.env()"
  source = "defmodule #{module} do\n @environment #{environment}\n def value, do: @environment\nend\n"
  files = if manager == "mix" do
    [{"mix.exs", manifest}, {"lib/value.ex", source}]
  else
    [{"rebar.config", "{erl_opts, [debug_info]}.\n"},
     {"src/rebar_dep.app.src", "{application,rebar_dep,[{description,\"fixture\"},{vsn,\"1.0.0\"},{modules,[]},{applications,[kernel,stdlib]}]}.\n"},
     {"rebar.config.script", "ok = file:write_file(\"src/generated.erl\", <<\"-module(generated).\\n-export([value/0]).\\nvalue() -> from_config.\\n\">>), CONFIG.\n"}]
  end
  version = if failure == "identity" and name == "fast_dep", do: "1.1.0", else: "1.0.0"
  requirements = if transitive, do: [%{"name" => "fast_dep", "app" => "fast_dep", "requirement" => "~> 1.0", "optional" => false, "repository" => "hexpm"}], else: []
  result = Hex.Tar.create!(%{"name" => name, "version" => version, "build_tools" => [manager], "requirements" => requirements}, files, Path.join(root, name <> ".tar"))
  record_name = if failure == "registry_identity" and name == "fast_dep", do: "different", else: name
  dependencies = if transitive, do: [%{package: "fast_dep", app: "fast_dep", requirement: "~> 1.0", optional: false, repository: "hexpm"}], else: []
  record = :mix_hex_registry.build_package(%{repository: "hexpm", name: record_name, releases: [%{version: "1.0.0", inner_checksum: result.inner_checksum, outer_checksum: result.outer_checksum, dependencies: dependencies}]}, signing_key)
  File.write!(Path.join(root, name <> ".record"), record)
  lock_manager = if name == "fast_dep" and failure != "demand", do: :rebar3, else: String.to_atom(manager)
  outer = if failure == "checksum" and name == "fast_dep", do: String.duplicate("0", 64), else: Base.encode16(result.outer_checksum, case: :lower)
  children = if transitive, do: [{:fast_dep, "~> 1.0", [hex: :fast_dep, repo: "hexpm", optional: false]}], else: []
  {String.to_atom(name), {:hex, String.to_atom(name), "1.0.0", Base.encode16(result.inner_checksum, case: :lower), [lock_manager], children, "hexpm", outer}}
end
lock_entries = if failure == "legacy", do: Map.new(entries, fn {app, entry} -> {app, Tuple.delete_at(entry, 7)} end), else: entries
File.write!(Path.join(root, "mix.lock"), inspect(lock_entries, limit: :infinity))
File.write!(Path.join(root, "mix.exs"), "defmodule Root.Project do\n use Mix.Project\n def project, do: [app: :root, version: \"1.0.0\", deps: [{:fast_dep, \"~> 1.0\", env: :dev, manager: :mix}, {:slow_dep, \"~> 1.0\"}, {:rebar_dep, \"~> 1.0\"}, {:disabled_dep, \"~> 1.0\", compile: false}]]\nend\n")
if failure == "demand", do: File.write!(Path.join(root, "mix.exs"), String.replace(File.read!(Path.join(root, "mix.exs")), "{:fast_dep, \"~> 1.0\", env: :dev, manager: :mix}, ", ""))
if failure == "compile", do: File.write!(Path.join(root, "mix.exs"), String.replace(File.read!(Path.join(root, "mix.exs")), "compile: false", "compile: \"mix compile\""))
if failure in ["path", "path_rebar", "git", "git_rebar", "git_submodules", "source_link"] do
  File.mkdir_p!(Path.join(root, "local/lib"))
  File.write!(Path.join(root, "local/mix.exs"), "defmodule Local.Project do\n use Mix.Project\n def project, do: [app: :local_dep, version: \"0.1.0\", deps: [{:fast_dep, \"~> 1.0\", env: :dev, manager: :mix}]]\nend\n")
  File.write!(Path.join(root, "local/lib/value.ex"), "defmodule LocalDep do\n @value FastDep.value()\n def value, do: @value\nend\n")
  File.write!(Path.join(root, "mix.exs"), String.replace(File.read!(Path.join(root, "mix.exs")), "{:fast_dep, \"~> 1.0\", env: :dev, manager: :mix}", "{:local_dep, path: \"local\"}"))
  if failure == "source_link", do: File.ln_s!("../local", Path.join(root, "local/cycle"))
end
if failure == "path_rebar" do
  File.rm!(Path.join(root, "local/mix.exs"))
  File.rm_rf!(Path.join(root, "local/lib"))
  File.mkdir_p!(Path.join(root, "local/src"))
  File.write!(Path.join(root, "local/version.txt"), "0.1.0\n")
  File.write!(Path.join(root, "local/rebar.config.script"), "{ok, <<\"0.1.0\\n\">>} = file:read_file(\"version.txt\"), [{erl_opts, [{d, 'VERSION', from_script}]} | CONFIG].\n")
  File.write!(Path.join(root, "local/src/local_dep.app.src"), "{application, local_dep, [{vsn, \"0.1.0\"}, {description, \"fixture\"}, {modules, []}, {applications, [kernel, stdlib]}]}.\n")
  File.write!(Path.join(root, "local/src/local_dep.erl"), "-module(local_dep).\n-export([value/0, version/0]).\nvalue() -> ready.\nversion() -> ?VERSION.\n")
  File.write!(Path.join(root, "mix.exs"), String.replace(File.read!(Path.join(root, "mix.exs")), "{:local_dep, path: \"local\"}", "{:local_dep, path: \"local\", manager: :rebar3}, {:fast_dep, \"~> 1.0\", env: :dev, manager: :mix}"))
end
if failure == "isolation", do: File.write!(Path.join(root, "mix.exs"), String.replace(File.read!(Path.join(root, "mix.exs")), "env: :dev", "env: :dev, system_env: [{\"HOME\", \"/tmp\"}]"))
if failure in ["umbrella", "native_umbrella"] do
  for app <- ["first", "second"] do
    extra = if app == "first", do: "{:rebar_dep, \"~> 1.0\"}", else: "{:slow_dep, \"~> 1.0\"}, {:disabled_dep, \"~> 1.0\", compile: false}"
    extra = if failure == "native_umbrella", do: String.replace(extra, "compile: false", "compile: false, app: false"), else: extra
    deps = "[{:fast_dep, \"~> 1.0\", env: :dev, manager: :mix}, #{extra}]"
    File.mkdir_p!(Path.join(root, "apps/#{app}/lib"))
    File.write!(Path.join(root, "apps/#{app}/mix.exs"), "defmodule #{String.capitalize(app)}.Project do\n use Mix.Project\n def project, do: [app: :#{app}, version: \"1.0.0\", build_path: \"../../_build\", deps_path: \"../../deps\", lockfile: \"../../mix.lock\", deps: #{deps}]\nend\n")
    if failure == "native_umbrella" do
      File.write!(Path.join(root, "apps/#{app}/lib/value.ex"), "defmodule #{String.capitalize(app)} do\n @value FastDep.value()\n def value, do: @value\nend\n")
      File.mkdir_p!(Path.join(root, "apps/#{app}/test"))
      File.write!(Path.join(root, "apps/#{app}/test/test_helper.exs"), "ExUnit.start()\n")
      File.write!(Path.join(root, "apps/#{app}/test/value_test.exs"), "defmodule #{String.capitalize(app)}Test do\n use ExUnit.Case\n test \"native dependency\", do: assert(#{String.capitalize(app)}.value() == :dev)\nend\n")
    end
  end
  File.write!(Path.join(root, "mix.exs"), "defmodule Root.Project do\n use Mix.Project\n def project, do: [apps_path: \"apps\", version: \"1.0.0\"]\nend\n")
end
if failure == "native_project" do
  File.write!(Path.join(root, "mix.exs"), String.replace(File.read!(Path.join(root, "mix.exs")), "compile: false", "compile: false, app: false"))
  File.mkdir_p!(Path.join(root, "lib"))
  File.write!(Path.join(root, "lib/value.ex"), "defmodule Root do\n @value FastDep.value()\n def value, do: @value\nend\n")
  File.mkdir_p!(Path.join(root, "test"))
  File.write!(Path.join(root, "test/test_helper.exs"), "ExUnit.start()\n")
  File.write!(Path.join(root, "test/value_test.exs"), "defmodule RootTest do\n use ExUnit.Case\n test \"native dependency\", do: assert(Root.value() == :dev)\nend\n")
end
"#, "--"])
        .arg(root.path())
        .arg(format!("http://{address}"))
        .arg(failure.unwrap_or(""))
        .env("HEX_HOME", cache.path().join("hex"))
        .output()
        .unwrap();
    assert!(
        fixture.status.success(),
        "{}",
        String::from_utf8_lossy(&fixture.stderr)
    );
    let origin = cache.path().join("origin.git");
    let mut git_ref = String::new();
    if matches!(failure, Some("git" | "git_rebar" | "git_submodules")) {
        let source = root.path().join("local");
        if failure == Some("git_rebar") {
            std::fs::remove_file(source.join("mix.exs")).unwrap();
            std::fs::remove_dir_all(source.join("lib")).unwrap();
            std::fs::create_dir(source.join("src")).unwrap();
            std::fs::write(source.join("rebar.config.script"), "{ok, <<\"0.1.0\\n\">>} = file:read_file(\"../version.txt\"), ok = file:write_file(\"src/generated_version.erl\", <<\"-module(generated_version).\\n-export([value/0]).\\nvalue() -> from_script.\\n\">>), CONFIG.\n").unwrap();
            std::fs::write(source.join("src/local_dep.app.src"), "{application, local_dep, [{vsn, \"0.1.0\"}, {description, \"fixture\"}, {modules, []}, {applications, [kernel, stdlib]}]}.\n").unwrap();
            std::fs::write(
                source.join("src/local_dep.erl"),
                "-module(local_dep).\n-export([value/0]).\nvalue() -> ready.\n",
            )
            .unwrap();
        }
        let project = root.path().join("local-project");
        std::fs::rename(&source, &project).unwrap();
        std::fs::create_dir(&source).unwrap();
        std::fs::rename(project, source.join("app")).unwrap();
        std::fs::write(source.join("version.txt"), "0.1.0\n").unwrap();
        if failure == Some("git") {
            let manifest = source.join("app/mix.exs");
            let text = std::fs::read_to_string(&manifest).unwrap();
            std::fs::write(
                manifest,
                text.replace(
                    "version: \"0.1.0\"",
                    "version: String.trim(File.read!(\"../version.txt\"))",
                ),
            )
            .unwrap();
        }
        for arguments in [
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
            vec!["tag", "-a", "v1", "-m", "release"],
        ] {
            let mut command = Command::new("git");
            command
                .current_dir(&source)
                .args(&arguments)
                .env("GIT_COMMITTER_NAME", "Fixture")
                .env("GIT_COMMITTER_EMAIL", "fixture@example.com");
            let output = command.output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        if failure == Some("git_submodules") {
            let nested = root.path().join("submodule-work");
            std::fs::create_dir(&nested).unwrap();
            std::fs::write(nested.join("version.txt"), "0.1.0\n").unwrap();
            for args in [
                vec!["init", "--quiet"],
                vec!["add", "."],
                vec![
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=fixture@example.com",
                    "commit",
                    "--quiet",
                    "-m",
                    "nested",
                ],
            ] {
                let result = Command::new("git")
                    .current_dir(&nested)
                    .args(args)
                    .output()
                    .unwrap();
                assert!(result.status.success(), "{result:?}");
            }
            let nested_origin = cache.path().join("submodule.git");
            let result = Command::new("git")
                .args(["clone", "--quiet", "--bare"])
                .arg(&nested)
                .arg(&nested_origin)
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            let result = Command::new("git")
                .current_dir(&source)
                .args([
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "add",
                    "--quiet",
                ])
                .arg(format!(
                    "file://{}",
                    nested_origin.canonicalize().unwrap().display()
                ))
                .arg("vendor")
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            let manifest = source.join("app/mix.exs");
            let text = std::fs::read_to_string(&manifest).unwrap();
            std::fs::write(
                manifest,
                text.replace(
                    "version: \"0.1.0\"",
                    "version: String.trim(File.read!(\"../vendor/version.txt\"))",
                ),
            )
            .unwrap();
            let module = source.join("app/lib/value.ex");
            let text = std::fs::read_to_string(&module).unwrap();
            std::fs::write(module, text.replace("def value,", "@marker File.read!(\"../vendor/version.txt\")\n def marker, do: @marker\n def value,")).unwrap();
            for args in [
                vec!["add", "."],
                vec![
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=fixture@example.com",
                    "commit",
                    "--quiet",
                    "-m",
                    "submodule",
                ],
                vec![
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=fixture@example.com",
                    "tag",
                    "-f",
                    "v1",
                ],
            ] {
                let result = Command::new("git")
                    .current_dir(&source)
                    .args(args)
                    .output()
                    .unwrap();
                assert!(result.status.success(), "{result:?}");
            }
        }
        if failure == Some("git") {
            let revision = Command::new("git")
                .current_dir(&source)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap();
            assert!(revision.status.success());
            git_ref = String::from_utf8(revision.stdout)
                .unwrap()
                .trim()
                .to_uppercase();
        }
        let cloned = Command::new("git")
            .args(["clone", "--quiet", "--bare"])
            .arg(&source)
            .arg(&origin)
            .output()
            .unwrap();
        assert!(
            cloned.status.success(),
            "{}",
            String::from_utf8_lossy(&cloned.stderr)
        );
        let url = format!("file://{}", origin.canonicalize().unwrap().display());
        let remote = Command::new("git")
            .current_dir(&source)
            .args(["remote", "add", "origin", &url])
            .output()
            .unwrap();
        assert!(
            remote.status.success(),
            "{}",
            String::from_utf8_lossy(&remote.stderr)
        );
        let manifest = root.path().join("mix.exs");
        let text = std::fs::read_to_string(&manifest).unwrap();
        let extra = if failure == Some("git_rebar") {
            "}, {:fast_dep, \"~> 1.0\", env: :dev, manager: :mix"
        } else if failure == Some("git_submodules") {
            ", submodules: true"
        } else {
            ""
        };
        let selector = if git_ref.is_empty() {
            "tag: \"v1\"".to_owned()
        } else {
            format!("ref: \"{git_ref}\"")
        };
        std::fs::write(
            manifest,
            text.replace(
                "path: \"local\"",
                &format!("git: \"{url}\", {selector}, subdir: \"app\"{extra}"),
            ),
        )
        .unwrap();
    }
    let fixture_lock = std::fs::read_to_string(root.path().join("mix.lock")).unwrap();
    if !locked {
        std::fs::remove_file(root.path().join("mix.lock")).unwrap();
    }
    std::fs::write(
        root.path().join("struo.star"),
        r#"mix_dependencies(
    name = "deps",
    srcs = ["mix.exs"],
    resolver_inputs = ["mix.exs", "mix.lock"],
)
"#,
    )
    .unwrap();
    if failure == Some("umbrella") {
        std::fs::write(
            root.path().join("struo.star"),
            r#"mix_dependencies(
    name = "deps",
    srcs = ["mix.exs"],
    _mix_umbrella = True,
    resolver_inputs = ["mix.exs", "mix.lock", "apps/*/mix.exs"],
)
"#,
        )
        .unwrap();
    }
    let native = matches!(failure, Some("native_umbrella" | "native_project"));
    if native {
        std::fs::remove_file(root.path().join("struo.star")).unwrap();
        std::fs::create_dir(root.path().join(".git")).unwrap();
    }
    let server_root = root.path().to_path_buf();
    let finished = Arc::new(AtomicBool::new(false));
    let server_finished = finished.clone();
    let negative = failure.filter(|mode| {
        ![
            "path",
            "path_rebar",
            "git",
            "git_rebar",
            "git_submodules",
            "umbrella",
            "native_umbrella",
            "native_project",
            "legacy",
            "demand",
        ]
        .contains(mode)
    });
    let fast_env = if failure == Some("demand") {
        "prod"
    } else {
        "dev"
    };
    let delay_slow = negative.is_none();
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(45);
        let mut workers = Vec::new();
        while !server_finished.load(Ordering::Acquire) {
            let (mut stream, _) = match listener.accept() {
                Ok(connection) => connection,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "build did not finish");
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(error) => panic!("mirror accept failed: {error}"),
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let directory = server_root.clone();
            let cancelled = server_finished.clone();
            workers.push(std::thread::spawn(move || {
                let mut request = [0; 4096];
                let count = match stream.read(&mut request) {
                    Ok(count) => count,
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        return false;
                    }
                    Err(error) => panic!("mirror request failed: {error}"),
                };
                if count == 0 {
                    return false;
                }
                let request = String::from_utf8_lossy(&request[..count]);
                let slow = request.contains("slow_dep");
                let registry = request.contains("/packages/");
                if delay_slow && slow && !registry {
                    let prefix = if native { "mix-dev" } else { "mix" };
                    let beam = directory.join(format!(
                        ".struo/out/{prefix}-fast-dep/mix/{fast_env}/lib/fast_dep/ebin/Elixir.FastDep.beam",
                    ));
                    while !beam.is_file() {
                        if cancelled.load(Ordering::Acquire) {
                            return false;
                        }
                        assert!(
                            Instant::now() < deadline,
                            "fast compilation waited for the unrelated fetch"
                        );
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                let name = ["fast_dep", "slow_dep", "rebar_dep", "disabled_dep"]
                    .into_iter()
                    .find(|name| request.contains(name))
                    .unwrap_or_else(|| panic!("unexpected mirror request: {request:?}"));
                let extension = if registry { "record" } else { "tar" };
                let body = std::fs::read(directory.join(format!("{name}.{extension}"))).unwrap();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
                true
            }));
        }
        let mut requests = 0;
        for worker in workers {
            requests += usize::from(worker.join().unwrap());
        }
        requests
    });
    let before = std::fs::read(root.path().join("mix.lock")).ok();
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(root.path())
        .args(if native {
            vec!["build"]
        } else {
            vec!["build", "deps"]
        })
        .env("HEX_MIRROR_URL", format!("http://{address}"))
        .env("HEX_HOME", cache.path().join("hex"))
        .env(
            "HEX_OFFLINE",
            if failure == Some("offline") {
                "true"
            } else {
                "false"
            },
        )
        .env("XDG_CACHE_HOME", cache.path().join("cache"))
        .env("XDG_STATE_HOME", cache.path().join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .output()
        .unwrap();
    let native_test = native.then(|| {
        [
            vec!["test", "--jobs", "1"],
            vec!["build", "mix_dependencies_prod"],
        ]
        .map(|args| {
            Command::new(env!("CARGO_BIN_EXE_struo"))
                .current_dir(root.path())
                .args(args)
                .env("HEX_MIRROR_URL", format!("http://{address}"))
                .env("HEX_HOME", cache.path().join("hex"))
                .env("HEX_OFFLINE", "false")
                .env("XDG_CACHE_HOME", cache.path().join("cache"))
                .env("XDG_STATE_HOME", cache.path().join("state"))
                .env("STRUO_CHANGE_TRACKER", "0")
                .env("STRUO_CACHE_PROVIDER", "local")
                .output()
                .unwrap()
        })
    });
    finished.store(true, Ordering::Release);
    let requests = server.join().unwrap();
    assert_eq!(std::fs::read(root.path().join("mix.lock")).ok(), before);
    if let Some(failure) = negative {
        let diagnostic = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.status.success(), "{failure} unexpectedly succeeded");
        let expected = match failure {
            "offline" => "download",
            "signature" => "signature",
            "registry_identity" => "bad_repo_name",
            "checksum" => "checksum",
            "identity" => "identity disagrees",
            "compile" => "unsupported custom compile",
            "source_link" => "symbolic links",
            "isolation" => "execution isolation",
            _ => unreachable!(),
        };
        assert!(
            diagnostic.to_lowercase().contains(expected),
            "{failure}: {diagnostic}"
        );
        if matches!(failure, "offline" | "compile" | "source_link" | "isolation") {
            assert_eq!(requests, 0);
        }
        assert!(!root
            .path()
            .join(".struo/out/mix-fast-dep/mix/dev/lib/fast_dep/ebin/Elixir.FastDep.beam")
            .exists());
        return;
    }
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if native {
        for native_test in native_test.unwrap() {
            assert!(native_test.status.success(), "{native_test:?}");
        }
        for args in [
            vec!["test"],
            vec![
                "test",
                "--changed-path",
                if failure == Some("native_umbrella") {
                    "apps/first/lib/value.ex"
                } else {
                    "lib/value.ex"
                },
            ],
        ] {
            let result = Command::new(env!("CARGO_BIN_EXE_struo"))
                .current_dir(root.path())
                .args(["--format", "json"])
                .args(&args)
                .args(["--jobs", "1"])
                .env("HEX_MIRROR_URL", format!("http://{address}"))
                .env("HEX_HOME", cache.path().join("hex"))
                .env("HEX_OFFLINE", "true")
                .env("XDG_CACHE_HOME", cache.path().join("cache"))
                .env("XDG_STATE_HOME", cache.path().join("state"))
                .env("STRUO_CHANGE_TRACKER", "0")
                .env("STRUO_CACHE_PROVIDER", "local")
                .output()
                .unwrap();
            assert!(result.status.success(), "{args:?}: {result:?}");
            let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
            let runs = value["runs"].as_array().unwrap();
            assert_eq!(
                runs.len(),
                if failure == Some("native_umbrella") {
                    2
                } else {
                    1
                },
                "uncached declaration authority must not exclude either test: {value}"
            );
            for run in runs {
                assert_eq!(run["results"]["summary"]["passed"], 1, "{value}");
            }
        }
        assert!(!root.path().join("mix.lock").exists());
        assert!(!root.path().join("struo.star").exists());
        assert!(!root.path().join("deps").exists());
        return;
    }
    assert_eq!(
        requests,
        if locked && failure != Some("legacy") {
            3
        } else {
            7
        }
    );
    if !locked {
        let proposed_path = root.path().join(".struo/out/mix-resolved/mix.lock");
        let proposed = std::fs::read_to_string(&proposed_path).unwrap();
        let proposal: serde_json::Value = serde_json::from_slice(
            &std::fs::read(
                root.path()
                    .join(".struo/out/mix-resolved/source-update.json"),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            proposal["updates"],
            serde_json::json!([{
                "destination": "mix.lock", "expected": {"kind": "absent"},
                "change": {"kind": "output", "path": "mix.lock", "digest": blake3::hash(proposed.as_bytes()).to_hex().to_string()}
            }])
        );
        for path in ["mix.exs", "struo.star"] {
            let digest = hex::encode(sha2::Sha256::digest(
                std::fs::read(root.path().join(path)).unwrap(),
            ));
            assert!(proposal["reads"]
                .as_array()
                .unwrap()
                .iter()
                .any(|read| read["path"] == path
                    && read["expected"]
                        == serde_json::json!({"kind": "sha256", "digest": digest})));
        }
        let native = Command::new("elixir")
            .args([
                "-e",
                r"
Mix.start()
[path, expected_text] = System.argv()
lock = Mix.Dep.Lock.read(path)
{expected, _} = Code.eval_string(expected_text)
true = Enum.sort(Map.keys(lock)) == Enum.sort(Map.keys(expected))
Enum.each(lock, fn {app, {:hex, package, version, inner, managers, children, repository, outer}} ->
  {:hex, ^package, ^version, ^inner, _, ^children, ^repository, ^outer} = Map.fetch!(expected, app)
  true = is_nil(managers) or is_list(managers)
end)
",
                "--",
            ])
            .arg(&proposed_path)
            .arg(&fixture_lock)
            .output()
            .unwrap();
        assert!(
            native.status.success(),
            "native Mix rejected proposed lock: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(std::fs::read_to_string(proposed_path).unwrap(), proposed);
    }
    assert!(!root.path().join("deps").exists());
    for (app, env) in [
        ("fast-dep", fast_env),
        ("slow-dep", "prod"),
        ("rebar-dep", "prod"),
    ] {
        assert!(root
            .path()
            .join(format!(
                ".struo/out/mix-{app}/mix/{env}/lib/{}",
                app.replace('-', "_")
            ))
            .is_dir());
    }
    assert!(!root.path().join(".struo/out/mix-disabled-dep").exists());
    assert!(!root
        .path()
        .join(".struo/out/mix-rebar-dep-source/source/src/generated.erl")
        .exists());
    assert!(root
        .path()
        .join(".struo/out/mix-rebar-dep/mix/prod/lib/rebar_dep/ebin/generated.beam")
        .is_file());
    let verify_local_output = || {
        if !matches!(
            failure,
            Some("path" | "path_rebar" | "git" | "git_rebar" | "git_submodules")
        ) {
            return;
        }
        let probe = Command::new("elixir")
            .arg("-pa")
            .arg(
                root.path()
                    .join(".struo/out/mix-local-dep/mix/prod/lib/local_dep/ebin"),
            )
            .args([
                "-e",
                if failure == Some("path_rebar") {
                    "unless :local_dep.value() == :ready and :local_dep.version() == :from_script, do: raise(\"wrong local Rebar source or config script\")"
                } else if failure == Some("git_rebar") {
                    "unless :local_dep.value() == :ready and :generated_version.value() == :from_script, do: raise(\"wrong Rebar source or config script\")"
                } else if failure == Some("git_submodules") {
                    "unless LocalDep.value() == :dev and LocalDep.marker() == \"0.1.0\\n\", do: raise(\"wrong submodule source\")"
                } else {
                    "unless LocalDep.value() == :dev, do: raise(\"wrong dependency environment\")"
                },
            ])
            .output()
            .unwrap();
        assert!(
            probe.status.success(),
            "{}",
            String::from_utf8_lossy(&probe.stderr)
        );
        assert!(!root.path().join("local/_build").exists());
        assert!(!root.path().join("local/mix.lock").exists());
    };
    verify_local_output();
    let proposed_before = std::fs::read(root.path().join(".struo/out/mix-resolved/mix.lock")).ok();
    if matches!(failure, Some("git" | "git_rebar" | "git_submodules")) {
        let native = Command::new("elixir")
            .args([
                "-e",
                r#"
Mix.start()
[lockfile, checkout, url, revision, submodules] = System.argv()
entry = Mix.Dep.Lock.read(lockfile) |> Map.fetch!(:local_dep)
selector = if revision == "", do: [tag: "v1"], else: [ref: revision]
options = Mix.SCM.Git.accepts_options(:local_dep, selector ++ [git: url, subdir: "app", dest: checkout, submodules: submodules == "true"])
:ok = Mix.SCM.Git.lock_status(Keyword.put(options, :lock, entry))
"#,
                "--",
            ])
            .arg(root.path().join(".struo/out/mix-resolved/mix.lock"))
            .arg(root.path().join("local"))
            .arg(format!(
                "file://{}",
                origin.canonicalize().unwrap().display()
            ))
            .arg(&git_ref)
            .arg(if failure == Some("git_submodules") { "true" } else { "false" })
            .output()
            .unwrap();
        assert!(
            native.status.success(),
            "native Mix rejected generated Git lock: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        std::fs::remove_dir_all(origin).unwrap();
        if failure == Some("git_submodules") {
            std::fs::remove_dir_all(cache.path().join("submodule.git")).unwrap();
        }
    }
    std::fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
    let replay = Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(root.path())
        .args(["build", "deps"])
        .env("HEX_MIRROR_URL", format!("http://{address}"))
        .env("HEX_HOME", cache.path().join("hex"))
        .env("HEX_OFFLINE", "true")
        .env("XDG_CACHE_HOME", cache.path().join("cache"))
        .env("XDG_STATE_HOME", cache.path().join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .output()
        .unwrap();
    assert!(
        replay.status.success(),
        "offline replay: {}\n{}",
        String::from_utf8_lossy(&replay.stdout),
        String::from_utf8_lossy(&replay.stderr)
    );
    assert!(root
        .path()
        .join(format!(
            ".struo/out/mix-fast-dep/mix/{fast_env}/lib/fast_dep/ebin/Elixir.FastDep.beam"
        ))
        .is_file());
    verify_local_output();
    assert_eq!(std::fs::read(root.path().join("mix.lock")).ok(), before);
    if let Some(proposed_before) = proposed_before {
        assert_eq!(
            std::fs::read(root.path().join(".struo/out/mix-resolved/mix.lock")).unwrap(),
            proposed_before
        );
    }
    if !locked {
        let manifest = std::fs::read_to_string(root.path().join("struo.star")).unwrap();
        std::fs::write(
            root.path().join("struo.star"),
            manifest.replace(
                "name = \"deps\",",
                "name = \"deps\",\n    metadata_refresh = \"next\",",
            ),
        )
        .unwrap();
        let miss = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root.path())
            .args(["build", "deps"])
            .env("HEX_MIRROR_URL", format!("http://{address}"))
            .env("HEX_HOME", cache.path().join("hex"))
            .env("HEX_OFFLINE", "true")
            .env("XDG_CACHE_HOME", cache.path().join("cache"))
            .env("XDG_STATE_HOME", cache.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .output()
            .unwrap();
        assert!(
            !miss.status.success(),
            "new observation reused old metadata"
        );
        let diagnostic = String::from_utf8_lossy(&miss.stderr);
        assert!(diagnostic.contains("cache_only = false"), "{diagnostic}");
        assert!(!root.path().join("mix.lock").exists());
    }
}
