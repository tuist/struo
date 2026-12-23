use super::*;

use struo_frontend::analysis::{AnalysisEngine, AnalysisFailure, AnalysisOptions};
use struo_frontend::loops::{
    CallOutcome, Condition, LoopFunction, LoopSpec, Progress, RecordedCall, Reuse, Step, TargetRef,
};
use struo_frontend::GraphTarget;

fn load_loop(root: &Path, steps: &str) -> GraphTarget {
    std::fs::create_dir_all(root.join("loops")).unwrap();
    std::fs::write(
        root.join("loops/struo.star"),
        format!("loop(\n    name = \"fix\",\n    steps = [\n{steps}\n    ],\n)\n"),
    )
    .unwrap();
    struo_frontend::load_graph_workspace(root)
        .unwrap()
        .into_iter()
        .find(|target| target.label.id == "loops/fix")
        .expect("loop target")
}

fn analyze(root: &Path, target: &GraphTarget) -> anyhow::Result<serde_json::Value> {
    let engine =
        AnalysisEngine::for_target_kinds(root, AnalysisOptions::default(), &["loop".into()].into())
            .unwrap();
    engine
        .analyze_target_verb(target, root, &[], "run")
        .map(|result| {
            assert!(result.actions.is_empty());
            result.provider
        })
}

#[test]
fn loop_helpers_write_the_loop_spec() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("loops")).unwrap();
    std::fs::write(
        root.join("loops/struo.star"),
        r#"
loop(
    name = "fix-issue",
    inputs = {"issue": "schemas/issue.json"},
    key = "issue.number",
    max_retries = 5,
    protected_paths = ["ci/**"],
    steps = [
        edit("write", agent = amp(prompt = "prompts/write.md")),
        test(["app/tests", input("target")]),
        lint(affected = True, when = touches("app/**")),
        review("review", agent = claude(prompt = "prompts/review.md", model = "opus"), target = "app/app"),
        require(passed("test"), any_of(passed("lint"), clear("review")), else_back_to = "write"),
        open_pull_request(title = "Fix #{input:issue.number}"),
        require(approved(), no_requested_changes(), else_back_to = "write"),
        merge(),
    ],
    on_failure = [
        action("report", effect(observe = command(["true"]), apply = command(["false"], timeout_seconds = 5)), without_approval = True, sees = ["review"]),
    ],
)
"#,
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(root).unwrap();
    let loop_target = graph
        .iter()
        .find(|target| target.label.id == "loops/fix-issue")
        .unwrap();
    assert_eq!(loop_target.kind, "loop");
    assert!(
        loop_target.diagnostics.is_empty(),
        "{:?}",
        loop_target.diagnostics
    );
    let spec = LoopSpec::from_attrs(&loop_target.attrs).unwrap();
    assert_eq!(spec.key.as_deref(), Some("issue.number"));
    assert_eq!(spec.max_retries, 5);
    assert_eq!(spec.inputs["issue"], "schemas/issue.json");
    assert_eq!(spec.protected_paths, ["ci/**"]);
    let names = spec.steps.iter().map(Step::name).collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "write",
            "test",
            "lint",
            "review",
            "require",
            "open_pull_request",
            "require_2",
            "merge"
        ]
    );

    let Step::Edit {
        agent: Some(agent),
        command: None,
        candidates: 1,
        ..
    } = &spec.steps[0]
    else {
        panic!("{:?}", spec.steps[0]);
    };
    assert_eq!(agent.harness, "amp");
    assert_eq!(agent.program, "amp");
    assert_eq!(agent.prompt, "prompts/write.md");
    assert_eq!(agent.env["AMP_URL"], "{upstream:amp}");
    assert_eq!(agent.upstreams[0].url, "https://ampcode.com");
    assert_eq!(agent.upstreams[0].value, "Bearer {secret}");
    assert_eq!(agent.upstreams[0].secret.sources.len(), 2);
    assert!(!agent.pins_model);

    let Step::Verb { verb, targets, .. } = &spec.steps[1] else {
        panic!("{:?}", spec.steps[1]);
    };
    assert_eq!(verb, "test");
    assert_eq!(
        targets,
        &[
            TargetRef::Label("app/tests".into()),
            TargetRef::Input {
                input: "target".into()
            }
        ]
    );
    let Step::Verb { affected, when, .. } = &spec.steps[2] else {
        panic!("{:?}", spec.steps[2]);
    };
    assert!(affected);
    assert_eq!(
        when,
        &[Condition::Touches {
            globs: vec!["app/**".into()]
        }]
    );

    let Step::Review {
        agent,
        target,
        reuse,
        ..
    } = &spec.steps[3]
    else {
        panic!("{:?}", spec.steps[3]);
    };
    assert_eq!(target.as_deref(), Some("app/app"));
    assert_eq!(*reuse, Reuse::Run);
    assert_eq!(agent.model.as_deref(), Some("opus"));
    assert!(agent
        .args
        .windows(2)
        .any(|pair| pair == ["--model", "{model}"]));
    assert_eq!(agent.upstreams[0].header, "x-api-key");

    let Step::Require {
        conditions,
        else_back_to,
        ..
    } = &spec.steps[4]
    else {
        panic!("{:?}", spec.steps[4]);
    };
    assert_eq!(else_back_to.as_deref(), Some("write"));
    assert!(matches!(&conditions[1], Condition::AnyOf { conditions } if conditions.len() == 2));

    let Step::Action { effect, .. } = &spec.steps[5] else {
        panic!("{:?}", spec.steps[5]);
    };
    assert!(effect.push && !effect.merges);
    assert_eq!(effect.protected_paths, [".github/**"]);
    assert_eq!(effect.apply.argv[..3], ["gh", "pr", "create"]);
    assert!(effect
        .apply
        .argv
        .contains(&"Fix #{input:issue.number}".to_owned()));
    let token = &effect.apply.secrets["GH_TOKEN"];
    assert_eq!(token.name, "forge-write");
    assert_eq!(token.sources.len(), 3);
    token.validate().unwrap();

    let Step::Require { conditions, .. } = &spec.steps[6] else {
        panic!("{:?}", spec.steps[6]);
    };
    assert!(matches!(
        &conditions[0],
        Condition::Observed { name, approval: true, .. } if name == "approved"
    ));
    let Step::Action { effect, .. } = &spec.steps[7] else {
        panic!("{:?}", spec.steps[7]);
    };
    assert!(effect.merges);
    assert!(effect
        .apply
        .argv
        .contains(&"--match-head-commit".to_owned()));

    let Step::Action { effect, sees, .. } = &spec.on_failure[0] else {
        panic!("{:?}", spec.on_failure[0]);
    };
    assert_eq!(sees, &["review"]);
    assert_eq!(effect.apply.timeout_seconds, 5);
    assert_eq!(effect.observe.timeout_seconds, 120);

    let provider = analyze(root, loop_target).unwrap();
    assert_eq!(provider["target_kind"], "loop");
    assert_eq!(provider["steps"][6], "require_2");
}

#[test]
fn loop_validation_reports_each_rule_as_a_diagnostic() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    let write = r#"        edit("write", agent = amp(prompt = "write.md")),"#;
    for (steps, code, repair) in [
        (
            format!("{write}\n        test(),\n        test(),"),
            "loop_step_name_duplicate",
            "test(..., name = \"test_2\")",
        ),
        (
            format!("{write}\n        test(),\n        require(passed(\"test\"), else_back_to = \"test\"),"),
            "loop_else_back_to_invalid",
            "else_back_to = \"write\"",
        ),
        (
            format!("{write}\n        test(),\n        require(passed(\"tset\")),"),
            "loop_condition_unknown_step",
            "passed(\"test\")",
        ),
        (
            format!("{write}\n        require(passed(\"test\")),\n        test(),"),
            "loop_condition_step_not_before",
            "before",
        ),
        (
            format!("        test(),\n{write}\n        lint(when = failed(\"test\")),"),
            "loop_when_crosses_edit",
            "edit(\"write\", ...)",
        ),
        (
            format!("{write}\n        test(),\n        require(clear(\"test\")),"),
            "loop_clear_step_kind",
            "passed(\"test\")",
        ),
        (
            format!("{write}\n        test(),\n        require(answered(\"test\")),"),
            "loop_answered_step_kind",
            "ask_person(",
        ),
        (
            format!("{write}\n        review(\"review\", agent = claude(prompt = \"r.md\"), sees = [\"writ\"]),"),
            "loop_sees_invalid",
            "sees = [\"write\"]",
        ),
        (
            "        edit(\"write\"),".to_owned(),
            "loop_edit_needs_agent_or_command",
            "command = [",
        ),
        (
            format!("{write}\n        test(),\n        require(passed(\"test\")),\n        merge(),"),
            "loop_merge_without_approval",
            "require(approved()",
        ),
        (
            format!("{write}\n        action(\"announce\", effect = effect(observe = command([\"true\"]), apply = command([\"true\"]))),"),
            "loop_action_without_approval",
            "without_approval = True",
        ),
        (
            format!("        require(granted(\"send\", by = \"maintainers\")),\n{write}\n        require(granted(\"send\", by = \"leads\")),\n        test(),"),
            "loop_grant_name_duplicate",
            "granted(\"send_2\", by = \"leads\")",
        ),
        (
            format!("{write}\n        test(),\n        require(any_of(passed(\"test\"), granted(\"skip\", by = \"leads\"))),"),
            "loop_granted_placement",
            "require(granted(\"skip\", by = \"leads\"))",
        ),
        (
            format!("{write}\n        test(when = granted(\"skip\", by = \"leads\")),"),
            "loop_granted_placement",
            "right before the steps it should guard",
        ),
    ] {
        let target = load_loop(root, &steps);
        let error = analyze(root, &target).unwrap_err();
        let diagnostic = &AnalysisFailure::find(&error)
            .unwrap_or_else(|| panic!("{steps}: {error:#}"))
            .diagnostic;
        assert_eq!(diagnostic.code, code, "{steps}: {diagnostic:?}");
        assert_eq!(diagnostic.target.as_deref(), Some("loops/fix"));
        assert!(
            diagnostic.repairs.iter().any(|text| text.contains(repair)),
            "{steps}: {diagnostic:?}"
        );
    }

    let approved = format!(
        "{write}\n        require(approved(), else_back_to = \"write\"),\n        merge(),"
    );
    analyze(root, &load_loop(root, &approved)).unwrap();
}

#[test]
fn on_failure_accepts_only_actions() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("loops")).unwrap();
    std::fs::write(
        root.join("loops/struo.star"),
        "loop(name = \"fix\", steps = [test()], on_failure = [test(name = \"again\")])\n",
    )
    .unwrap();
    let target = struo_frontend::load_graph_workspace(root)
        .unwrap()
        .into_iter()
        .find(|target| target.label.id == "loops/fix")
        .unwrap();
    let error = analyze(root, &target).unwrap_err();
    assert_eq!(
        AnalysisFailure::find(&error).unwrap().diagnostic.code,
        "loop_on_failure_not_action"
    );
}

#[test]
fn a_granted_require_parses_into_its_condition() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    let write = r#"        edit("write", agent = amp(prompt = "write.md")),"#;
    let granted = format!(
        "        require(granted(\"send-code\", by = \"maintainers\", for_run = True)),\n{write}"
    );
    let target = load_loop(root, &granted);
    analyze(root, &target).unwrap();
    let spec = LoopSpec::from_attrs(&target.attrs).unwrap();
    let Step::Require { conditions, .. } = &spec.steps[0] else {
        panic!("{spec:?}");
    };
    assert_eq!(
        conditions[0],
        Condition::Granted {
            name: "send-code".into(),
            by: "maintainers".into(),
            for_run: true,
        }
    );
}

#[test]
fn loop_helpers_refuse_malformed_values_when_the_file_loads() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    for (steps, expected) in [
        (
            "        edit(\"write\", command = \"cargo update\"),",
            "not one string",
        ),
        ("        require(\"test\"),", "takes conditions"),
        (
            "        edit(\"w\", agent = amp(prompt = \"p.md\"), when = [secret(\"x\", source = secret_from_env(\"X\"))]),",
            "takes conditions",
        ),
    ] {
        std::fs::create_dir_all(root.join("loops")).unwrap();
        std::fs::write(
            root.join("loops/struo.star"),
            format!("loop(name = \"fix\", steps = [\n{steps}\n])\n"),
        )
        .unwrap();
        let error = struo_frontend::load_graph_workspace(root)
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{steps}: {error}");
    }
    std::fs::write(
        root.join("loops/struo.star"),
        "s = secret(\"forge-write\", sources = [secret_from_file(\"/etc/token\", json_path = \"a.b\"), secret_from_command([\"gh\", \"auth\", \"token\"], timeout_seconds = 10)])\nloop(name = \"fix\", steps = [action(\"notify\", effect(observe = command([\"true\"], secrets = {\"TOKEN\": s}), apply = command([\"true\"])))])\n",
    )
    .unwrap();
    let target = struo_frontend::load_graph_workspace(root)
        .unwrap()
        .into_iter()
        .find(|target| target.label.id == "loops/fix")
        .unwrap();
    let spec = LoopSpec::from_attrs(&target.attrs).unwrap();
    let Step::Action { effect, .. } = &spec.steps[0] else {
        panic!("{spec:?}");
    };
    let secret = &effect.observe.secrets["TOKEN"];
    assert_eq!(
        serde_json::to_value(secret).unwrap(),
        serde_json::json!({
            "name": "forge-write",
            "sources": [
                {"kind": "file", "path": "/etc/token", "json_path": "a.b"},
                {"kind": "command", "argv": ["gh", "auth", "token"], "timeout_seconds": 10},
            ],
        })
    );
}

#[test]
fn loop_helper_names_stay_free_for_files_that_define_their_own() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("pkg")).unwrap();
    std::fs::write(
        root.join("pkg/defs.star"),
        "def merge(name):\n    filegroup(name = name, srcs = [])\n",
    )
    .unwrap();
    std::fs::write(
        root.join("pkg/struo.star"),
        "load(\"pkg/defs.star\", \"merge\")\n\ndef test(name):\n    merge(name)\n\nbuild = \"lib\"\ntest(build)\n",
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(root).unwrap();
    assert!(graph.iter().any(|target| target.label.id == "pkg/lib"));
}

/// Writes `source` as `loops/struo.star` and loads the function of its loop.
fn load_function(root: &Path, source: &str) -> LoopFunction {
    std::fs::create_dir_all(root.join("loops")).unwrap();
    std::fs::write(root.join("loops/struo.star"), source).unwrap();
    LoopFunction::load(root, "loops", "fix").unwrap()
}

fn function(root: &Path, body: &str) -> LoopFunction {
    load_function(
        root,
        &format!("def run_it(inputs):\n{body}\nloop(name = \"fix\", run = run_it)\n"),
    )
}

/// Runs `function` to its end. `outcome` decides every call by its key, as
/// whether it is ok and what it returns. Yields the calls that ran, with
/// those that ran together in one entry.
fn drive(
    function: &LoopFunction,
    inputs: &serde_json::Value,
    outcome: impl Fn(&str) -> (bool, serde_json::Value),
) -> (Vec<String>, Vec<RecordedCall>, Progress) {
    let mut calls = Vec::new();
    let mut ran = Vec::new();
    let mut commits = 0;
    loop {
        // Every round reads the record back, as a new process would.
        let stored = serde_json::to_string(&calls).unwrap();
        calls = serde_json::from_str(&stored).unwrap();
        let changed = ["app/main.rs".to_owned()];
        let progress = function.advance(inputs, &mut calls, &changed, &commits.to_string());
        if progress != Progress::Pending {
            return (ran, calls, progress);
        }
        let mut together = Vec::new();
        for recorded in calls.iter_mut().filter(|call| call.outcome.is_none()) {
            let key = recorded.call.key();
            let (ok, output) = outcome(&key);
            if matches!(recorded.call.step(), Some(Step::Edit { .. })) {
                commits += 1;
            }
            recorded.outcome = Some(CallOutcome {
                ok,
                revision: commits.to_string(),
                output: Some(output),
                note: None,
                reason: (!ok).then(|| serde_json::json!(key.clone())),
            });
            together.push(key);
        }
        assert!(!together.is_empty(), "waits for nothing after {ran:?}");
        ran.push(together.join("+"));
    }
}

#[test]
fn a_loop_function_runs_checks_together_and_sends_reasons_back() {
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prelude/examples/loop-fix-issue/workflows/struo.star"),
    )
    .unwrap()
    .replace("name = \"fix-issue\"", "name = \"fix\"");
    let workspace = TempDir::new().unwrap();
    let function = load_function(workspace.path(), &source);
    let inputs = serde_json::json!({"issue": {"number": 7}});
    // The first review has findings, and the first person requests changes.
    let (ran, calls, progress) = drive(&function, &inputs, |key| {
        (
            !matches!(key, "review" | "approval"),
            serde_json::Value::Null,
        )
    });
    assert_eq!(progress, Progress::Finished);
    assert_eq!(
        ran,
        [
            "write",
            "test+review",
            "write:2",
            "test:2+review:2",
            "open_pull_request",
            "approval",
            "write:3",
            "test:3+review:3",
            "open_pull_request:2",
            "approval:2",
            "merge",
        ]
    );
    let feedback = |key: &str| {
        let call = calls.iter().find(|call| call.call.key() == key).unwrap();
        call.call
            .feedback
            .iter()
            .map(|index| calls[*index].call.key())
            .collect::<Vec<_>>()
    };
    assert_eq!(feedback("write"), [""; 0]);
    assert_eq!(feedback("write:2"), ["test", "review"]);
    assert_eq!(feedback("write:3"), ["approval"]);

    let (ran, _, progress) = drive(&function, &inputs, |key| {
        (!key.starts_with("test"), serde_json::Value::Null)
    });
    assert_eq!(
        progress,
        Progress::Failed("no attempt was accepted".to_owned())
    );
    assert_eq!(ran.len(), 8, "{ran:?}");
}

#[test]
fn a_loop_function_follows_what_an_agent_answered() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("shared")).unwrap();
    std::fs::write(
        root.join("shared/tasks.star"),
        r#"
def do_task(task, plan, writer):
    edit("write-" + task["id"], agent = writer, sees = [plan])
    if not test(["app"], name = "test-" + task["id"]).ok:
        fail("task %s failed" % task["id"])
"#,
    )
    .unwrap();
    let function = load_function(
        root,
        r#"
load("shared/tasks.star", "do_task")

writer = amp(prompt = "write.md")

def build(inputs):
    plan = ask_agent("plan", agent = writer, output = "plan.json")
    if plan.output["kind"] == "question":
        comment_on_issue(plan.output["answer"])
        return
    for task in plan.output["tasks"]:
        do_task(task, plan, writer)
    if changed("docs/**"):
        fail("unexpected docs change")
    if changed("app/**"):
        open_pull_request(title = plan.output["title"])

loop(name = "fix", run = build)
"#,
    );
    let plan = serde_json::json!({
        "kind": "work", "title": "Use {branch}", "tasks": [{"id": "a"}, {"id": "b"}],
    });
    let (ran, calls, progress) = drive(&function, &serde_json::json!({}), |_| (true, plan.clone()));
    assert_eq!(progress, Progress::Finished);
    assert_eq!(
        ran,
        [
            "plan",
            "write-a",
            "test-a",
            "write-b",
            "test-b",
            "open_pull_request"
        ]
    );
    // What an agent wrote reaches the command as text, not as a placeholder.
    let Some(Step::Action { effect, .. }) = calls.last().unwrap().call.step() else {
        panic!("{:?}", calls.last());
    };
    assert_eq!(effect.apply.literals["title"], "Use {branch}");
    assert!(!effect.apply.argv.contains(&"Use {branch}".to_owned()));

    let answer = serde_json::json!({"kind": "question", "answer": "It is 4."});
    let (ran, _, progress) = drive(&function, &serde_json::json!({}), |_| {
        (true, answer.clone())
    });
    assert_eq!(progress, Progress::Finished);
    assert_eq!(ran, ["plan", "comment_on_issue"]);

    assert_eq!(
        LoopFunction::files(root, "loops").unwrap(),
        [
            "loops/struo.star".to_owned(),
            "shared/tasks.star".to_owned()
        ]
        .into()
    );
}

#[test]
fn a_loop_function_that_misuses_a_step_fails_with_the_fix() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    for (body, expected) in [
        (
            "    test([\"app\"])\n    open_pull_request(title = \"x\")",
            "before the function read the result of `test`",
        ),
        ("    test([\"app\"])", "returned without reading `test`"),
        (
            "    if passed(\"test\"):\n        merge()",
            "read its `.ok`",
        ),
        ("    require(approved())", "`steps` list"),
        ("    test([input(\"target\")])", "read inputs[\"target\"]"),
        ("    test([\"app\"], when = [])", "call test under an `if`"),
        ("    edit(\"write\")", "exactly one of `agent` or `command`"),
        (
            "    edit(\"write\", command = [\"true\"], feedback = \"tests\")",
            "`feedback` takes what a step returned",
        ),
        (
            "    edit(\"write\", command = [\"true\"], sees = [\"plan\"])",
            "`sees` takes what a step returned",
        ),
        (
            "    edit(\"write:2\", command = [\"true\"])",
            "use `-` instead",
        ),
        (
            "    if test([\"app\"]).passed:\n        merge()",
            "has no attribute `passed`",
        ),
        (
            "    for i in range(2000):\n        changed(\"app/**\")",
            "bound its loops",
        ),
    ] {
        let function = function(root, body);
        let (_, _, progress) = drive(&function, &serde_json::json!({}), |key| {
            (key != "test", serde_json::Value::Null)
        });
        let Progress::Failed(reason) = progress else {
            panic!("{body}: {progress:?}");
        };
        assert!(reason.contains(expected), "{body}: {reason}");
        // It names the project's line, not the built-in step's.
        assert!(
            reason.starts_with("loops/struo.star:") || expected.starts_with("returned"),
            "{body}: {reason}"
        );
    }

    let advisory = function(
        root,
        "    test([\"app\"], advisory = True)\n    open_pull_request(title = \"x\")",
    );
    let (ran, _, progress) = drive(&advisory, &serde_json::json!({}), |_| {
        (false, serde_json::Value::Null)
    });
    assert_eq!(progress, Progress::Finished);
    assert_eq!(ran, ["test", "open_pull_request"]);
}

#[test]
fn a_loop_takes_a_function_or_steps_and_says_which_fields_belong_to_steps() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("loops")).unwrap();
    let load = |arguments: &str| {
        std::fs::write(
            root.join("loops/struo.star"),
            format!("def go(inputs):\n    pass\nloop(name = \"fix\", {arguments})\n"),
        )
        .unwrap();
        struo_frontend::load_graph_workspace(root)
    };
    for (arguments, expected) in [
        ("run = go, steps = [test()]", "does not take `steps`"),
        ("run = go, max_retries = 2", "for attempt in range(4)"),
        ("run = go, on_failure = [merge()]", "before fail(...)"),
        ("run = \"go\"", "takes a function"),
        (
            "steps = [edit(\"w\", command = [\"true\"], feedback = \"x\")]",
            "work only inside the function",
        ),
        (
            "steps = [changed(\"app/**\")]",
            "call it inside the function",
        ),
    ] {
        let error = load(arguments).unwrap_err().to_string();
        assert!(error.contains(expected), "{arguments}: {error}");
    }
    let target = load("run = go, protected_paths = [\"ci/**\"]")
        .unwrap()
        .into_iter()
        .find(|target| target.label.id == "loops/fix")
        .unwrap();
    assert!(target.diagnostics.is_empty(), "{:?}", target.diagnostics);
    let spec = LoopSpec::from_attrs(&target.attrs).unwrap();
    assert_eq!(spec.run.as_deref(), Some("go"));
    assert_eq!(spec.protected_paths, ["ci/**", ".github/**"]);
    assert_eq!(analyze(root, &target).unwrap()["run"], "go");
}
