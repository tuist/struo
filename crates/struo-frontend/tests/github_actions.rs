use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde_json::{json, Value};
use struo_frontend::analysis::{AnalysisEngine, AnalysisOptions};
use struo_frontend::{load_graph_workspace, GraphTarget};
use tempfile::TempDir;

fn write(root: &Path, path: &str, contents: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn target<'graph>(graph: &'graph [GraphTarget], id: &str) -> &'graph GraphTarget {
    graph
        .iter()
        .find(|target| target.label.id == id)
        .unwrap_or_else(|| {
            let ids = graph.iter().map(|target| &target.label.id);
            panic!("no `{id}` in {:?}", ids.collect::<Vec<_>>())
        })
}

fn dependencies(target: &GraphTarget) -> Vec<&str> {
    target.dependency_ids().map(String::as_str).collect()
}

#[test]
fn workflows_and_jobs_become_targets_without_a_manifest() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    write(
        root,
        ".github/workflows/ci.yml",
        "name: Checks\non: { push: { branches: [main] }, pull_request: }\njobs:\n  lint: { runs-on: ubuntu-latest, steps: [{ run: 'true' }] }\n  test: { needs: lint, runs-on: [self-hosted, linux], steps: [{ run: 'true' }] }\n  ship: { needs: [lint, test], uses: ./.github/workflows/ship.yaml }\n",
    );
    write(
        root,
        ".github/workflows/ship.yaml",
        "on: workflow_call\njobs:\n  test: { runs-on: { group: large, labels: big }, steps: [{ run: 'true' }] }\n",
    );
    // GitHub reads workflows only at the root, and only these extensions.
    write(root, "app/.github/workflows/no.yml", "not a workflow");
    write(root, ".github/workflows/notes.md", "not a workflow");

    let graph = load_graph_workspace(root).unwrap();
    let mut ids = graph
        .iter()
        .map(|target| target.label.id.as_str())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(
        ids,
        [
            "ci.yml",
            "ci.yml.lint",
            "ci.yml.ship",
            "ci.yml.test",
            "github_actions",
            "ship.yaml",
            "ship.yaml.test"
        ]
    );
    assert_eq!(
        dependencies(target(&graph, "github_actions")),
        ["ci.yml", "ship.yaml"]
    );
    assert_eq!(
        dependencies(target(&graph, "ci.yml.ship")),
        ["ci.yml.lint", "ci.yml.test"]
    );
    let attrs = |id: &str| serde_json::to_value(&target(&graph, id).attrs).unwrap();
    assert_eq!(attrs("ci.yml")["title"], "Checks");
    assert_eq!(attrs("ci.yml")["events"], json!(["push", "pull_request"]));
    assert_eq!(attrs("ship.yaml")["events"], json!(["workflow_call"]));
    assert_eq!(
        attrs("ci.yml.test")["runs_on"],
        json!(["self-hosted", "linux"])
    );
    assert_eq!(attrs("ship.yaml.test")["runs_on"], json!(["big"]));
    assert_eq!(
        attrs("ci.yml.ship")["uses"],
        "./.github/workflows/ship.yaml"
    );
}

#[test]
fn a_broken_workflow_is_reported_without_hiding_the_rest_of_the_graph() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    write(root, "Dockerfile", "FROM scratch\n");
    write(
        root,
        ".github/workflows/good.yml",
        "on: push\njobs:\n  test: { runs-on: ubuntu-latest }\n",
    );
    for (name, contents, expected) in [
        ("syntax", "on: [push\njobs: {", "is not valid YAML"),
        ("empty", "", "must be a mapping"),
        ("jobless", "on: push\n", "has no `jobs`"),
        ("idle", "jobs: { a: { runs-on: x } }\n", "has no `on`"),
        (
            "job",
            "on: push\njobs: { a: nothing }\n",
            "job `a` must be a mapping",
        ),
        (
            "name",
            "on: push\njobs: { a/b: {} }\n",
            "may only have letters",
        ),
        (
            "needs",
            "on: push\njobs: { a: { needs: [{ b: 1 }] }, b: {} }\n",
            "must list job names in `needs`",
        ),
        (
            "typo",
            "on: push\njobs: { build: { runs-on: x }, test: { needs: biuld, runs-on: x } }\n",
            "did you mean `build`?",
        ),
        (
            "circle",
            "on: push\njobs: { a: { needs: b }, b: { needs: c }, c: { needs: a }, d: {} }\n",
            "need each other in a circle",
        ),
    ] {
        let path = format!(".github/workflows/{name}.yml");
        write(root, &path, contents);
        let graph = load_graph_workspace(root).unwrap();
        fs::remove_file(root.join(&path)).unwrap();

        let broken = target(&graph, &format!("{name}.yml"));
        assert!(dependencies(broken).is_empty(), "{name}");
        let [diagnostic] = broken.diagnostics.as_slice() else {
            panic!("{name}: {:?}", broken.diagnostics);
        };
        assert_eq!(diagnostic.code, "github_workflow_invalid");
        assert!(
            diagnostic.message.starts_with(&path) && diagnostic.message.contains(expected),
            "{name}: {}",
            diagnostic.message
        );
        assert!(target(&graph, "good.yml.test").diagnostics.is_empty());
        assert!(graph.iter().any(|target| target.kind == "dockerfile_image"));
    }
}

const REVISION: &str = "0123456789012345678901234567890123456789";

fn event(name: &str, reference: &str, extra: &Value) -> Value {
    let mut event = json!({
        "event": name, "ref": reference, "revision": REVISION,
        "repository": {"owner": "octo", "name": "app", "default_branch": "main"},
    });
    let extra = extra.as_object().unwrap().clone();
    event.as_object_mut().unwrap().extend(extra);
    event
}

struct Played {
    /// Each operation as `<job>: <what the machine was asked>`.
    steps: Vec<(String, Value)>,
    jobs: BTreeMap<String, Value>,
    /// What `struo run <job>` says about each job that it reports as failed.
    refused: BTreeMap<String, String>,
    /// What the machines started from.
    images: Vec<String>,
}

impl Played {
    fn scripts(&self, job: &str) -> Vec<&str> {
        self.steps
            .iter()
            .filter(|(machine, spec)| machine == job && spec["script"].is_string())
            .map(|(_, spec)| spec["script"].as_str().unwrap())
            .collect()
    }
}

/// Run the workflows in `root` for `event` with `machine` answering in place
/// of the job's virtual machine.
fn play(
    root: &Path,
    event: Value,
    actions: &BTreeMap<&str, &str>,
    machine: impl Fn(&str, &Value) -> Value,
) -> Played {
    let engine = AnalysisEngine::for_workspace_with_options(
        root,
        AnalysisOptions {
            event: Some(event),
            ..AnalysisOptions::default()
        },
    )
    .unwrap();
    let mut graph: BTreeMap<String, GraphTarget> = engine
        .load_graph_workspace(root)
        .unwrap()
        .into_iter()
        .map(|target| (target.label.id.clone(), target))
        .collect();
    let mut outputs: BTreeMap<String, Value> = BTreeMap::new();
    let mut played = Played {
        steps: Vec::new(),
        jobs: BTreeMap::new(),
        refused: BTreeMap::new(),
        images: Vec::new(),
    };
    let mut expanded = BTreeSet::new();
    loop {
        for (id, target) in &graph {
            if target.deferred.is_some() || outputs.contains_key(id) {
                continue;
            }
            let text = |name: &str| target.attrs[name].as_str().unwrap().to_string();
            let files = match target.kind.as_str() {
                "github_step" => {
                    let spec: Value = serde_json::from_str(&text("spec")).unwrap();
                    let mut result = json!({"exit": 0, "hashes": {}, "files": {"output": "", "env": "", "path": "", "state": "", "summary": ""}});
                    let answer = machine(&text("machine"), &spec);
                    for (key, value) in answer.as_object().unwrap() {
                        if key == "files" {
                            let files = value.as_object().unwrap().clone();
                            result["files"].as_object_mut().unwrap().extend(files);
                        } else {
                            result[key] = value.clone();
                        }
                    }
                    if let Some(image) = target.attrs.get("image") {
                        played.images.push(image.as_str().unwrap().to_string());
                    }
                    played.steps.push((text("machine"), spec));
                    json!({"result.json": result.to_string()})
                }
                "github_job" | "github_job_instance" => {
                    if target.kind == "github_job" {
                        let result = serde_json::from_str(&text("result")).unwrap();
                        played.jobs.insert(id.clone(), result);
                        if let Err(error) = engine.analyze_target_verb(target, root, &[], "run") {
                            played.refused.insert(id.clone(), error.to_string());
                        }
                    }
                    json!({"result.json": text("result")})
                }
                "github_action_revision" => json!({"body": format!("{REVISION}\n")}),
                "github_action" => json!({"action.yml": actions[text("repository").as_str()]}),
                _ => continue,
            };
            outputs.insert(id.clone(), json!([{"files": files}]));
        }
        let ready = graph.values().find(|target| {
            target.deferred.as_ref().is_some_and(|deferred| {
                !expanded.contains(&deferred.id())
                    && deferred
                        .request
                        .after
                        .iter()
                        .all(|id| outputs.contains_key(id))
            })
        });
        let Some(target) = ready.cloned() else {
            return played;
        };
        let deferred = target.deferred.as_ref().unwrap();
        expanded.insert(deferred.id());
        let inputs: BTreeMap<_, _> = deferred
            .request
            .after
            .iter()
            .map(|id| (id.clone(), outputs[id].clone()))
            .collect();
        let expansion = engine
            .expand_graph(root, &target, &json!({"inputs": inputs}))
            .unwrap();
        for target in expansion.targets {
            graph.insert(target.label.id.clone(), target);
        }
    }
}

fn play_steps(
    workflow: &str,
    actions: &BTreeMap<&str, &str>,
    machine: impl Fn(&str, &Value) -> Value,
) -> Played {
    let workspace = TempDir::new().unwrap();
    write(workspace.path(), ".github/workflows/ci.yml", workflow);
    let push = event("vcs.ref_changed", "refs/heads/main", &json!({}));
    play(workspace.path(), push, actions, machine)
}

#[test]
fn an_event_runs_a_jobs_steps_in_order_and_hands_their_results_on() {
    let played = play_steps(
        r"on: push
env: { LEVEL: workflow, KEPT: 'yes' }
jobs:
  test:
    needs: [build]
    runs-on: ubuntu-latest
    steps: [{ run: 'use ${{ needs.build.outputs.word }} ${{ github.ref_name }}' }]
  build:
    runs-on: ubuntu-latest
    env: { LEVEL: job }
    outputs: { word: '${{ steps.say.outputs.word }}' }
    steps:
      - { id: say, run: say }
      - { run: 'later ${{ env.LEVEL }}', env: { LEVEL: step } }
",
        &BTreeMap::new(),
        |_, spec| match spec["script"].as_str() {
            Some("say") => json!({"files": {
                "output": "word<<END\nhel=lo\nEND\n",
                "env": "FROM_STEP=1\n",
                "path": "/first\n/second\n",
            }}),
            _ => json!({}),
        },
    );
    assert_eq!(played.scripts("ci.yml.build.1"), ["say", "later step"]);
    assert_eq!(played.scripts("ci.yml.test.1"), ["use hel=lo main"]);
    let later = &played
        .steps
        .iter()
        .find(|(_, spec)| spec["script"] == "later step")
        .unwrap()
        .1;
    assert_eq!(later["env"]["LEVEL"], "step");
    assert_eq!(later["env"]["KEPT"], "yes");
    assert_eq!(later["env"]["FROM_STEP"], "1");
    assert_eq!(later["env"]["GITHUB_SHA"], REVISION);
    assert_eq!(later["path"], json!(["/second", "/first"]));
    let operations: Vec<_> = played.steps.iter().map(|(_, spec)| &spec["op"]).collect();
    assert_eq!(
        operations,
        ["start", "run", "run", "end", "start", "run", "end"]
    );
    assert_eq!(played.jobs["ci.yml.test"]["result"], "success");
}

#[test]
fn a_failed_step_stops_the_job_except_where_the_workflow_says_otherwise() {
    let played = play_steps(
        r"on: push
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - { id: soft, run: soft-fail, continue-on-error: true }
      - { run: 'after ${{ steps.soft.outcome }} ${{ steps.soft.conclusion }}' }
      - { run: hard-fail }
      - { run: never }
      - { run: cleanup, if: always() }
      - { run: report, if: failure() }
  needs-it: { needs: build, runs-on: ubuntu-latest, steps: [{ run: never }] }
  last: { needs: needs-it, runs-on: ubuntu-latest, steps: [{ run: never }] }
  off: { if: false, runs-on: ubuntu-latest, steps: [{ run: never }] }
  after-off: { needs: off, runs-on: ubuntu-latest, steps: [{ run: never }] }
  watches: { needs: build, if: failure(), runs-on: ubuntu-latest, steps: [{ run: watch }] }
  watches-last: { needs: last, if: failure(), runs-on: ubuntu-latest, steps: [{ run: watch }] }
",
        &BTreeMap::new(),
        |_, spec| {
            let script = spec["script"].as_str().unwrap_or_default();
            json!({"exit": i32::from(script.ends_with("-fail")), "tail": "why\n"})
        },
    );
    assert_eq!(
        played.scripts("ci.yml.build.1"),
        [
            "soft-fail",
            "after failure success",
            "hard-fail",
            "cleanup",
            "report"
        ]
    );
    let build = &played.jobs["ci.yml.build"];
    assert_eq!(build["result"], "failure");
    assert_eq!(
        build["steps"],
        json!([
            {"step": "build / soft-fail", "tolerated": true, "tail": "why\n"},
            {"step": "build / hard-fail", "tolerated": false, "tail": "why\n"},
        ])
    );
    for (job, result) in [
        ("needs-it", "skipped"),
        ("last", "skipped"),
        ("off", "skipped"),
        ("after-off", "skipped"),
        ("watches", "success"),
        ("watches-last", "success"),
    ] {
        assert_eq!(
            played.jobs[&format!("ci.yml.{job}")]["result"],
            result,
            "{job}"
        );
    }
    // A job that never ran because of a failure is not a pass.
    let refused: Vec<_> = played.refused.keys().map(String::as_str).collect();
    assert_eq!(refused, ["ci.yml.build", "ci.yml.last", "ci.yml.needs-it"]);
    for job in ["ci.yml.last", "ci.yml.needs-it"] {
        let message = &played.refused[job];
        assert!(message.contains("build / hard-fail\n    why"), "{message}");
    }
}

#[test]
fn a_matrix_runs_each_row_on_its_own_machine() {
    let played = play_steps(
        r"on: push
jobs:
  test:
    runs-on: ${{ matrix.os }}
    strategy:
      matrix:
        os: [ubuntu-22.04, macos-15]
        version: [1, 2.5]
        exclude: [{ os: macos-15, version: 2.5 }]
        include: [{ version: 1, extra: more }, { os: ubuntu-26.04, version: 3 }]
    steps: [{ run: '${{ matrix.os }} ${{ matrix.version }} ${{ matrix.extra }}' }]
",
        &BTreeMap::new(),
        |_, _| json!({}),
    );
    let mut scripts: Vec<_> = played
        .steps
        .iter()
        .filter_map(|(_, spec)| spec["script"].as_str())
        .collect();
    scripts.sort_unstable();
    assert_eq!(
        scripts,
        [
            "ubuntu-22.04 1 more",
            "ubuntu-22.04 2.5 ",
            "ubuntu-26.04 3 "
        ]
    );
    // The row that could not run keeps the job from passing.
    let job = &played.jobs["ci.yml.test"];
    assert_eq!(job["result"], "unsupported");
    assert!(job["reason"].as_str().unwrap().contains("macos-15"));
}

#[test]
fn a_jobs_labels_decide_whether_it_runs_here() {
    let (own, other) = if cfg!(target_arch = "aarch64") {
        ("-arm64", "")
    } else {
        ("", "-arm64")
    };
    for (labels, expected) in [
        (format!("ubuntu-24.04{own}"), "success"),
        (format!("company-linux-large{own}"), "success"),
        (format!("[self-hosted, Linux{own}]"), "success"),
        (format!("ubuntu-24.04{other}"), "unsupported"),
        ("macos-15".to_string(), "unsupported"),
        ("[self-hosted]".to_string(), "unsupported"),
    ] {
        let workflow =
            format!("on: push\njobs: {{ a: {{ runs-on: {labels}, steps: [{{ run: x }}] }} }}\n");
        let played = play_steps(&workflow, &BTreeMap::new(), |_, _| json!({}));
        assert_eq!(played.jobs["ci.yml.a"]["result"], expected, "{labels}");
    }
}

#[test]
fn a_declared_target_chooses_the_image_for_a_label() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    write(
        root,
        "struo.star",
        r#"github_workflows(
    name = "github_actions",
    srcs = [".github/workflows/*.yml"],
    images = {"big-machine": "octo/tools:1"},
)
"#,
    );
    write(
        root,
        ".github/workflows/ci.yml",
        "on: push\njobs: { a: { runs-on: [self-hosted, big-machine], steps: [{ run: x }] } }\n",
    );
    let push = event("vcs.ref_changed", "refs/heads/main", &json!({}));
    let engine = AnalysisEngine::for_workspace_with_options(
        root,
        AnalysisOptions {
            event: Some(push.clone()),
            ..AnalysisOptions::default()
        },
    )
    .unwrap();
    let seeds = engine.load_graph_workspace(root).unwrap();
    let seeds = seeds
        .iter()
        .filter(|target| target.kind == "github_workflows");
    assert_eq!(seeds.count(), 1);
    let played = play(root, push, &BTreeMap::new(), |_, _| json!({}));
    assert_eq!(played.jobs["ci.yml.a"]["result"], "success");
    assert_eq!(played.images, ["octo/tools:1"]);
}

#[test]
fn actions_get_their_inputs_and_clean_up_in_reverse_order() {
    let setup = "inputs: { Version: { default: '${{ github.ref_name }}' }, fetch-depth: { default: 1 } }\nruns: { using: node24, main: main.js, post: post.js }";
    let wrapper = r"inputs: { who: { default: nobody } }
outputs: { greeting: { value: '${{ steps.greet.outputs.text }}' } }
runs:
  using: composite
  steps:
    - { id: greet, shell: bash, run: 'greet ${{ inputs.who }}' }
    - uses: octo/setup@v1
";
    let played = play_steps(
        r"on: push
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - { uses: octo/setup@v1, with: { fetch-depth: 0 } }
      - { id: wrapped, uses: octo/wrapper@v2, with: { who: you } }
      - { run: 'got ${{ steps.wrapped.outputs.greeting }}[${{ steps.greet.outputs.text }}]' }
",
        &BTreeMap::from([("octo/setup", setup), ("octo/wrapper", wrapper)]),
        |_, spec| match spec["script"].as_str() {
            Some("greet you") => json!({"files": {"output": "text=hello\n"}}),
            Some(script) if script.ends_with("main.js") => {
                json!({"files": {"state": format!("depth={}\n", spec["env"]["INPUT_FETCH-DEPTH"].as_str().unwrap())}})
            }
            _ => json!({}),
        },
    );
    let script = |name: &str| format!("/home/runner/work/_actions/octo/setup/v1/{name}.js");
    assert_eq!(
        played.scripts("ci.yml.build.1"),
        [
            &script("main"),
            "greet you",
            &script("main"),
            "got hello[]",
            &script("post"),
            &script("post"),
        ]
    );
    let nodes: Vec<_> = played
        .steps
        .iter()
        .filter(|(_, spec)| spec["op"] == "node")
        .map(|(_, spec)| {
            (
                &spec["env"]["INPUT_VERSION"],
                &spec["env"]["INPUT_FETCH-DEPTH"],
                &spec["env"]["STATE_depth"],
            )
        })
        .collect();
    assert_eq!(
        nodes,
        [
            (&json!("main"), &json!("0"), &json!(null)),
            (&json!("main"), &json!("1"), &json!(null)),
            (&json!("main"), &json!("1"), &json!("1")),
            (&json!("main"), &json!("0"), &json!("0")),
        ]
    );
}

#[test]
fn containers_serve_a_job_and_run_its_actions() {
    let lint = r"inputs: { level: { default: '1' } }
runs:
  using: docker
  image: Dockerfile
  env: { LEVEL: '${{ inputs.level }}' }
  args: ['--level', '${{ inputs.level }}']
  pre-entrypoint: /prepare
  post-entrypoint: /tidy
";
    let played = play_steps(
        r#"on: push
jobs:
  test:
    runs-on: ubuntu-latest
    strategy: { matrix: { postgres: [17] } }
    services:
      db:
        image: postgres:${{ matrix.postgres }}
        env: { POSTGRES_PASSWORD: x }
        ports: ['5432']
        options: --health-cmd "pg_isready -U x"
      off: { image: '' }
    steps:
      - { run: 'query ${{ job.services.db.ports[5432] }}' }
      - { uses: octo/lint@v1, with: { level: 2 } }
      - { uses: 'docker://alpine:3', with: { args: 'echo "a b"', entrypoint: /bin/sh } }
"#,
        &BTreeMap::from([("octo/lint", lint)]),
        |_, spec| match spec["op"].as_str().unwrap() {
            "services" => {
                json!({"services": {"db": {"id": "1", "network": "n", "ports": {"5432": "49153"}}}})
            }
            "container" if spec["entrypoint"] == "/prepare" => {
                json!({"files": {"state": "made=1\n"}})
            }
            _ => json!({}),
        },
    );
    let specs = |op: &str| {
        let matching = played
            .steps
            .iter()
            .filter(move |(_, spec)| spec["op"] == op);
        matching.map(|(_, spec)| spec).collect::<Vec<_>>()
    };
    assert_eq!(
        specs("services")[0]["services"],
        json!({"db": {
            "image": "postgres:17", "env": {"POSTGRES_PASSWORD": "x"}, "ports": ["5432"],
            "volumes": [], "options": "--health-cmd \"pg_isready -U x\"",
        }})
    );
    assert_eq!(played.scripts("ci.yml.test.1"), ["query 49153"]);
    let containers = specs("container");
    let entrypoints: Vec<_> = containers.iter().map(|spec| &spec["entrypoint"]).collect();
    assert_eq!(entrypoints, ["/prepare", "", "/bin/sh", "/tidy"]);
    let main = containers[1];
    assert_eq!(
        main["build"],
        "/home/runner/work/_actions/octo/lint/v1/Dockerfile"
    );
    assert_eq!(main["args"], json!(["--level", "2"]));
    assert_eq!(main["env"]["LEVEL"], "2");
    assert_eq!(main["env"]["STATE_made"], "1");
    assert_eq!(containers[2]["image"], "alpine:3");
    assert_eq!(containers[2]["args"], "echo \"a b\"");
    assert_eq!(played.jobs["ci.yml.test"]["result"], "success");
}

#[test]
fn a_job_struo_cannot_run_never_passes_and_blocks_the_jobs_after_it() {
    let played = play_steps(
        r"on: push
jobs:
  deploy: { runs-on: ubuntu-latest, environment: production, steps: [{ run: ship }] }
  database: { runs-on: ubuntu-latest, container: node, services: { db: { image: postgres } }, steps: [{ run: query }] }
  called: { uses: ./.github/workflows/other.yml }
  after: { needs: deploy, if: always(), runs-on: ubuntu-latest, steps: [{ run: announce }] }
",
        &BTreeMap::new(),
        |_, _| json!({}),
    );
    assert!(played.steps.is_empty());
    for job in ["deploy", "database", "called", "after"] {
        assert_eq!(
            played.jobs[&format!("ci.yml.{job}")]["result"],
            "unsupported"
        );
    }
}

#[test]
fn an_event_starts_only_the_workflows_whose_filters_it_matches() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    for (name, on) in [
        ("any", "push"),
        ("main", "{ push: { branches: [main] } }"),
        (
            "releases",
            "{ push: { branches: ['release/**', '!release/old'] } }",
        ),
        ("tags", "{ push: { tags: ['v*'] } }"),
        ("docs", "{ push: { paths: ['docs/**'] } }"),
        ("not-docs", "{ push: { paths-ignore: ['docs/**'] } }"),
        ("pulls", "{ pull_request: { branches: [main] } }"),
        ("labels", "{ pull_request: { types: [labeled] } }"),
        ("manual", "workflow_dispatch"),
    ] {
        write(
            root,
            &format!(".github/workflows/{name}.yml"),
            &format!(
                "on: {on}\njobs: {{ a: {{ runs-on: ubuntu-latest, steps: [{{ run: x }}] }} }}\n"
            ),
        );
    }
    for (name, reference, extra, expected) in [
        (
            "vcs.ref_changed",
            "refs/heads/main",
            json!({}),
            "any docs main not-docs",
        ),
        (
            "vcs.ref_changed",
            "refs/heads/main",
            json!({"changed_paths": ["docs/a/b.md"]}),
            "any docs main",
        ),
        (
            "vcs.ref_changed",
            "refs/heads/release/1/x",
            json!({"changed_paths": ["src/a"]}),
            "any not-docs releases",
        ),
        (
            "vcs.ref_changed",
            "refs/heads/release/old",
            json!({"changed_paths": ["src/a"]}),
            "any not-docs",
        ),
        (
            "vcs.ref_changed",
            "refs/tags/v1",
            json!({}),
            "any docs not-docs tags",
        ),
        (
            "vcs.change_proposed",
            "refs/heads/main",
            json!({"change": {"number": 7}}),
            "pulls",
        ),
        ("manual", "refs/heads/main", json!({}), "manual"),
    ] {
        let engine = AnalysisEngine::for_workspace_with_options(
            root,
            AnalysisOptions {
                event: Some(event(name, reference, &extra)),
                ..AnalysisOptions::default()
            },
        )
        .unwrap();
        let graph = engine.load_graph_workspace(root).unwrap();
        let started: Vec<_> = dependencies(target(&graph, "github_actions"))
            .into_iter()
            .map(|id| id.trim_end_matches(".yml"))
            .collect();
        assert_eq!(started.join(" "), expected, "{name} {reference} {extra}");
    }
}
