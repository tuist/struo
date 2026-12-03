use super::{all_prelude_source, eval_prelude_string_function_in, resolve};
use serde_json::{json, Value};
use std::{path::Path, process::Command, time::Instant};

#[path = "mix_owned_limits.rs"]
mod limits;

fn source(function: &str) -> String {
    eval_prelude_string_function_in(all_prelude_source(), function, "()").unwrap()
}

fn reader(function: &str, oracle: bool) -> String {
    let owned = source("_mix_owned_evaluator_source");
    let script = source(function);
    if oracle {
        script.replacen(
            &owned,
            r#"
Mix.start()
defmodule StruoOwnedMix.Loader do
  def project(manifest, environment) do
    Mix.env(environment)
    Mix.Project.in_project(:"struo_oracle_#{environment}", Path.dirname(manifest), [env: environment], fn _ ->
      config = Mix.Project.config()
      Process.put(:oracle_apps_paths, Mix.Project.apps_paths(config) || %{})
      config
    end)
  end
  def apps_paths(_, _), do: Process.get(:oracle_apps_paths)
  def lock(path), do: Mix.Dep.Lock.read(path)
  def rebar_config, do: Mix.Rebar.load_config(".")
  def rebar_dependency(dep), do: Mix.Rebar.deps(deps: [dep]) |> hd()
end
"#,
            1,
        )
    } else {
        script.replacen(&owned, &format!("{owned}\nif function_exported?(Mix.Project, :config, 0) or Code.ensure_loaded?(Mix.Dep.Loader) or Code.ensure_loaded?(Mix.Rebar), do: raise(\"native Mix loader available\")\n"), 1)
    }
}

fn read(root: &Path, oracle: bool) -> std::process::Output {
    read_script(root, &reader("_mix_manifest_reader_source", oracle))
}

fn read_script(root: &Path, script: &str) -> std::process::Output {
    Command::new("elixir")
        .args([
            "-e", script, "--", "mix.exs", "mix.lock", "dev", "test", "prod",
        ])
        .env("ERL_FLAGS", "+S 2:2")
        .env("MIX_TARGET", "host")
        .env("OWNED_VERSION", "3.2.1")
        .env("MIX_HOME", root.join("empty-mix"))
        .env("MIX_ARCHIVES", root.join("empty-archives"))
        .env("HEX_OFFLINE", "true")
        .current_dir(root)
        .output()
        .unwrap()
}

fn value(output: &std::process::Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
#[allow(clippy::too_many_lines)]
fn owned_mix_dynamic_configuration_matches_native_without_native_loader() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::write(root.join("version"), "9.4.0\n").unwrap();
    std::fs::write(root.join("helper.exs"), "defmodule Helper do\n def paths(:test), do: [\"lib\", \"support\"]\n def paths(_), do: [\"lib\"]\nend\n").unwrap();
    std::fs::write(
        root.join("mix.exs"),
        r#"
Code.require_file("helper.exs", __DIR__)
Process.put(:declaration_phase, :before_project)
defmodule Mix.Tasks.Custom do
  use Mix.Task
  @shortdoc "A task declared, never executed, while loading"
  @recursive true
  def run(_), do: raise("task executed during graph loading")
end
defmodule Mix.Tasks.Compile.Custom do
  use Mix.Task.Compiler
  @requirements ["loadpaths"]
  @impl true
  def run(_), do: raise("compiler executed during graph loading")
  @impl true
  def manifests, do: ["custom.manifest"]
end
defmodule Dynamic.Project do
  use Mix.Project
  @environment Mix.env()
  @version File.read!(Path.join(__DIR__, "version")) |> String.trim()
  def project do
    [app: :dynamic, version: @version, environment: @environment,
     selected: System.fetch_env!("OWNED_VERSION"), target: Mix.target(),
     declaration_phase: Process.get(:declaration_phase),
     spawned_env: Task.async(fn -> Mix.env() end) |> Task.await(),
     compilers: [:custom] ++ Mix.compilers(), native_atom: Mix.SCM.Path,
     task_attributes: Mix.Tasks.Custom.__info__(:attributes),
     compiler_attributes: Mix.Tasks.Compile.Custom.__info__(:attributes),
     elixirc_paths: Helper.paths(@environment), lockfile: "../../mix.lock",
     config_path: "../../config/config.exs", deps: deps()]
  end
  defp deps do
    [{:local, path: "../local", only: [:dev, :test], system_env: [{"MODE", "a"}]},
     {:platform, "~> 2.0", targets: :host, optional: true},
     {:sibling, in_umbrella: true}, {:git_source, git: "https://example.invalid/a", tag: "v1"}]
  end
end
Process.put(:declaration_phase, :after_project)
"#,
    )
    .unwrap();
    assert_eq!(value(&read(root, false)), value(&read(root, true)));
    let workspace = |oracle| {
        value(
            &Command::new("elixir")
                .args([
                    "-e",
                    &reader("_mix_workspace_metadata_source", oracle),
                    "--",
                    root.to_str().unwrap(),
                    "dev",
                ])
                .env("ERL_FLAGS", "+S 2:2")
                .env("OWNED_VERSION", "3.2.1")
                .env("MIX_TARGET", "host")
                .current_dir(root)
                .output()
                .unwrap(),
        )
    };
    let metadata = workspace(false);
    assert_eq!(metadata, workspace(true));
    assert_eq!(metadata["test"]["elixirc_paths"], json!(["lib", "support"]));
    assert_eq!(metadata["test"]["lockfile"], "../../mix.lock");
    assert_eq!(
        metadata["test"]["deps"][2]["path"],
        root.parent().unwrap().join("sibling").to_str().unwrap()
    );
    assert_eq!(metadata["test"]["deps"][2]["env"], "test");
    std::fs::write(
        root.join("mix.exs"),
        r#"
defmodule Umbrella.Project do
  use Mix.Project
  def project, do: [apps_path: "components", apps: [:selected], deps: []]
end
"#,
    )
    .unwrap();
    for app in ["selected", "unselected"] {
        let directory = root.join("components").join(app);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("mix.exs"), "not evaluated by apps_paths").unwrap();
    }
    let owned = value(&read(root, false));
    assert_eq!(owned, value(&read(root, true)));
    assert_eq!(
        owned["environments"]["test"]["apps_paths"],
        json!({"selected": "components/selected"})
    );
    let metadata = workspace(false);
    assert_eq!(metadata, workspace(true));
    assert_eq!(metadata["prod"]["apps"], json!(["selected"]));
    let lower = |metadata: &Value| {
        let prelude = format!("{}\ndef _mix_workspace_metadata(ctx):\n    return json_decode({})\ndef host_command(*args, **kwargs):\n    fail(\"Native loading must not run while lowering owned metadata\")\n", all_prelude_source(), serde_json::to_string(&metadata.to_string()).unwrap());
        let context =
            json!({"label": {"package": "", "name": "mix", "id": "mix"}, "attrs": {}, "files": {}});
        let call = format!(
            "(mix_workspace[\"resolver\"](json_decode({})))",
            serde_json::to_string(&context.to_string()).unwrap()
        );
        let store = struo_frontend::analysis::AnalysisStore::new(
            root.to_owned(),
            String::new(),
            String::new(),
        );
        struo_frontend::analysis::with_active_store(store, || {
            eval_prelude_string_function_in(prelude, "_json_encode", &call)
        })
        .1
    };
    let selected: Value = serde_json::from_str(&lower(&metadata).unwrap()).unwrap();
    assert_eq!(selected["roots"], json!(["components/selected/mix"]));
    let mut all = metadata.clone();
    for values in all.as_object_mut().unwrap().values_mut() {
        values["apps"] = Value::Null;
    }
    let all_lowered: Value = serde_json::from_str(&lower(&all).unwrap()).unwrap();
    assert_eq!(
        all_lowered["roots"],
        json!(["components/selected/mix", "components/unselected/mix"])
    );
    let mut empty = metadata.clone();
    for values in empty.as_object_mut().unwrap().values_mut() {
        values["apps"] = json!([]);
    }
    let empty_lowered: Value = serde_json::from_str(&lower(&empty).unwrap()).unwrap();
    assert_eq!(empty_lowered["roots"], json!([]));
    all["test"]["apps"] = json!(["selected"]);
    assert!(lower(&all)
        .unwrap_err()
        .contains("mix_umbrella_selection_unsupported"));
}

#[test]
fn owned_mix_quoted_data_helpers_and_exception_semantics_match_native() {
    let cases = [
        (
            "quoted data",
            r#"
defmodule Quote.Project do
  use Mix.Project
  def project do
    quoted = quote do: use Mix.Project
    deps = if Macro.to_string(quoted) == "use Mix.Project", do: [{:actual, path: "../actual"}], else: []
    [app: :quote_project, version: "1.0.0", deps: deps]
  end
end
"#,
        ),
        (
            "helper lifetime",
            r#"
unless Code.ensure_loaded?(Memoized.Paths) do
  defmodule Memoized.Paths do
    @env Mix.env()
    def dep, do: if(@env == :dev, do: :development, else: :other)
  end
end
Code.require_file("helper.exs", __DIR__)
defmodule Lifetime.Project do
  use Mix.Project
  def project, do: [app: :lifetime, version: "1.0.0", deps: [{Memoized.Paths.dep(), path: "../local"}, {Required.Paths.dep(), path: "../required"}]]
end
"#,
        ),
        (
            "exception type",
            r#"
defmodule Raise.Project do
  use Mix.Project
  def project do
    deps = try do
      Mix.raise("choose local alternative")
    rescue
      error in Mix.Error ->
        if error.message == "choose local alternative" and error.mix == 1,
          do: [{:local_alternative, path: "../local_alternative"}], else: []
      RuntimeError -> []
    end
    [app: :raise_project, version: "1.0.0", deps: deps]
  end
end
"#,
        ),
        (
            "nested tasks",
            r#"
Code.require_file("task.exs", __DIR__)
defmodule Helper.Project do
  use Mix.Project
  def project, do: [app: :helper, version: "1.0.0", tasks: Mix.Tasks.ReviewHelper.__info__(:attributes), compiler: Mix.Tasks.Compile.ReviewHelper.__info__(:attributes)]
end
"#,
        ),
    ];
    let mut failures = Vec::new();
    for (name, manifest) in cases {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(root.join("mix.exs"), manifest).unwrap();
        std::fs::write(root.join("helper.exs"), "defmodule Required.Paths do\n @env Mix.env()\n def dep, do: if(@env == :dev, do: :required_dev, else: :required_other)\nend\n").unwrap();
        std::fs::write(root.join("task.exs"), "defmodule Mix.Tasks.ReviewHelper do\n use Mix.Task\n @shortdoc \"Nested task\"\n def run(_), do: raise(\"must not execute\")\nend\ndefmodule Mix.Tasks.Compile.ReviewHelper do\n use Mix.Task.Compiler\n @requirements [\"loadpaths\"]\n def run(_), do: raise(\"must not execute\")\nend\n").unwrap();
        let native = value(&read(root, true));
        let owned = read(root, false);
        if !owned.status.success()
            || serde_json::from_slice::<Value>(&owned.stdout).ok().as_ref() != Some(&native)
        {
            failures.push(format!(
                "{name}: {}",
                String::from_utf8_lossy(&owned.stderr)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn owned_mix_rejects_native_apis_and_executable_locks_without_fallback() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for call in [
        "Mix.Project.config()",
        "apply(Module.concat([Mix, Project]), :config, [])",
        "Mix.Task.run(\"deps.get\")",
        "(Code.prepend_path(Path.expand(\"../mix/ebin\", to_string(:code.lib_dir(:elixir)))); Code.ensure_loaded!(Mix.Dep.Loader); [app: :unsafe, version: \"1.0.0\"])",
        "(Code.compile_string(\"defmodule Mix.Rebar do def deps(_), do: [] end\"); [app: :unsafe, version: \"1.0.0\", deps: Mix.Rebar.deps([])])",
        "(Code.compile_string(\"defmodule Mix.Project do def config, do: [app: :unsafe, version: \\\"1.0.0\\\"] end\"); Mix.Project.config())",
    ] {
        std::fs::write(root.join("mix.exs"), format!("defmodule Unsupported.Project do\n use Mix.Project\n def project, do: {call}\nend\n")).unwrap();
        let output = read(root, false);
        assert!(!output.status.success(), "{call} silently succeeded");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("mix.unsupported_api"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    std::fs::write(root.join("mix.exs"), "defmodule Safe.Project do\n use Mix.Project\n def project, do: [app: :safe, version: \"1.0.0\"]\nend\n").unwrap();
    std::fs::write(
        root.join("mix.lock"),
        "File.write!(\"lock-was-executed\", \"bad\"); %{}\n",
    )
    .unwrap();
    let output = read(root, false);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("mix.unsupported_lock"));
    assert!(!root.join("lock-was-executed").exists());
}

#[test]
fn owned_mix_pinned_decimal_configuration_and_complete_closure_match_native() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/native_graphs/mix/decimal-2.3.0");
    let owned_script = reader("_mix_manifest_reader_source", false);
    let native_script = reader("_mix_manifest_reader_source", true);
    let start = Instant::now();
    let owned = value(&read_script(&root, &owned_script));
    eprintln!(
        "Decimal owned evaluator first process: {:?}",
        start.elapsed()
    );
    let start = Instant::now();
    assert_eq!(owned, value(&read_script(&root, &owned_script)));
    eprintln!(
        "Decimal owned evaluator repeat process: {:?}",
        start.elapsed()
    );
    let start = Instant::now();
    assert_eq!(owned, value(&read_script(&root, &native_script)));
    eprintln!("Decimal native oracle process: {:?}", start.elapsed());
    let native_graph = value(
        &Command::new("elixir")
            .args([
                "-e",
                &source("_mix_lock_reader_source"),
                "--",
                "mix.exs",
                "mix.lock",
                ".",
                "dev",
                "test",
                "prod",
            ])
            .env("ERL_FLAGS", "+S 2:2")
            .env("MIX_HOME", root.join("empty-mix"))
            .env("MIX_ARCHIVES", root.join("empty-archives"))
            .env("HEX_OFFLINE", "true")
            .current_dir(&root)
            .output()
            .unwrap(),
    );
    for (env, apps) in [
        ("prod", vec![]),
        ("test", vec!["stream_data"]),
        (
            "dev",
            vec![
                "earmark_parser",
                "ex_doc",
                "makeup",
                "makeup_elixir",
                "makeup_erlang",
                "nimble_parsec",
            ],
        ),
    ] {
        let call = format!(
            "(mix_resolve(json_decode({}), {{}}, lock = json_decode({}), mix_env = {env:?}))",
            serde_json::to_string(&owned["environments"][env]["declarations"].to_string()).unwrap(),
            serde_json::to_string(&owned["lock"].to_string()).unwrap()
        );
        let solution: Value = serde_json::from_str(
            &eval_prelude_string_function_in(all_prelude_source(), "_json_encode", &call).unwrap(),
        )
        .unwrap();
        assert_eq!(solution["status"], "solved");
        let edges = native_graph["environments"][env]["dependencies"]
            .as_array()
            .unwrap_or_else(|| panic!("{native_graph}"))
            .iter()
            .map(|dependency| {
                (
                    dependency["app"].as_str().unwrap().to_owned(),
                    dependency["dependencies"].clone(),
                )
            })
            .collect::<serde_json::Map<_, _>>();
        assert_eq!(solution["dependencies"], Value::Object(edges));
        assert_eq!(
            solution["dependencies"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            apps
        );
        if env == "dev" {
            assert_eq!(solution["dependencies"]["makeup"], json!(["nimble_parsec"]));
            assert_eq!(
                solution["dependencies"]["ex_doc"],
                json!(["earmark_parser", "makeup_elixir", "makeup_erlang"])
            );
        }
    }
    let solution = resolve(&json!([]), &json!({}), &owned["lock"]);
    assert_eq!(solution["status"], "solved");
    assert_eq!(solution["dependencies"], json!({}));
}

#[test]
#[ignore = "requires a built CLI (STRUO_TEST_BIN) and Landlock/bubblewrap or macOS sandbox-exec"]
fn owned_mix_workspace_graph_keeps_environment_settings_edges_and_sources() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for directory in ["lib", "test", "support"] {
        std::fs::create_dir(root.join(directory)).unwrap();
    }
    std::fs::write(root.join("lib/demo.ex"), "").unwrap();
    std::fs::write(root.join("test/demo_test.exs"), "").unwrap();
    std::fs::write(root.join("support/helper.ex"), "").unwrap();
    std::fs::write(
        root.join("mix.exs"),
        r#"
if function_exported?(Mix.Project, :config, 0) or Code.ensure_loaded?(Mix.Dep.Loader), do: raise("native graph loader must not run")
defmodule Graph.Project do
  use Mix.Project
  def project, do: [app: :graph, version: "1.0.0", elixirc_paths: paths(Mix.env())]
  defp paths(:test), do: ["lib", "support"]
  defp paths(_), do: ["lib"]
end
"#,
    )
    .unwrap();
    let binary = std::env::var_os("STRUO_TEST_BIN").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/release/struo"),
        std::path::PathBuf::from,
    );
    let load = || {
        value(
            &Command::new(&binary)
                .arg("-C")
                .arg(root)
                .args([
                    "--format",
                    "json",
                    "query",
                    "MATCH (t:Target) RETURN t.id, t.deps, t.srcs, t.attrs",
                ])
                .output()
                .unwrap(),
        )
    };
    let started = Instant::now();
    let graph = load();
    eprintln!("Owned Mix first workspace load: {:?}", started.elapsed());
    let started = Instant::now();
    let repeated = load();
    eprintln!("Owned Mix repeat workspace load: {:?}", started.elapsed());
    assert_eq!(graph, repeated);
    let targets = graph["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row[0].as_str().unwrap(), row))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(
        targets.keys().copied().collect::<Vec<_>>(),
        [
            "mix",
            "mix_application_dev",
            "mix_application_prod",
            "mix_application_test",
            "mix_lint",
            "mix_release",
            "mix_tests"
        ]
    );
    assert_eq!(targets["mix"][1], json!(["mix_application_dev"]));
    assert_eq!(targets["mix_tests"][1], json!(["mix_application_test"]));
    assert_eq!(targets["mix_release"][1], json!(["mix_application_prod"]));
    assert_eq!(targets["mix_application_dev"][1], json!([]));
    assert!(targets["mix_application_test"][2]
        .as_array()
        .unwrap()
        .contains(&json!("support/**/*")));
    assert!(!targets["mix_application_dev"][2]
        .as_array()
        .unwrap()
        .contains(&json!("support/**/*")));
    assert_eq!(targets["mix_application_test"][3]["mix_env"], "test");
    assert!(!root.join("_build").exists());
    assert!(!root.join("deps").exists());
}
