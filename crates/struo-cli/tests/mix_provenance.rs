#![cfg(unix)]

use std::process::Command;

#[test]
fn mix_tracks_binary_resolver_inputs_across_warm_builds_and_deletion() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("local/lib")).unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        r#"mix_dependencies(
    name = "deps",
    srcs = ["mix.exs"],
    resolver_inputs = ["mix.exs", "support.bin"],
)
"#,
    )
    .unwrap();
    std::fs::write(root.path().join("mix.exs"), "defmodule Root.Project do\n use Mix.Project\n def project, do: [app: :root, version: \"1.0.0\", deps: [{:local, path: \"local\"}]]\nend\n").unwrap();
    std::fs::write(root.path().join("local/mix.exs"), "defmodule Local.Project do\n use Mix.Project\n def project, do: [app: :local, version: \"1.0.0\", binary_context: File.read!(\"../support.bin\")]\nend\n").unwrap();
    std::fs::write(root.path().join("local/lib/value.ex"), "defmodule BinaryContext do\n @value Mix.Project.config()[:binary_context]\n def value, do: @value\nend\n").unwrap();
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
    for bytes in [[255, 1], [255, 1], [254, 2]] {
        std::fs::write(root.path().join("support.bin"), bytes).unwrap();
        let output = build();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let probe = Command::new("elixir")
            .arg("-pa").arg(root.path().join(".struo/out/mix-local/mix/prod/lib/local/ebin"))
            .args(["-e", &format!("unless BinaryContext.value() == <<{}, {}>>, do: raise(inspect(BinaryContext.value()))", bytes[0], bytes[1])])
            .output().unwrap();
        assert!(
            probe.status.success(),
            "{}",
            String::from_utf8_lossy(&probe.stderr)
        );
    }
    std::fs::remove_file(root.path().join("support.bin")).unwrap();
    let deleted = build();
    assert!(
        !deleted.status.success(),
        "deleted binary input reused cached manifest or bytecode"
    );
    let diagnostic = String::from_utf8_lossy(&deleted.stderr);
    assert!(
        diagnostic.contains("support.bin") && diagnostic.contains("no such file"),
        "{diagnostic}"
    );
    assert!(!root.path().join("mix.lock").exists());
    assert!(!root.path().join("local/_build").exists());
}
