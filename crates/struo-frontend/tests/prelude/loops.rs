use super::*;

use struo_frontend::analysis::{AnalysisEngine, AnalysisFailure, AnalysisOptions};
use struo_frontend::loops::{Condition, LoopSpec, Reuse, Step, TargetRef};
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
