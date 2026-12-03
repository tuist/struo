use super::{read_script, reader, value};
use std::{process::Command, time::Instant};

#[test]
fn owned_mix_limits_stop_infinite_evaluation_and_heap_growth() {
    let temp = tempfile::tempdir().unwrap();
    let script = reader("_mix_manifest_reader_source", false);
    for (expression, expected) in [
        (
            "spawn(fn -> Process.sleep(:infinity) end); Process.sleep(:infinity)",
            124,
        ),
        ("List.duplicate(:payload, 30_000_000)", 125),
    ] {
        std::fs::write(temp.path().join("mix.exs"), format!("defmodule Bounded.Project do\n use Mix.Project\n def project do\n {expression}\n end\nend\n")).unwrap();
        let started = Instant::now();
        let output = read_script(temp.path(), &script);
        assert_eq!(
            output.status.code(),
            Some(expected),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(started.elapsed().as_secs() < 40);
        let diagnostic = if expected == 124 {
            "mix.evaluation_timeout"
        } else {
            "mix.evaluation_memory_limit"
        };
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(diagnostic),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn owned_rebar_script_and_declarations_match_native_mix_adapter() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(
        root.join("src/demo.app.src"),
        "{application, demo, [{vsn, \"1.2.0\"}]}.\n",
    )
    .unwrap();
    std::fs::write(root.join("rebar.config"), "{erl_opts, [debug_info]}.\n").unwrap();
    std::fs::write(
        root.join("rebar.config.script"),
        r#"
CONFIG ++ [{deps, [{parent, "~> 1.0", {pkg, aliased}},
                  {git_source, {git, "https://example.invalid/repo", {tag, "v1"}}},
                  {git_empty, {git, "https://example.invalid/empty", ""}},
                  {git_head, {git, "https://example.invalid/head", <<>>}},
                  child]}].
"#,
    )
    .unwrap();
    let read = |oracle| {
        value(
            &Command::new("elixir")
                .args([
                    "-e",
                    &reader("_mix_manifest_reader_source", oracle),
                    "--",
                    "mix.exs",
                    "mix.lock",
                    "prod",
                ])
                .env("ERL_FLAGS", "+S 2:2")
                .env("MIX_TARGET", "host")
                .env("STRUO_MIX_SOURCE_APP", "demo")
                .env("STRUO_MIX_SOURCE_MANAGER", "rebar3")
                .current_dir(root)
                .output()
                .unwrap(),
        )
    };
    assert_eq!(read(false), read(true));
}
