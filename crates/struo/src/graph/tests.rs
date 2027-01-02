use std::sync::Mutex;

use super::*;

const MANIFEST: &str = r#"
def app():
    genrule(name = "words", srcs = ["words.txt"], outs = ["sorted.txt"], cmd = "sort $< > $@")
    genrule(
        name = "count",
        srcs = ["./words"],
        outs = ["count.txt"],
        cmd = "wc -l < $< | tr -d ' ' > $@; echo counted",
        env = {"LC_ALL": "C"},
    )

directory("app", app)
"#;

struct Fixture {
    root: tempfile::TempDir,
    cache: Cache,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let cache = Cache::local(root.path().join("cache"));
        Self { root, cache }
    }

    fn sources(&self, name: &str) -> PathBuf {
        let sources = self.root.path().join(name);
        std::fs::create_dir_all(sources.join("app")).unwrap();
        std::fs::write(sources.join("app/words.txt"), "pear\napple\nfig\n").unwrap();
        sources
    }
}

fn graph(root: PathBuf) -> Graph {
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
                .set("cmd", "wc -l < $< | tr -d ' ' > $@; echo counted")
                .set("env", serde_json::json!({"LC_ALL": "C"})),
        )
}

fn failure(error: Error) -> BuildFailure {
    match error {
        Error::Build(failure) => *failure,
        other => panic!("expected a build failure, got {other}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn snapshot_replaces_inputs_and_keeps_results_in_the_cache() {
    let fixture = Fixture::new();
    let digest = fixture.cache.put_blob(b"pear\napple\n").await.unwrap();
    let mut files = BTreeMap::from([
        ("struo.star".into(), GraphFile::Text(MANIFEST.into())),
        ("app/words.txt".into(), GraphFile::Blob { digest }),
    ]);
    let build = |files| {
        Graph::from_files(files)
            .build()
            .cache(fixture.cache.clone())
            .targets(["app/count"])
    };
    let first = build(files.clone()).run(|_| {}).await.unwrap();
    let result = first.targets[0].outputs.values().next().unwrap().unwrap();
    let restored = fixture.root.path().join("count");
    fixture.cache.get_tree(result, &restored).await.unwrap();
    assert_eq!(std::fs::read(restored).unwrap(), b"2\n");
    assert!(build(files.clone()).run(|_| {}).await.unwrap().targets[0].cached);
    files.insert("app/words.txt".into(), GraphFile::Text("fig\n".into()));
    let changed = build(files.clone()).run(|_| {}).await.unwrap();
    assert_ne!(first.targets[0].outputs, changed.targets[0].outputs);
    files.remove("app/words.txt");
    assert!(build(files).run(|_| {}).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_ambiguous_snapshot_sources_before_building() {
    let fixture = Fixture::new();
    for files in [
        serde_json::json!({"../outside":"bad"}),
        serde_json::json!({"a":"one","a/b":"two"}),
        serde_json::json!({".struo/state":"bad"}),
    ] {
        let request: BuildRequest = serde_json::from_value(serde_json::json!({
            "hosted":{"version":1,"files":files},
            "targets":[{"kind":"genrule","name":"ok","cmd":"echo ok > $@","outs":["ok.txt"]}]
        }))
        .unwrap();
        let err = request
            .build(Some(fixture.cache.clone()))
            .run(|_| {})
            .await
            .unwrap_err();
        assert!(matches!(failure(err).kind, BuildFailureKind::InvalidGraph));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_graph_in_memory_shares_results_with_the_same_struo_star() {
    let fixture = Fixture::new();
    let declared = fixture.sources("declared");
    let source = "load(\"rules/app.star\", \"app\")\ndirectory(\"app\", app)";
    let module = MANIFEST.split_once("directory(").unwrap().0;
    std::fs::create_dir(declared.join("rules")).unwrap();
    std::fs::write(declared.join("rules/app.star"), module).unwrap();
    std::fs::write(declared.join("struo.star"), source).unwrap();
    let from_file = Graph::from_workspace(declared.join("struo.star"))
        .build()
        .targets(["app/count"])
        .cache(fixture.cache.clone())
        .run(|_| {})
        .await
        .unwrap();
    assert!(!from_file.targets[0].cached);

    let files = BTreeMap::from([
        ("rules/app.star".into(), GraphFile::Text(module.into())),
        (
            "app/words.txt".into(),
            GraphFile::Text("pear\napple\nfig\n".into()),
        ),
    ]);
    let inline = Graph::from_starlark(source, files)
        .unwrap()
        .build()
        .targets(["app/count"])
        .cache(fixture.cache.clone())
        .run(|_| {})
        .await
        .unwrap();
    assert!(inline.targets[0].cached);
    assert_eq!(inline.targets[0].outputs, from_file.targets[0].outputs);
    assert!(Graph::from_starlark(
        source,
        BTreeMap::from([("struo.star".into(), GraphFile::Text(String::new()))])
    )
    .is_err());

    let sources = fixture.sources("in-memory");
    let events = Mutex::new(Vec::new());
    let request = graph(sources.clone())
        .build()
        .targets(["app/count"])
        .cache(fixture.cache.clone());
    let report = request
        .run(|event| events.lock().unwrap().push(event))
        .await
        .unwrap();
    let built = &report.targets[0];
    assert_eq!(built.target, "app/count");
    assert!(built.cached, "{built:?}");
    assert_eq!(built.action_digest, from_file.targets[0].action_digest);
    let (path, digest) = built.outputs.first_key_value().unwrap();
    assert_eq!(std::fs::read(sources.join(path)).unwrap(), b"3\n");
    let digest = digest.expect("the output's digest");
    let restored = fixture.root.path().join("restored.txt");
    fixture.cache.get_tree(digest, &restored).await.unwrap();
    assert_eq!(std::fs::read(restored).unwrap(), b"3\n");
    let finished = events
        .into_inner()
        .unwrap()
        .into_iter()
        .filter_map(|event| match event {
            BuildEvent::TargetFinished { target, cached, .. } => Some((target, cached)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        finished,
        [("app/words".into(), true), ("app/count".into(), true)]
    );

    std::fs::write(sources.join("app/words.txt"), "kiwi\n").unwrap();
    let changed = request.run(|_| {}).await.unwrap();
    assert!(!changed.targets[0].cached);
    assert_eq!(std::fs::read(sources.join(path)).unwrap(), b"1\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_selection_every_target_of_the_graph_is_built() {
    let fixture = Fixture::new();
    let mut log = String::new();
    let report = graph(fixture.sources("all"))
        .build()
        .cache(fixture.cache.clone())
        .run(|event| {
            if let BuildEvent::Log { text, .. } = event {
                log.push_str(&text);
            }
        })
        .await
        .unwrap();
    let names = report.targets.iter().map(|built| built.target.as_str());
    assert_eq!(names.collect::<Vec<_>>(), ["app/words", "app/count"]);
    assert!(log.contains("counted\n"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn mistakes_in_a_graph_name_the_target_and_a_repair() {
    let fixture = Fixture::new();
    let sources = fixture.sources("mistakes");
    let run = |graph: Graph, target: &'static str| {
        let build = graph.build().targets([target]).cache(fixture.cache.clone());
        async move { failure(build.run(|_| {}).await.unwrap_err()) }
    };

    let unknown = run(
        Graph::new(&sources).target(Target::new("genrul", "app/a")),
        "app/a",
    )
    .await;
    assert_eq!(unknown.code.as_deref(), Some("unknown_target_kind"));
    assert_eq!(unknown.target.as_deref(), Some("app/a"));
    assert!(unknown.repairs[0].contains("genrule"), "{unknown:?}");

    let twice = run(
        graph(sources.clone()).target(Target::new("genrule", "app/words")),
        "app/words",
    )
    .await;
    assert_eq!(twice.code.as_deref(), Some("duplicate_target"));

    let outside = run(
        Graph::new(&sources).target(Target::new("genrule", "../a")),
        "a",
    )
    .await;
    assert_eq!(outside.code.as_deref(), Some("invalid_target"));

    let missing = run(graph(sources.clone()), "app/coutn").await;
    assert!(missing.message.contains("app/count"), "{missing:?}");
    assert_eq!(missing.kind, BuildFailureKind::InvalidGraph);

    let absent = Target::new("genrule", "app/absent")
        .set("srcs", vec!["wrods.txt"])
        .set("outs", vec!["out"])
        .set("cmd", "cat $< > $@");
    let absent = run(Graph::new(&sources).target(absent), "app/absent").await;
    assert!(absent.message.contains("wrods.txt"), "{absent:?}");

    let failing = Target::new("genrule", "app/fail")
        .set("outs", vec!["out"])
        .set("cmd", "echo broken pipe fitting >&2; exit 7");
    let dependent = Target::new("genrule", "app/dependent")
        .set("srcs", vec!["./fail"])
        .set("outs", vec!["copy"])
        .set("cmd", "cp $< $@");
    let graph = Graph::new(&sources).target(failing).target(dependent);
    let failed = run(graph, "app/dependent").await;
    assert_eq!(failed.kind, BuildFailureKind::TargetFailed);
    assert_eq!(failed.target.as_deref(), Some("app/fail"));
    assert!(
        failed.message.contains("broken pipe fitting") && failed.message.contains('7'),
        "{failed:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_provider_that_cannot_run_the_build_is_not_the_graphs_fault() {
    let fixture = Fixture::new();
    let run = |sources: PathBuf, remote: Remote| {
        let build = graph(sources)
            .build()
            .remote(remote)
            .cache(fixture.cache.clone());
        async move { failure(build.run(|_| {}).await.unwrap_err()) }
    };
    let misconfigured = BuildFailureKind::Service(ErrorKind::Misconfigured);

    let unchosen = run(fixture.sources("unchosen"), Remote::Workspace).await;
    assert_eq!(unchosen.kind, misconfigured, "{unchosen:?}");
    assert!(
        unchosen.message.contains("use_infrastructure"),
        "{unchosen:?}"
    );

    let undeclared = run(fixture.sources("undeclared"), "farm".into()).await;
    assert_eq!(undeclared.kind, misconfigured, "{undeclared:?}");
    assert!(undeclared.message.contains("farm"), "{undeclared:?}");

    let sources = fixture.sources("down");
    std::fs::write(
        sources.join("struo.star"),
        r#"
infrastructure(name = "farm", kind = "reapi", url = "grpc://127.0.0.1:1", platform = {"OSFamily": "linux"})
use_infrastructure(cache = {"provider": "farm"}, execution = {"provider": "farm"})
"#,
    )
    .unwrap();
    let cache = Cache::from_workspace(&sources).unwrap();
    let build = graph(sources)
        .build()
        .remote(Remote::Workspace)
        .cache(cache);
    let down = build.run(|_| {}).await.unwrap_err();
    assert!(down.is_unavailable(), "{down:?}");
    let down = failure(down);
    assert_eq!(
        down.kind,
        BuildFailureKind::Service(ErrorKind::Unavailable),
        "{down:?}"
    );
}

#[test]
#[should_panic(expected = "struo.star")]
fn a_workspace_takes_no_more_targets() {
    let _ = Graph::from_workspace(".").target(Target::new("genrule", "a"));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn dropping_a_build_kills_its_command() {
    let fixture = Fixture::new();
    let sources = fixture.sources("cancelled");
    let pid_file = fixture.root.path().join("pid");
    let command = format!("echo $$$$ > {}; sleep 60; echo > $@", pid_file.display());
    let build = Graph::new(&sources)
        .target(
            Target::new("genrule", "slow")
                .set("outs", vec!["out"])
                .set("cmd", command),
        )
        .build()
        .cache(fixture.cache.clone());
    let task = tokio::spawn(async move { build.run(|_| {}).await });
    let wait = |condition: Box<dyn Fn() -> bool>| async move {
        for _ in 0..200 {
            if condition() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    };
    let written = pid_file.clone();
    let started = move || std::fs::read_to_string(&written).is_ok_and(|pid| pid.ends_with('\n'));
    assert!(wait(Box::new(started)).await, "the command never started");
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    let alive = move || {
        std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    assert!(alive());
    task.abort();
    assert!(
        wait(Box::new(move || !alive())).await,
        "the command survived"
    );
}

#[test]
fn text_keeps_characters_that_arrive_in_two_chunks() {
    let mut decoder = Decoder::default();
    let bytes = "a€b".as_bytes();
    assert_eq!(decoder.push(&bytes[..2]), "a");
    assert_eq!(decoder.push(&bytes[2..3]), "");
    assert_eq!(decoder.push(&bytes[3..]), "€b");
    assert_eq!(decoder.push(b"\xffc"), "\u{fffd}c");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_build_waits_for_memory_that_other_work_holds() {
    let fixture = Fixture::new();
    let budget = crate::compute::shared_resources().host();
    let everything = budget
        .acquire(ResourceRequest::new(1, budget.limits().memory_bytes))
        .await;
    let build = graph(fixture.sources("waiting"))
        .build()
        .cache(fixture.cache.clone());
    let mut run = Box::pin(build.run(|_| {}));
    let early = tokio::time::timeout(Duration::from_millis(500), &mut run).await;
    assert!(early.is_err(), "{early:?}");
    drop(everything);
    assert_eq!(run.await.unwrap().targets.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_memory_limit_stays_within_what_a_build_can_use() {
    let fixture = Fixture::new();
    let sources = fixture.sources("limits");
    let build = |bytes| {
        graph(sources.clone())
            .build()
            .cache(fixture.cache.clone())
            .memory_limit(bytes)
    };
    for bytes in [0, MIN_BUILD_MEMORY_BYTES - 1] {
        let error = build(bytes).run(|_| {}).await.unwrap_err();
        assert!(matches!(error, Error::Configuration(_)), "{error:?}");
        assert!(error.to_string().contains("536870912"), "{error}");
    }

    let budget = crate::compute::shared_resources().host().limits();
    let above = build(budget.memory_bytes + 1);
    assert_eq!(above.limits().unwrap(), budget);
    assert_eq!(above.run(|_| {}).await.unwrap().targets.len(), 2);

    std::fs::write(sources.join("app/words.txt"), "plum\n").unwrap();
    let least = build(MIN_BUILD_MEMORY_BYTES).run(|_| {}).await.unwrap();
    assert!(least.targets.iter().all(|built| !built.cached));
}

#[tokio::test]
async fn one_wrong_name_among_several_stops_the_build_before_it_starts() {
    let fixture = Fixture::new();
    let build = |targets: &[&'static str]| {
        graph(fixture.sources("names"))
            .build()
            .targets(targets.to_vec())
            .cache(fixture.cache.clone())
    };
    let mut events = Vec::new();
    let error = build(&["app/words", "app/coutn"])
        .run(|event| events.push(event))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("app/count"), "{error}");
    assert!(events.is_empty(), "{events:?}");

    let report = build(&["app/count", "app/words", "app/count"])
        .run(|_| {})
        .await
        .unwrap();
    let names = report.targets.iter().map(|built| built.target.as_str());
    assert_eq!(names.collect::<Vec<_>>(), ["app/count", "app/words"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_that_cannot_be_built_stops_the_build_before_it_starts() {
    let fixture = Fixture::new();
    let sources = fixture.sources("verbs");
    std::fs::create_dir(sources.join("modules")).unwrap();
    std::fs::write(
        sources.join("modules/check.star"),
        r#"
def _impl(ctx):
    run_action(argv = ["/bin/sh", "-c", "touch ok"], inputs = [], outputs = ["ok"], identifier = "check")
    return {}

check = target_kind(verbs = [verb("test", ["default"])], impl = _impl)
"#,
    )
    .unwrap();
    std::fs::write(
        sources.join("struo.star"),
        "modules(paths = ['modules/*.star'])\n",
    )
    .unwrap();
    let mut events = Vec::new();
    let error = graph(sources)
        .target(Target::new("check", "check"))
        .build()
        .cache(fixture.cache.clone())
        .run(|event| events.push(event))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("build"), "{error}");
    assert!(events.is_empty(), "{events:?}");
}
