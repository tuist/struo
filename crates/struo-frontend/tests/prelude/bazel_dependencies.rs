use super::*;

fn eval_bazel(body: &str) -> String {
    eval_prelude_source_to_repr(format!("{}\n{body}", all_prelude_source())).unwrap()
}

fn eval_bazel_json(body: &str) -> serde_json::Value {
    serde_json::from_str(&eval_bazel(body)).unwrap()
}

#[test]
#[allow(clippy::too_many_lines)]
fn bazel_native_discovery_requests_only_known_pending_producers_even_when_ids_repeat() {
    let state = r#"
state = {"prefix": "fast_native_", "result": "fast_result", "round": 3,
    "tool": {}, "files": {}, "trees": {}, "ready": [],
    "request": {"operation": "aquery", "selected": {"repositories": {
        "a+": {"state": "ready", "producer": "fetch_a", "root": "repos/a+"},
        "b+": {"state": "pending", "producer": "fetch_b"},
        "unused+": {"state": "pending", "producer": "fetch_unused"},
    }}}}
outcome = {"format": 1, "status": "error", "exit_code": 3, "repositories": [{"canonical_name": "b+", "producer": "fetch_b"}]}
context = {"label": {"package": ""}, "args": dict(state, stage = "fast_native_3"),
    "inputs": {"fast_native_3": [{"kind": "tree", "output": ".struo/out/fast_native_3/result", "files": {"outcome.json": _json_encode(outcome)}}]}}
"#;
    let result = eval_bazel_json(&format!(
        "{state}\nresult = _json_encode(bazel_native_discovery_expand(context))"
    ));
    assert_eq!(
        result["deferred"][0]["after"],
        serde_json::json!(["fetch_b"])
    );
    assert!(result.get("targets").is_none());
    let progress = eval_bazel_json(&format!(
        r#"{state}
context["args"] = dict(state, waiting = {{"b+": "fetch_b"}})
context["inputs"] = {{"fetch_b": [{{"kind": "tree", "output": ".struo/out/fetch_b/result", "files": {{"outcome.json": _json_encode({{"format": 1, "status": "complete", "exit_code": 0, "repository": "b+"}})}}}}]}}
result = _json_encode(bazel_native_repositories_ready(context))
"#
    ));
    assert_eq!(
        progress["targets"][0]["attrs"]["_native_request"]["selected"]["repositories"]["b+"]
            ["state"],
        "ready"
    );
    assert_eq!(
        progress["targets"][0]["attrs"]["_native_request"]["selected"]["repositories"]["unused+"]
            ["state"],
        "pending"
    );
    assert_eq!(
        progress["targets"][0]["attrs"]["_native_trees"]["repos/b+"],
        ".struo/out/fetch_b/result/repository"
    );
    assert_eq!(
        progress["deferred"][0]["after"],
        serde_json::json!(["./fast_native_4"])
    );
    for (change, expected) in [
        (
            "outcome['repositories'][0]['producer'] = 'unrelated'",
            "producer binding",
        ),
        (
            "outcome['repositories'][0]['canonical_name'] = 'unknown+'",
            "producer binding",
        ),
        ("outcome['repositories'] = []", "native Bazel failed"),
        (
            "outcome['repositories'] = [{'canonical_name': 'a+', 'producer': 'fetch_a'}]",
            "already ready",
        ),
        (
            "outcome['status'] = 'complete'",
            "invalid completion record",
        ),
    ] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\n{state}\n{change}\ncontext['inputs']['fast_native_3'][0]['files']['outcome.json'] = _json_encode(outcome)\nresult = _json_encode(bazel_native_discovery_expand(context))",
            all_prelude_source()
        )).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    for outcome in [
        serde_json::json!({"format": 1, "status": "error", "exit_code": 1, "repository": "b+"}),
        serde_json::json!({"format": 1, "status": "complete", "exit_code": 0, "repository": "a+"}),
        serde_json::json!({"format": 1, "status": "complete", "exit_code": 0}),
    ] {
        let error = eval_prelude_source_to_repr(format!(
            r#"{}
{state}
context["args"] = dict(state, waiting = {{"b+": "fetch_b"}})
context["inputs"] = {{"fetch_b": [{{"kind": "tree", "output": ".struo/out/fetch_b/result", "files": {{"outcome.json": {outcome:?}}}}}]}}
result = _json_encode(bazel_native_repositories_ready(context))
"#,
            all_prelude_source(), outcome = outcome.to_string(),
        )).unwrap_err();
        assert!(
            error.contains("did not complete its declared repository"),
            "{error}"
        );
    }
    let complete = eval_bazel_json(&format!(
        r#"{state}
context["inputs"]["fast_native_3"][0]["files"] = {{"outcome.json": _json_encode({{"format": 1, "status": "complete", "exit_code": 0}}), "stdout.txt": "{{\"actions\": []}}"}}
result = _json_encode(bazel_native_discovery_expand(context))
"#
    ));
    assert!(complete.get("deferred").is_none());
    assert_eq!(complete["targets"][0]["name"], "fast_result");
    assert_eq!(
        complete["targets"][0]["deps"],
        serde_json::json!(["./fast_native_3"])
    );
    assert_eq!(complete["targets"][0]["attrs"]["_phase"], "native_result");
}

#[test]
fn bazel_native_stage_declares_pipe_only_uncached_confined_execution() {
    let directory = TempDir::new().unwrap();
    let source = format!(
        r#"{}
ctx = {{"label": {{"package": "app", "name": "native", "id": "app/native"}}, "attr": {{
    "_phase": "native",
    "_native_tool": {{"install_base": "/native/install", "bridge": "/native/bridge.jar", "driver": "/native/driver.py", "python": "/usr/bin/python3"}},
    "_native_tool_env": {{"LD_LIBRARY_PATH": "/tools/python/lib", "SHARED": "launcher"}},
    "_native_request": {{"operation": "query", "expression": "deps(//:fast)", "selected": {{"format": 1}}, "flags": ["--keep_going"], "env": {{"SHARED": "client"}}}},
    "_native_files": {{"BUILD.bazel": "BUILD.bazel", ".bazelrc": ".bazelrc"}},
    "_native_trees": {{"repos/lib+": ".struo/out/fetch_lib/result/repository"}},
}}, "deps": [], "scratch_dir": ".struo/tmp/analysis/native"}}
result = repr(_bazel_module_resolution_impl(ctx))
"#,
        all_prelude_source()
    );
    let store = AnalysisStore::new(
        directory.path().to_path_buf(),
        "app".into(),
        ".struo/out/native".into(),
    );
    let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    result.unwrap();
    let command = store
        .actions
        .iter()
        .find(|action| !action.argv.is_empty())
        .unwrap();
    assert_eq!(command.sandbox.as_deref(), Some("read-only-workspace"));
    assert_eq!(command.network.as_deref(), Some("deny"));
    assert!(!command.cacheable);
    assert!(!command.inherit_parent_env);
    assert_eq!(command.env["LD_LIBRARY_PATH"], "/tools/python/lib");
    assert_eq!(command.env["SHARED"], "launcher");
    assert!(!command.intermediate);
    assert_eq!(command.outputs.len(), 2);
    assert!(command.stdout.as_ref().unwrap().ends_with("result.zip"));
    assert!(command.stderr.as_ref().unwrap().ends_with("receipt.json"));
    assert!(store.actions.iter().any(|action| matches!(
        action.operation,
        Some(DeclaredActionOperation::ExtractArchive { .. })
    )));
    assert!(store.actions.iter().any(|action| matches!(
        &action.operation,
        Some(DeclaredActionOperation::CopyPath { sources, .. })
            if sources == &["app/BUILD.bazel"]
    )));
    assert!(store.actions.iter().any(|action| matches!(
        &action.operation,
        Some(DeclaredActionOperation::CopyPath { sources, .. })
            if sources == &["app/.bazelrc"]
    )));
    assert!(store.actions.iter().any(|action| matches!(
        &action.operation,
        Some(DeclaredActionOperation::CopyPath { sources, mode: DeclaredCopyPathMode::Tree, .. })
            if sources == &[".struo/out/fetch_lib/result/repository"]
    )));
    let source = format!(
        r#"{}
result = repr(_bazel_module_resolution_impl({{"label": {{"package": "app", "id": "app/result"}}, "attr": {{"_phase": "native_result", "_native_result_path": ".struo/out/native/result"}}}}))
"#,
        all_prelude_source()
    );
    let (store, result) = with_active_store(
        AnalysisStore::new(
            directory.path().to_path_buf(),
            "app".into(),
            ".struo/out/result".into(),
        ),
        || eval_prelude_source_to_repr(source),
    );
    result.unwrap();
    assert!(matches!(
        &store.actions[0].operation,
        Some(DeclaredActionOperation::CopyPath { sources, mode: DeclaredCopyPathMode::Tree, .. })
            if sources == &[".struo/out/native/result"]
    ));
}

#[test]
fn bazel_extension_catalog_derives_native_names_and_keeps_module_owned_repo_rules() {
    let result = eval_bazel_json(
        r#"
def parse(source, is_root = False):
    return _bazel_evaluate_module(source, evaluate_starlark, "9.3.3", is_root = is_root, isolated_extensions = True)
root = parse("module(name = 'app')\nbazel_dep(name = 'lib', version = '2', repo_name = 'renamed')\na = use_extension('@renamed//:one.bzl', 'files')\nuse_repo(a, data = 'first')\nb = use_extension('@renamed//:one.bzl', 'files')\nb.item(value = 'root')\nuse_repo(b, other = 'second')\nc = use_extension('@renamed//:two.bzl', 'files')\nd = use_extension('@renamed//:three.bzl', 'files2')\nisolated = use_extension('@renamed//:one.bzl', 'files', isolate = True)\nwrite = use_repo_rule('//:repo.bzl', 'write')\nwrite(name = 'local', text = 'root')\nunused = use_repo_rule('//:unused.bzl', 'write')", is_root = True)
lib = parse("module(name = 'lib', version = '2')\ne = use_extension('//:one.bzl', 'files')\ne.item(value = 'lib')\nuse_repo(e, 'first')\nwrite = use_repo_rule('//:repo.bzl', 'write')\nwrite(name = 'local', text = 'lib')\nwrite(name = 'dev', dev_dependency = True)")
selected = _bazel_select_modules(root, {"lib@2": lib})
catalog = _bazel_analysis_extension_catalog(selected)
reordered = catalog == _bazel_analysis_extension_catalog(dict(selected, modules = {"lib@2": selected["modules"]["lib@2"], "<root>": selected["modules"]["<root>"]}))
selected["modules"]["<root>"]["name"] = "renamed_app"
selected["modules"]["<root>"]["repo_name"] = "renamed_app"
result = _json_encode([catalog, reordered, _bazel_analysis_extension_catalog(selected)[3]["unique_name"]])
"#,
    );
    let catalog = result[0].as_array().unwrap();
    assert_eq!(
        result[1], true,
        "the catalog must follow native BFS, not map order"
    );
    assert_eq!(
        catalog
            .iter()
            .map(|entry| entry["unique_name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "lib++files",
            "lib++files2",
            "lib++files22",
            "lib++_files+++isolated",
            "+write",
            "lib++write"
        ]
    );
    assert_eq!(result[2], "lib++_files+++isolated");
    assert_eq!(catalog[0]["label"], "@@lib+//:one.bzl");
    assert_eq!(catalog[0]["usages"].as_array().unwrap().len(), 3);
    assert_eq!(
        catalog[0]["usages"][0]["imports"],
        serde_json::json!({"data": "first"})
    );
    assert_eq!(
        catalog[0]["usages"][1]["imports"],
        serde_json::json!({"other": "second"})
    );
    assert_eq!(catalog[0]["usages"][2]["module_key"], "lib@2");
    assert_eq!(catalog[0]["tags"][0]["values"]["value"], "root");
    assert_eq!(catalog[0]["tags"][1]["values"]["value"], "lib");
    assert_eq!(
        catalog[3]["isolation"],
        serde_json::json!({"module_key":"<root>", "exported_name":"isolated"})
    );
    assert_eq!(catalog[4]["label"], "@@//:MODULE.bazel");
    assert_eq!(catalog[4]["name"], "//:repo.bzl write");
    assert_eq!(catalog[4]["repositories"], serde_json::json!(["local"]));
    assert_eq!(catalog[4]["calls"][0]["label"], "//:repo.bzl");
    assert_eq!(
        catalog[4]["calls"][0]["values"],
        serde_json::json!({"name":"local", "text":"root"})
    );
    assert_eq!(catalog[5]["calls"][0]["label"], "//:repo.bzl");
    assert_eq!(catalog[5]["repositories"], serde_json::json!(["local"]));
}

#[test]
fn bazel_workspace_enters_graph_resolution_without_invoking_native_selection() {
    let result = eval_bazel_json(
        r#"
ctx = {"label": {"package": "", "name": "bazel", "id": "bazel"}, "configuration_preimages": {}, "attr": {
    "bazel": "/NATIVE_SELECTION_MUST_NOT_RUN",
    "native_tool": {"install_base": "/native/install", "bridge": "/native/bridge.jar", "driver": "/native/driver.py", "python": "/native/python"},
}, "files": {"MODULE.bazel": "module(name='app')\nlocal_path_override(module_name='bazel_tools', path='tools')", "MODULE.bazel.lock": "{}", "tools/MODULE.bazel": "module(name='bazel_tools')", "BUILD.bazel": "filegroup(name='fast')"}}
result = _json_encode(_bazel_workspace_resolver(ctx))
"#,
    );
    assert_eq!(result["roots"], serde_json::json!(["./bazel_ready"]));
    let selection = &result["targets"][0]["attrs"]["_selected"];
    assert_eq!(
        selection["modules"]["<root>"]["deps"]["bazel_tools"],
        "bazel_tools@"
    );
    assert_eq!(selection["modules"]["bazel_tools@"]["name"], "bazel_tools");
    assert_eq!(
        result["deferred"][0]["after"],
        serde_json::json!(["./bazel_selected"])
    );
}

#[test]
fn bazel_selected_module_dependency_order_survives_deferred_json_round_trips() {
    let result = eval_bazel_json(
        r#"
root = _bazel_evaluate_module("module(name='app')\nbazel_dep(name='z', version='1')\nbazel_dep(name='a', version='1')", evaluate_starlark, "9.3.3", is_root=True)
available = {name + "@1": _bazel_evaluate_module("module(name=" + repr(name) + ", version='1')", evaluate_starlark, "9.3.3") for name in ['z', 'a']}
selected = json_decode(_json_encode(_bazel_select_modules(root, available)))
repositories = {name + '+': {'state': 'pending', 'producer': 'fetch_' + name} for name in ['z', 'a']}
result = _json_encode(_bazel_selected_analysis_input(selected, repositories))
"#,
    );
    assert_eq!(
        result["modules"][0]["dependency_order"],
        serde_json::json!(["z", "a"])
    );
    assert_eq!(result["modules"][1]["key"], "z@1");
    assert_eq!(result["modules"][2]["key"], "a@1");
}

#[test]
fn bazel_generated_extension_specs_bind_all_siblings_without_reencoding_native_values() {
    let setup = r#"
root = _bazel_evaluate_module("module(name='app')\ne = use_extension('//:extension.bzl', 'files')\nuse_repo(e, renamed='data')", evaluate_starlark, "9.3.3", is_root=True)
selected = _bazel_select_modules(root, {})
catalog = _bazel_analysis_extension_catalog(selected)
repositories = {"+files+data": {"state": "pending", "producer": "fetch_data"}, "+files+unimported": {"state": "pending", "producer": "fetch_unused"}}
spec = '{"repoRuleId":"@@//:extension.bzl%write","attributes":{"settings":{"z":"\'@@literal\'","a":"second"}}}'
evaluated = {"format": 1, "unique_name": "+files", "generatedRepoSpecs": {"data": json_decode(spec), "unimported": json_decode(spec)}, "repositorySpecsJson": {"data": spec, "unimported": spec}, "canonicalRepositories": {"+files+data": "data", "+files+unimported": "unimported"}}
"#;
    let result = eval_bazel_json(&format!(
        "{setup}\nresult = _json_encode(_bazel_selected_extension_repository(selected, repositories, catalog, evaluated, '+files+data'))"
    ));
    assert_eq!(
        result["repository_evaluation"],
        serde_json::json!({
            "canonical_name": "+files+data",
            "spec_json": r#"{"repoRuleId":"@@//:extension.bzl%write","attributes":{"settings":{"z":"'@@literal'","a":"second"}}}"#,
        })
    );
    assert_eq!(
        result["extensions"][0]["repositories"],
        serde_json::json!(["data", "unimported"])
    );
    assert_eq!(
        result["repositories"]["+files+unimported"]["state"],
        "pending"
    );
    for (mutation, expected) in [
        (
            "evaluated['unique_name'] = '+other'",
            "declared regular extension",
        ),
        ("evaluated['format'] = 2", "extension result"),
        (
            "evaluated['canonicalRepositories']['+files+data'] = 'unimported'",
            "canonical repositories",
        ),
        (
            "evaluated['repositorySpecsJson'].pop('unimported')",
            "specification encodings",
        ),
        (
            "evaluated['repositorySpecsJson']['data'] = '{}'",
            "specification encodings",
        ),
        ("repositories.pop('+files+unimported')", "no producer"),
        (
            "repositories['+files+data']['state'] = 'ready'",
            "declared pending producer",
        ),
    ] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\n{setup}\n{mutation}\nresult = _json_encode(_bazel_selected_extension_repository(selected, repositories, catalog, evaluated, '+files+data'))",
            all_prelude_source()
        )).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn bazel_selected_extension_payload_preserves_dev_tags_and_ordered_literal_values() {
    let value = eval_bazel_json(
        r#"
root = _bazel_evaluate_module("module(name='app')\ne = use_extension('//:extension.bzl', 'files', dev_dependency=True)\ne.item(settings={'z': '@@literal', 'a': \"'quoted'\"})", evaluate_starlark, "9.3.3", is_root=True)
selected = _bazel_select_modules(root, {})
catalog = _bazel_analysis_extension_catalog(selected)
document = _bazel_selected_analysis_input(selected, {}, catalog)
result = _json_encode([document["extensions"][0]["tags"][0], catalog[0]["tags"][0]])
"#,
    );
    assert_eq!(value[0]["dev_dependency"], true);
    assert_eq!(
        value[0]["values_json"],
        r#"{"settings":{"z":"'@@literal'","a":"''quoted''"}}"#
    );
    assert_eq!(value[1]["values"]["settings"]["z"], "@@literal");
    assert_eq!(value[1]["values"]["settings"]["a"], "'quoted'");
}

#[test]
fn bazel_selected_analysis_uses_catalog_for_direct_rules_and_rejects_forged_names() {
    let setup = r#"
root = _bazel_evaluate_module("module(name = 'app')\nwrite = use_repo_rule('//:repo.bzl', 'write')\nwrite(name = 'data', text = 'selected')\nunused = use_repo_rule('//:unused.bzl', 'write')", evaluate_starlark, "9.3.3", is_root = True)
selected = _bazel_select_modules(root, {})
catalog = _bazel_analysis_extension_catalog(selected)
repositories = {"+write+data": {"state": "pending", "producer": "fetch_data"}}
"#;
    let result = eval_bazel_json(&format!(
        "{setup}\nresult = _json_encode(_bazel_selected_analysis_input(selected, repositories, catalog))"
    ));
    assert_eq!(result["extensions"][0]["unique_name"], "+write");
    assert_eq!(
        result["extensions"][0]["repositories"],
        serde_json::json!(["data"])
    );
    for mutation in [
        "catalog[0]['unique_name'] = '+forged'",
        "catalog[0]['repositories'] = ['unrelated']",
        "catalog[0]['usages'][0]['imports'] = {'data': 'unrelated'}",
        "catalog[0]['calls'][0]['label'] = '@@//:evil.bzl'",
        "catalog[0]['calls'][0]['values']['text'] = 'forged'",
    ] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\n{setup}\n{mutation}\nresult = _json_encode(_bazel_selected_analysis_input(selected, repositories, catalog))",
            all_prelude_source()
        )).unwrap_err();
        assert!(error.contains("does not match"), "{error}");
    }
}

#[test]
fn bazel_repository_call_payload_keeps_native_module_context_and_raw_strings() {
    let setup = r#"
root = _bazel_evaluate_module("module(name = 'app')\nbazel_dep(name = 'lib', version = '2')", evaluate_starlark, "9.3.3", is_root = True)
lib = _bazel_evaluate_module("module(name = 'lib', version = '2')\ncopy = use_repo_rule('//:repo.bzl', 'copy')\ncopy(name = 'copied', input = ':data.txt', text = '@@literal//:string')", evaluate_starlark, "9.3.3")
selected = _bazel_select_modules(root, {"lib@2": lib})
catalog = _bazel_analysis_extension_catalog(selected)
repositories = {"lib+": {"state": "ready", "producer": "fetch_lib", "root": "repos/lib"}, "lib++copy+copied": {"state": "pending", "producer": "fetch_copied"}}
"#;
    let result = eval_bazel_json(&format!(
        "{setup}\nresult = _json_encode(_bazel_selected_repository_call(selected, repositories, catalog, 'lib++copy+copied'))"
    ));
    assert_eq!(
        result["repository_evaluation"],
        serde_json::json!({
            "canonical_name":"lib++copy+copied", "original_name":"copied", "declaration_owner":"lib@2",
            "spec":{"repoRuleId":"@@lib+//:repo.bzl%copy", "attributes":{"name":"copied", "input":":data.txt", "text":"'@@literal//:string'"}}
        })
    );
    for (mutation, name, expected) in [
        ("", "lib+", "exactly one declared direct repository call"),
        ("", "unknown", "exactly one declared direct repository call"),
        (
            "repositories['lib++copy+copied']['state'] = 'ready'",
            "lib++copy+copied",
            "declared pending producer",
        ),
        (
            "catalog[0]['calls'][0]['values']['input'] = ':forged.txt'",
            "lib++copy+copied",
            "does not match its declared calls",
        ),
    ] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\n{setup}\n{mutation}\nresult = _json_encode(_bazel_selected_repository_call(selected, repositories, catalog, {name:?}))",
            all_prelude_source()
        )).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn bazel_extension_catalog_edits_do_not_mutate_selected_declarations() {
    let result = eval_bazel_json(
        r#"
root = _bazel_evaluate_module("module(name = 'app')\ne = use_extension('//:ext.bzl', 'files')\ne.item(settings = {'items': ['original']})\nwrite = use_repo_rule('//:repo.bzl', 'write')\nwrite(name = 'data', settings = {'items': ['original']})", evaluate_starlark, "9.3.3", is_root = True)
selected = _bazel_select_modules(root, {})
before = _json_encode(selected)
catalog = _bazel_analysis_extension_catalog(selected)
catalog[0]["tags"][0]["values"]["settings"]["items"].append("forged tag")
catalog[1]["calls"][0]["values"]["settings"]["items"].append("forged call")
result = _json_encode(before == _json_encode(selected))
"#,
    );
    assert_eq!(result, true);
}

#[test]
fn bazel_extension_catalog_reserves_ignored_dev_dependency_aliases() {
    for root in [true, false] {
        for dependency_first in [true, false] {
            let dependency = "bazel_dep(name = 'lib', version = '1', repo_name = 'data', dev_dependency = True)\n";
            let repository =
                "write = use_repo_rule('//:repo.bzl', 'write')\nwrite(name = 'data')\n";
            let source = format!(
                "module(name = 'app', version = '2')\n{}{}",
                if dependency_first {
                    dependency
                } else {
                    repository
                },
                if dependency_first {
                    repository
                } else {
                    dependency
                }
            );
            let error = eval_prelude_source_to_repr(format!(
                r#"{}
module = _bazel_evaluate_module({source:?}, evaluate_starlark, "9.3.3", is_root = {root}, ignore_dev = True)
parent = _bazel_evaluate_module("module(name = 'parent')\nbazel_dep(name = 'app', version = '2')", evaluate_starlark, "9.3.3", is_root = True)
selected = _bazel_select_modules(module, {{}}) if {root} else _bazel_select_modules(parent, {{"app@2": module}})
result = _json_encode(_bazel_analysis_extension_catalog(selected))
"#,
                all_prelude_source(), root = if root { "True" } else { "False" },
            )).unwrap_err();
            assert!(
                error.contains("Duplicate Bazel repository alias"),
                "{error}"
            );
        }
    }
}

#[test]
fn bazel_selected_analysis_input_preserves_bfs_aliases_and_native_registrations() {
    let result = eval_bazel_json(
        r#"
def parse(source, is_root = False):
    return _bazel_evaluate_module(source, evaluate_starlark, "9.3.3", is_root = is_root)
root = parse("module(name = 'app')\nbazel_dep(name = 'lib', version = '1', repo_name = 'renamed')\nbazel_dep(name = 'bridge', version = '1')\nregister_toolchains('//:root_tc', '//:second_tc')", is_root = True)
available = {"lib@1": parse("module(name = 'lib', version = '1')"), "lib@2": parse("module(name = 'lib', version = '2')\nregister_execution_platforms('//:exec')"), "bridge@1": parse("module(name = 'bridge', version = '1')\nbazel_dep(name = 'lib', version = '2', repo_name = 'inner')")}
selected = _bazel_select_modules(root, available)
repositories = {"lib+": {"state": "ready", "root": "trees/lib", "producer": "fetch_lib"}, "bridge+": {"state": "pending", "producer": "fetch_bridge"}}
result = _json_encode(_bazel_selected_analysis_input(selected, repositories))
"#,
    );
    assert_eq!(result["format"], 1);
    let modules = result["modules"].as_array().unwrap();
    assert_eq!(
        modules
            .iter()
            .map(|module| module["key"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["<root>", "lib@2", "bridge@1"]
    );
    assert_eq!(modules[0]["deps"]["renamed"], "lib@2");
    assert_eq!(
        modules[0]["toolchains"],
        serde_json::json!(["//:root_tc", "//:second_tc"])
    );
    assert_eq!(
        modules[1]["execution_platforms"],
        serde_json::json!(["//:exec"])
    );
    assert_eq!(modules[2]["deps"]["inner"], "lib@2");
    assert_eq!(result["repositories"]["bridge+"]["state"], "pending");
    assert!(
        result.get("files").is_none(),
        "the sealed bridge must not manufacture MODULE files or registries"
    );
}

#[test]
fn bazel_selected_analysis_requires_exact_extension_declaration_coverage() {
    let setup = r#"
root = {"name": "app", "version": "", "repo_name": "app", "deps": {}, "extensions": [{"kind": "use_extension", "attrs": {"usage": "0", "extension_bzl_file": "@app//:ext.bzl", "extension_name": "files"}}, {"kind": "use_repo", "attrs": {"usage": "0", "imports": ["data"], "renamed": {"alias": "other"}}}, {"kind": "register_toolchains", "attrs": {"patterns": ["//:tc"]}}]}
selected = {"modules": {"<root>": root}, "module_order": ["<root>"], "missing": []}
projection = {"label": "@@//:ext.bzl", "name": "files", "unique_name": "+files", "repositories": ["data", "other"], "overrides": {}, "usages": [{"module_key": "<root>", "imports": {"data": "data", "alias": "other"}, "dev_dependency": False, "declaration_label": "@app//:ext.bzl"}], "declarations": [["<root>", 0], ["<root>", 1]]}
"#;
    let result = eval_bazel_json(&format!(
        "{setup}\nresult = _json_encode(_bazel_selected_analysis_input(selected, {{}}, [projection]))"
    ));
    assert_eq!(
        result["modules"][0]["toolchains"],
        serde_json::json!(["//:tc"])
    );
    for (coverage, expected) in [
        ("[]", "complete extension and repository-rule projection"),
        (
            "[{'declarations': [['<root>', 0], ['<root>', 0]]}]",
            "projected more than once",
        ),
        (
            "[{'declarations': [['<root>', 0], ['<root>', 2]]}]",
            "does not identify an extension or repository declaration",
        ),
        (
            "[{'declarations': [['<root>', 0], ['missing@1', 0]]}]",
            "does not identify an extension or repository declaration",
        ),
        ("[dict(projection, usages = [])]", "does not match"),
        (
            "[dict(projection, usages = [{'module_key': '<root>', 'imports': {}}])]",
            "does not match",
        ),
        ("[dict(projection, name = 'wrong')]", "does not match"),
        (
            "[dict(projection, label = '@@//:wrong.bzl')]",
            "does not match",
        ),
        (
            "[dict(projection, usages = [{'module_key': 'missing@1', 'imports': {'data': 'data', 'alias': 'other'}}])]",
            "does not match",
        ),
        (
            "[dict(projection, usages = [dict(projection['usages'][0], dev_dependency = True)])]",
            "does not match",
        ),
    ] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\n{setup}\nresult = _json_encode(_bazel_selected_analysis_input(selected, {{}}, {coverage}))",
            all_prelude_source()
        ))
        .unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn bazel_selected_analysis_metadata_retains_aliases_and_only_selected_versions() {
    let result = eval_bazel_json(
        r#"
def parse(source, is_root = False):
    return _bazel_evaluate_module(source, evaluate_starlark, "9.3.3", is_root = is_root)
root = parse("module(name = 'app')\nbazel_dep(name = 'lib', version = '1', repo_name = 'renamed')\nbazel_dep(name = 'bridge', version = '1')", is_root = True)
available = {"lib@1": parse("module(name = 'lib', version = '1')"), "lib@2": parse("module(name = 'lib', version = '2')"), "bridge@1": parse("module(name = 'bridge', version = '1')\nbazel_dep(name = 'lib', version = '2', repo_name = 'inner')")}
selected = _bazel_select_modules(root, available)
result = _json_encode(_bazel_selected_analysis_metadata(selected))
"#,
    );
    let files = result["files"].as_object().unwrap();
    assert!(files["workspace/MODULE.bazel"]
        .as_str()
        .unwrap()
        .contains("bazel_dep(name = \"lib\", version = \"2\", repo_name = \"renamed\")"));
    assert!(!files.contains_key("registry/modules/lib/1/MODULE.bazel"));
    assert!(files["registry/modules/bridge/1/MODULE.bazel"]
        .as_str()
        .unwrap()
        .contains("repo_name = \"inner\""));
    assert_eq!(result["repositories"]["lib@2"], "lib+");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(
            files["registry/modules/lib/2/source.json"]
                .as_str()
                .unwrap()
        )
        .unwrap(),
        serde_json::json!({"type":"local_path", "path":"lib+"})
    );
}

#[test]
fn bazel_selected_analysis_names_follow_reachable_versions_not_override_declarations() {
    let result = eval_bazel_json(
        r#"
def parse(source, is_root = False):
    return _bazel_evaluate_module(source, evaluate_starlark, "9.3.3", is_root = is_root)
root = parse("module(name = 'app')\nbazel_dep(name = 'lib', version = '1')\nbazel_dep(name = 'bridge', version = '1')\nmultiple_version_override(module_name = 'lib', versions = ['1', '2'])", is_root = True)
available = {"lib@1": parse("module(name = 'lib', version = '1')"), "lib@2": parse("module(name = 'lib', version = '2')"), "bridge@1": parse("module(name = 'bridge', version = '1')\nbazel_dep(name = 'lib', version = '2')")}
selected = _bazel_select_modules(root, available)
both = _bazel_selected_analysis_metadata(selected)
selected["modules"].pop("lib@2")
selected["modules"]["bridge@1"]["deps"] = {"lib": "lib@1"}
one = _bazel_selected_analysis_metadata(selected)
result = _json_encode([both, one])
"#,
    );
    assert_eq!(result[0]["repositories"]["lib@1"], "lib+1");
    assert_eq!(result[0]["repositories"]["lib@2"], "lib+2");
    assert_eq!(result[1]["repositories"]["lib@1"], "lib+");
    assert!(!result[1]["files"]["workspace/MODULE.bazel"]
        .as_str()
        .unwrap()
        .contains("multiple_version_override"));
}

#[test]
fn bazel_selection_rejects_overrides_for_undiscovered_modules() {
    let error = eval_prelude_source_to_repr(format!(
        "{}\nroot = _bazel_evaluate_module(\"module(name = 'app')\\nsingle_version_override(module_name = 'ghost', version = '1')\", evaluate_starlark, '9.3.3', is_root = True)\nresult = _json_encode(_bazel_select_modules(root, {{}}))",
        all_prelude_source()
    )).unwrap_err();
    assert!(
        error.contains("override") && error.contains("ghost"),
        "{error}"
    );
}

#[test]
fn bazel_selected_analysis_rejects_escaping_names_and_empty_override_versions() {
    for (name, version, expected) in [
        ("../../escape", "1", "Invalid Bazel module name"),
        ("valid", "", "empty declared version"),
    ] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\nroot = {{'name': 'app', 'version': '', 'repo_name': 'app', 'deps': {{'dep': 'override@'}}, 'extensions': []}}\nchild = {{'name': {name:?}, 'version': {version:?}, 'repo_name': 'dep', 'deps': {{}}, 'extensions': []}}\nresult = _bazel_selected_analysis_metadata({{'modules': {{'<root>': root, 'override@': child}}, 'missing': []}})",
            all_prelude_source()
        )).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
#[ignore = "requires Bazel 9.3.3"]
fn bazel_selected_native_analysis_does_not_read_original_modules_or_unrelated_sources() {
    for (multiple_versions, non_registry) in [(false, false), (true, false), (false, true)] {
        run_selected_native_analysis(multiple_versions, non_registry);
    }
}

#[allow(clippy::too_many_lines)]
fn run_selected_native_analysis(multiple_versions: bool, non_registry: bool) {
    let mut root_source = "module(name = 'app', version = '3')\nbazel_dep(name = 'fast', version = '1', repo_name = 'renamed')\nbazel_dep(name = 'slow', version = '1')\nbazel_dep(name = 'bazel_tools')\nlocal_path_override(module_name = 'bazel_tools', path = 'never-read')".to_owned();
    if multiple_versions {
        root_source.push_str("\nbazel_dep(name = 'bridge', version = '1')\nmultiple_version_override(module_name = 'fast', versions = ['1', '2'])");
    }
    if non_registry {
        root_source.push_str("\nlocal_path_override(module_name = 'fast', path = 'original-fast')\nlocal_path_override(module_name = 'slow', path = 'original-slow')");
    }
    let selected = eval_bazel_json(&format!(
        r#"
def parse(source, is_root = False):
    return _bazel_evaluate_module(source, evaluate_starlark, "9.3.3", is_root = is_root)
root = parse({root_source:?}, is_root = True)
available = {{name + "@" + version: parse("module(name = " + repr(name) + ", version = " + repr(version) + ")") for name, version in [("fast", "1"), ("fast", "2"), ("slow", "1"), ("bazel_tools", "")]}}
available["fast@1"] = parse("module(name = 'fast', version = '1')\nbazel_dep(name = 'app', version = '3', repo_name = 'workspace')")
available["bridge@1"] = parse("module(name = 'bridge', version = '1')\nbazel_dep(name = 'fast', version = '2')")
available["fast@"] = available["fast@1"]
available["slow@"] = available["slow@1"]
result = _json_encode(_bazel_selected_analysis_metadata(_bazel_select_modules(root, available)))
"#,
    ));
    let fast_repository = selected["repositories"][if non_registry { "fast@" } else { "fast@1" }]
        .as_str()
        .unwrap();
    assert_eq!(
        fast_repository,
        if multiple_versions { "fast+1" } else { "fast+" }
    );
    let temp = TempDir::new().unwrap();
    for (path, contents) in selected["files"].as_object().unwrap() {
        let destination = temp.path().join(path);
        std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
        std::fs::write(destination, contents.as_str().unwrap()).unwrap();
    }
    let workspace = temp.path().join("workspace");
    let ready = temp.path().join("ready-fast");
    std::fs::create_dir(&ready).unwrap();
    std::fs::write(
        ready.join("MODULE.bazel"),
        "fail('ORIGINAL_MODULE_WAS_EVALUATED')",
    )
    .unwrap();
    std::fs::write(
        ready.join("BUILD.bazel"),
        "load('@workspace//:defs.bzl', 'emit')\nexports_files(['data'])",
    )
    .unwrap();
    std::fs::write(ready.join("data"), "ready").unwrap();
    std::fs::write(workspace.join("defs.bzl"), "def _impl(ctx):\n    ctx.actions.write(ctx.outputs.out, 'ready')\nemit = rule(implementation = _impl, attrs = {'srcs': attr.label_list(allow_files = True), 'out': attr.output()})\n").unwrap();
    std::fs::write(workspace.join("BUILD.bazel"), "load(':defs.bzl', 'emit')\nplatform(name = 'host')\nemit(name = 'fast', srcs = ['@renamed//:data'], out = 'fast.txt')\nemit(name = 'slow', srcs = ['@slow//:data'], out = 'slow.txt')\n").unwrap();
    let module_before = std::fs::read(workspace.join("MODULE.bazel")).unwrap();
    let native = |verb: &str, target: &str| {
        let mut command = Command::new("bazelisk");
        command
            .env("USE_BAZEL_VERSION", "9.3.3")
            .current_dir(&workspace)
            .args([
                "--batch",
                "--nosystem_rc",
                "--nohome_rc",
                "--noworkspace_rc",
            ])
            .arg(format!(
                "--output_base={}",
                temp.path().join("output-base").display()
            ))
            .args([
                verb,
                target,
                "--noshow_progress",
                "--repository_disable_download",
                "--incompatible_autoload_externally=",
                "--lockfile_mode=off",
            ])
            .arg(format!(
                "--registry=file://{}",
                temp.path().join("registry").display()
            ))
            .arg(format!(
                "--override_repository=bazel_tools={}",
                temp.path().join("metadata/bazel_tools").display()
            ))
            .arg(format!(
                "--override_repository={fast_repository}={}",
                ready.display()
            ))
            .arg(format!(
                "--override_repository=slow+={}",
                temp.path().join("absent-slow").display()
            ));
        if verb == "aquery" {
            command.args(["--host_platform=//:host", "--platforms=//:host"]);
        }
        command.output().unwrap()
    };
    let query = native("query", "//...");
    assert!(
        query.status.success(),
        "{}",
        String::from_utf8_lossy(&query.stderr)
    );
    assert!(String::from_utf8_lossy(&query.stdout).contains("//:slow"));
    let fast = native("aquery", "//:fast");
    assert!(
        fast.status.success(),
        "{}",
        String::from_utf8_lossy(&fast.stderr)
    );
    assert!(String::from_utf8_lossy(&fast.stdout).contains("fast.txt"));
    let slow = native("aquery", "//:slow");
    assert!(
        !slow.status.success(),
        "missing dependency must not be substituted"
    );
    assert!(
        String::from_utf8_lossy(&slow.stderr).contains("absent-slow"),
        "{}",
        String::from_utf8_lossy(&slow.stderr)
    );
    assert_eq!(
        std::fs::read(workspace.join("MODULE.bazel")).unwrap(),
        module_before
    );
    assert!(!workspace.join("MODULE.bazel.lock").exists());
}

#[test]
fn bazel_isolated_usages_keep_the_first_actual_top_level_binding() {
    let source = "module(name = 'app')\nfirst = use_extension('//:ext.bzl', 'files', isolate = True)\nalias = first\n_private = alias\nsecond = use_extension('//:ext.bzl', 'files', isolate = True)\nsecond_alias = second";
    let result = eval_bazel_json(&format!(
        r#"
module = _bazel_evaluate_module({source:?}, evaluate_starlark, "9.3.3", is_root = True, isolated_extensions = True)
uses = [call["attrs"] for call in module["extensions"] if call["kind"] == "use_extension"]
usage = _bazel_extension_usage(module, "@app//:ext.bzl", "files", [uses[0]["usage"]], module_key = "<root>")
result = _json_encode([uses, usage])
"#,
    ));
    assert_eq!(result[0][0]["exported_name"], "first");
    assert_eq!(result[0][1]["exported_name"], "second");
    assert_eq!(result[1]["isolationKey"], "<root>+first");
    let unbound =
        "module(name = 'app')\ncontainer = [use_extension('//:ext.bzl', 'files', isolate = True)]";
    let error = eval_prelude_source_to_repr(format!(
        "{}\nresult = repr(_bazel_evaluate_module({unbound:?}, evaluate_starlark, '9.3.3', is_root = True, isolated_extensions = True))",
        all_prelude_source()
    )).unwrap_err();
    assert!(error.contains("top-level variable"), "{error}");
    let ignored = unbound.replace("isolate = True", "isolate = True, dev_dependency = True");
    let result = eval_bazel_json(&format!(
        "result = _json_encode(_bazel_evaluate_module({ignored:?}, evaluate_starlark, '9.3.3', isolated_extensions = True))"
    ));
    assert_eq!(result["extensions"], serde_json::json!([]));
    let error = eval_prelude_source_to_repr(format!(
        "{}\nresult = repr(_bazel_evaluate_module({source:?}, evaluate_starlark, '9.3.3', is_root = True))",
        all_prelude_source()
    )).unwrap_err();
    assert!(
        error.contains("--experimental_isolated_extension_usages"),
        "{error}"
    );
}

#[test]
fn bazel_extension_evaluation_routes_loads_in_each_source_context() {
    let source = r#"load("left", left = "value")
load("right", right = "value")
load("@bazel_tools//tools/build_defs/repo:http.bzl", "http_file")
def _impl(ctx):
    http_file(name = "resolved", urls = [left, right])
files = module_extension(implementation = _impl)
"#;
    let result = eval_bazel_json(&format!(
        r#"
loads = {{"left": 'load(":defs.bzl", "value")', "right": 'load(":defs.bzl", "value")', "left-defs": 'value = "https://left.invalid/file"', "right-defs": 'value = "https://right.invalid/file"', ":defs.bzl": 'value = "https://decoy.invalid/file"'}}
aliases = {{"left": {{":defs.bzl": "left-defs"}}, "right": {{":defs.bzl": "right-defs"}}}}
result = _json_encode(_bazel_evaluate_extension({source:?}, "files", [], loads = loads, load_aliases = aliases))
"#,
    ));
    assert_eq!(
        result["repositories"]["resolved"]["attributes"]["urls"],
        serde_json::json!(["https://left.invalid/file", "https://right.invalid/file"])
    );
}

#[test]
fn bazel_extension_lock_metadata_preserves_facts_only_returns() {
    let result = eval_bazel_json(
        r#"
def lock_metadata(arguments):
    source = "def _impl(ctx):\n    return ctx.extension_metadata(" + arguments + ")\nfiles = module_extension(implementation = _impl)"
    evaluated = _bazel_evaluate_extension(source, "files", [])
    return _bazel_extension_lock_record(evaluated, "bzl", "usage", [])
result = _json_encode([lock_metadata(arguments) for arguments in ["", "facts = {}", "facts = {'seen': True}", "root_module_direct_deps = [], root_module_direct_dev_deps = []", "reproducible = True, facts = {'seen': True}"]])
"#,
    );
    assert!(result[0].get("moduleExtensionMetadata").is_none());
    assert!(result[1].get("moduleExtensionMetadata").is_none());
    assert_eq!(
        result[2]["moduleExtensionMetadata"],
        serde_json::json!({"useAllRepos":"NO","reproducible":false})
    );
    assert_eq!(
        result[3]["moduleExtensionMetadata"],
        serde_json::json!({"useAllRepos":"NO","reproducible":false,"explicitRootModuleDirectDeps":[],"explicitRootModuleDirectDevDeps":[]})
    );
    assert!(result[4].is_null());
}

#[test]
fn bazel_extension_facts_support_lookup_without_exposing_mutable_containers() {
    let source = r#"
def _impl(ctx):
    return ctx.extension_metadata(facts = {"present": "entries" in ctx.facts, "missing": "absent" in ctx.facts, "entries": ctx.facts["entries"], "default": ctx.facts.get("absent", ["fallback"]), "truthy": bool(ctx.facts)})
files = module_extension(implementation = _impl)
"#;
    let result = eval_bazel_json(&format!(
        "result = _json_encode(_bazel_evaluate_extension({source:?}, \"files\", [], facts = {{\"entries\": [\"original\"]}}))"
    ));
    assert_eq!(
        result["metadata"]["facts"],
        serde_json::json!({"present":true,"missing":false,"entries":["original"],"default":["fallback"],"truthy":true})
    );
    for operation in [
        "ctx.facts['entries'].append('changed')",
        "len(ctx.facts)",
        "list(ctx.facts)",
    ] {
        let source = format!(
            "def _impl(ctx):\n    {operation}\nfiles = module_extension(implementation = _impl)"
        );
        let error = eval_prelude_source_to_repr(format!(
            "{}\nresult = repr(_bazel_evaluate_extension({source:?}, \"files\", [], facts = {{\"entries\":[\"original\"]}}))",
            all_prelude_source()
        )).unwrap_err();
        assert!(!error.contains("not found"), "{error}");
    }
}

#[test]
fn bazel_identical_tags_keep_distinct_identity_and_frozen_fields() {
    let source = r#"
load("@bazel_tools//tools/build_defs/repo:http.bzl", "http_file")
def _impl(ctx):
    seen = []
    for tag in ctx.modules[0].tags.file:
        if tag not in seen:
            seen.append(tag)
            http_file(name = "r" + str(len(seen)), urls = [tag.url])
files = module_extension(implementation = _impl, tag_classes = {"file": tag_class(attrs = {"url": attr.string()})})
"#;
    let result = eval_bazel_json(&format!(
        "result = _json_encode(_bazel_evaluate_extension({source:?}, \"files\", [{{\"name\":\"app\",\"version\":\"\",\"is_root\":True,\"tags\":{{\"file\":[{{\"url\":\"same\"}},{{\"url\":\"same\"}}]}}}}]))"
    ));
    assert!(result["repositories"].get("r1").is_some());
    assert!(result["repositories"].get("r2").is_some());
    let mutation = "def _impl(ctx):\n    ctx.modules[0].tags.file[0].urls.append('changed')\nfiles = module_extension(implementation = _impl, tag_classes = {'file': tag_class(attrs = {'urls': attr.string_list()})})";
    let error = eval_prelude_source_to_repr(format!(
        "{}\nresult = repr(_bazel_evaluate_extension({mutation:?}, \"files\", [{{\"name\":\"app\",\"version\":\"\",\"is_root\":True,\"tags\":{{\"file\":[{{\"urls\":[\"original\"]}}]}}}}]))",
        all_prelude_source()
    )).unwrap_err();
    assert!(error.to_lowercase().contains("immutable"), "{error}");
    let forged = "def _impl(ctx):\n    return struct(struo_metadata = {})\nfiles = module_extension(implementation = _impl)";
    let error = eval_prelude_source_to_repr(format!(
        "{}\nresult = repr(_bazel_evaluate_extension({forged:?}, \"files\", []))",
        all_prelude_source()
    ))
    .unwrap_err();
    assert!(error.contains("extension_metadata"), "{error}");
}

#[test]
fn bazel_extension_facts_are_truthy_sorted_and_metadata_snapshots_arguments() {
    let source = r#"
load("@bazel_tools//tools/build_defs/repo:http.bzl", "http_file")
def _impl(ctx):
    http_file(name = "present" if ctx.facts else "absent", urls = list(ctx.facts.get("entries", {})))
    deps = ["r"]
    nested = {"z": 1, "a": 2}
    facts = {"seen": True, "entries": nested, "sequence": ("first", "second")}
    result = ctx.extension_metadata(root_module_direct_deps = deps, root_module_direct_dev_deps = [], facts = facts)
    deps.append("../invalid")
    nested.clear()
    facts.clear()
    return result
files = module_extension(implementation = _impl)
"#;
    let result = eval_bazel_json(&format!(
        "empty = _bazel_evaluate_extension({source:?}, \"files\", [])\nfilled = _bazel_evaluate_extension({source:?}, \"files\", [], facts = {{\"entries\": {{\"z\":1, \"a\":2}}}})\nresult = _json_encode([empty, filled])"
    ));
    assert!(result[0]["repositories"].get("present").is_some());
    assert_eq!(
        result[1]["repositories"]["present"]["attributes"]["urls"],
        serde_json::json!(["a", "z"])
    );
    assert_eq!(
        result[0]["metadata"]["root_module_direct_deps"],
        serde_json::json!(["r"])
    );
    assert_eq!(
        result[0]["metadata"]["facts"],
        serde_json::json!({"seen":true,"entries":{"a":2,"z":1},"sequence":["first","second"]})
    );
}

#[test]
fn bazel_generated_repository_specs_escape_native_strings_without_fabricating_labels() {
    let result = eval_bazel_json(
        r#"
source = {"@@literal-key": ["@@literal-value", "'already-quoted'", "ordinary", True, None, 2147483647, -2147483648]}
encoded = _bazel_encode_repo_attribute(source)
extension = '''load("@bazel_tools//tools/build_defs/repo:http.bzl", "http_file")
def _impl(ctx):
    http_file(name = "tool", urls = ["https://example.invalid/tool"], sha256 = "ab" * 32, canonical_id = "@@literal-id")
files = module_extension(implementation = _impl)
'''
evaluated = _bazel_evaluate_extension(extension, "files", [])
spec = evaluated["repositories"]["tool"]
pins = _bazel_http_repo_pins("http_file", "tool", spec["attributes"])
result = _json_encode([encoded, spec, pins])
"#,
    );
    assert_eq!(
        result[0],
        serde_json::json!({"'@@literal-key'": ["'@@literal-value'", "''already-quoted''", "ordinary", true, null, 2_147_483_647_i64, -2_147_483_648_i64]})
    );
    assert_eq!(result[1]["attributes"]["canonical_id"], "'@@literal-id'");
    assert!(result[1]["attributes"].get("name").is_none());
    assert_eq!(
        result[2][0]["canonical_ids"],
        serde_json::json!(["@@literal-id"])
    );
    let error = eval_prelude_source_to_repr(format!(
        "{}\nresult = repr(_bazel_encode_repo_attribute(2147483648))",
        all_prelude_source()
    ))
    .unwrap_err();
    assert!(error.contains("int32"), "{error}");
}

#[test]
fn bazel_module_captures_unknown_tags_before_later_dependencies_choose_the_provider() {
    let source = r#"module(name = "app")
bazel_dep(name = "lib", version = "1")
first = use_extension("@lib//:first.bzl", "files")
first.file(name = "one")
second = use_extension("@lib//:second.bzl", "archives")
second.archive(name = "two")
bazel_dep(name = "later", version = "1")
use_repo(first, "one")
use_repo(second, "two")
"#;
    let result = eval_bazel_json(&format!(
        r#"
root = _bazel_evaluate_module({source:?}, evaluate_starlark, "9.3.3", is_root = True)
lib1 = _bazel_evaluate_module("module(name = 'lib', version = '1')", evaluate_starlark, "9.3.3")
lib2 = _bazel_evaluate_module("module(name = 'lib', version = '2')", evaluate_starlark, "9.3.3")
later = _bazel_evaluate_module("module(name = 'later', version = '1')\nbazel_dep(name = 'lib', version = '2')", evaluate_starlark, "9.3.3")
selected = _bazel_select_modules(root, {{"lib@1": lib1, "lib@2": lib2, "later@1": later}})
result = _json_encode([root, selected])
"#
    ));
    assert_eq!(result[0]["name"], "app");
    assert_eq!(result[1]["modules"]["<root>"]["deps"]["lib"], "lib@2");
    assert_eq!(result[0]["extensions"].as_array().unwrap().len(), 6);
    let error = eval_prelude_source_to_repr(format!(
        "{}\nresult = repr(_bazel_evaluate_module(\"module(name = 'app')\\nfail('user failure')\", evaluate_starlark, \"9.3.3\"))",
        all_prelude_source()
    )).unwrap_err();
    assert!(error.contains("user failure"), "{error}");
}

#[test]
fn bazel_module_tags_retain_nested_values_and_reject_positional_arguments() {
    let source = "ext = use_extension('//:ext.bzl', 'files')\nurls = ['original']\next.file(urls = urls)\nurls.append('later')\next.file(urls = urls)";
    let result = eval_bazel_json(&format!(
        "result = _json_encode(_bazel_evaluate_module({source:?}, evaluate_starlark, \"9.3.3\", is_root = True))"
    ));
    assert_eq!(
        result["extensions"][1]["attrs"]["values"]["urls"],
        serde_json::json!(["original", "later"])
    );
    assert_eq!(
        result["extensions"][2]["attrs"]["values"]["urls"],
        serde_json::json!(["original", "later"])
    );
    let invalid = "ext = use_extension('//:ext.bzl', 'files')\next.file('positional')";
    let error = eval_prelude_source_to_repr(format!(
        "{}\nresult = repr(_bazel_evaluate_module({invalid:?}, evaluate_starlark, \"9.3.3\"))",
        all_prelude_source()
    ))
    .unwrap_err();
    assert!(error.contains("only keyword arguments"), "{error}");
}

#[test]
fn bazel_review_metadata_cannot_be_forged_or_inspected() {
    for body in [
        "return opaque_record({'struo_metadata': {'reproducible': 'invalid'}})",
        "metadata = ctx.extension_metadata(reproducible = True)\n    metadata.struo_metadata['reproducible'] = 'invalid'\n    return metadata",
    ] {
        let source = format!(
            "def _impl(ctx):\n    {body}\nfiles = module_extension(implementation = _impl)"
        );
        let result = eval_prelude_source_to_repr(format!(
            "{}\nresult = repr(_bazel_evaluate_extension({source:?}, \"files\", []))",
            all_prelude_source()
        ));
        assert!(result.is_err(), "invalid metadata accepted: {result:?}");
    }
}

#[test]
fn bazel_review_proxy_does_not_reserve_tag_names() {
    let source = "ext = use_extension('//:ext.bzl', 'files')\next._struo_usage(name = 'tool')\nuse_repo(ext, 'tool')";
    let result = eval_bazel_json(&format!(
        "result = _json_encode(_bazel_evaluate_module({source:?}, evaluate_starlark, \"9.3.3\", is_root = True))"
    ));
    assert_eq!(result["extensions"][1]["attrs"]["tag"], "_struo_usage");
    assert_eq!(
        result["extensions"][2]["attrs"]["usage"],
        result["extensions"][0]["attrs"]["usage"]
    );
    let forged = "module(name = 'app')\next = use_extension('//:ext.bzl', 'files')\nfake = []\n_struo_usages.append((fake, '1'))\nuse_repo(fake, 'tool')";
    assert!(eval_prelude_source_to_repr(format!(
        "{}\nresult = repr(_bazel_evaluate_module({forged:?}, evaluate_starlark, \"9.3.3\", is_root = True))",
        all_prelude_source()
    )).is_err());
}

#[test]
fn bazel_review_tag_conversion_uses_native_none_bool_and_int32_rules() {
    let result = eval_bazel_json(
        r#"
schema = {"url": {"type": "string", "default": "fallback", "mandatory": False, "values": []}, "enabled": {"type": "bool", "default": False, "mandatory": False, "values": []}}
result = _json_encode([_bazel_extension_tag_values(schema, {"url": None, "ignored": None, "enabled": 1}), _bazel_extension_tag_values(schema, {"enabled": 0})])
"#,
    );
    assert_eq!(
        result,
        serde_json::json!([{"url":"fallback","enabled":true}, {"url":"fallback","enabled":false}])
    );
    for value in [2_147_483_648_i64, -2_147_483_649_i64] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\nresult = repr(_bazel_extension_tag_values({{\"count\": {{\"type\": \"int\", \"default\":0, \"mandatory\":False, \"values\":[]}}}}, {{\"count\":{value}}}))",
            all_prelude_source()
        )).unwrap_err();
        assert!(
            error.contains("Invalid Bazel extension tag attribute"),
            "{error}"
        );
    }
}

#[test]
fn bazel_bzl_closure_defers_missing_sources_and_preserves_contextual_loads() {
    let result = eval_bazel_json(
        r#"
sources = {"root": 'load("left", "a")\nload("right", "b")\nload("left", c = "a")', "left": 'load(":defs.bzl", "a")', "right": 'load(":defs.bzl", "b")', "left-defs": 'a = "left"', "right-defs": 'b = "right"'}
aliases = {"left": {":defs.bzl": "left-defs"}, "right": {":defs.bzl": "right-defs"}}
pending = _bazel_bzl_closure("root", {key: source for key, source in sources.items() if key != "right-defs"}, aliases)
complete = _bazel_bzl_closure("root", sources, aliases)
left = _bazel_bzl_digest(sources["left"], [_bazel_bzl_digest(sources["left-defs"], [])])
right = _bazel_bzl_digest(sources["right"], [_bazel_bzl_digest(sources["right-defs"], [])])
result = _json_encode([pending, complete["digest"], _bazel_bzl_digest(sources["root"], [left, right, left])])
"#,
    );
    assert_eq!(result[0], serde_json::json!({"missing":["right-defs"]}));
    assert_eq!(result[1], result[2]);
    let error = eval_prelude_source_to_repr(format!(
        "{}\nresult = repr(_bazel_bzl_closure('a', {{'a':'load(\"b\", \"x\")', 'b':'load(\"a\", \"x\")'}}))",
        all_prelude_source()
    )).unwrap_err();
    assert!(error.contains("cyclic"), "{error}");
}

#[test]
fn bazel_extension_digests_preserve_native_order_and_utf16() {
    use base64::Engine as _;
    use sha2::{Digest as _, Sha256};

    let source = "ext = use_extension('//:ext.bzl', 'files')\next.file(z = [{'y':'first', 'a':'second'}], a = 1)";
    let result = eval_bazel_json(&format!(
        r#"
module = _bazel_evaluate_module({source}, evaluate_starlark, "9.3.3", is_root = True)
tag = module["extensions"][1]["attrs"]
ordered = _bazel_ordered_attributes(tag["values"], tag["attribute_order"])
left = _bazel_bzl_digest("left", [])
right = _bazel_bzl_digest("right", [])
result = _json_encode([_bazel_gson_json(ordered), _bazel_extension_usage_digest({{}}, "café🚀", [], {{}}), _bazel_bzl_digest("parent", [right, left, right]), _bazel_bzl_digest("parent", [left, right]), [_bazel_hex_base64(value) for value in ["", "00", "0011", "001122"]], _bazel_bzl_digest(None, [], source_digest = {raw_digest:?})])
"#,
        source = serde_json::to_string(source).unwrap(),
        raw_digest = hex::encode(Sha256::digest([0xff, 0x00]))
    ));
    assert_eq!(result[0], r#"{"z":[{"y":"first","a":"second"}],"a":1}"#);
    let usage = r#"{"extensionUsages":{},"extensionUniqueName":"café🚀","abridgedModules":[],"repoMappings":{},"repoOverrides":{}}"#;
    let utf16: Vec<_> = usage.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    assert_eq!(result[1], encode(&Sha256::digest(&utf16)));
    let leaf = |text: &[u8]| Sha256::digest(Sha256::digest(text)).to_vec();
    let expected = Sha256::digest(
        [
            Sha256::digest(b"parent").to_vec(),
            leaf(b"right"),
            leaf(b"left"),
            leaf(b"right"),
        ]
        .concat(),
    );
    assert_eq!(result[2], encode(&expected));
    assert_ne!(result[2], result[3]);
    assert_eq!(result[4], serde_json::json!(["", "AA==", "ABE=", "ABEi"]));
    assert_eq!(
        result[5],
        encode(&Sha256::digest(Sha256::digest([0xff, 0x00])))
    );
}

#[test]
fn bazel_review_rejects_conflicting_checksums_and_unsupported_acquisition() {
    for (attrs, expected) in [
        (
            r#"{"sha256":"11" * 32,"integrity":"sha256-" + "A" * 43 + "="}"#,
            "both",
        ),
        (
            r#"{"sha256":"00" * 32,"integrity":"sha256-" + "A" * 43 + "="}"#,
            "both",
        ),
        (r#"{"sha256":"11" * 32,"integrity":"invalid"}"#, "both"),
        (r#"{"integrity":"invalid"}"#, "Invalid"),
        (r#"{"sha256":"invalid"}"#, "Invalid"),
        (
            r#"{"sha256":"11" * 32,"remote_patches":{"https://example.invalid/fix.patch":"invalid"}}"#,
            "fix.patch",
        ),
        (
            r#"{"sha256":"11" * 32,"remote_file_urls":{"BUILD.bazel":["https://example.invalid/build"]},"remote_file_integrity":{"BUILD.bazel":"invalid"}}"#,
            "BUILD.bazel",
        ),
        (
            r#"{"sha256":"11" * 32,"remote_module_file_urls":["https://example.invalid/module"],"remote_module_file_integrity":"invalid"}"#,
            "MODULE.bazel",
        ),
        (
            r#"{"integrity":"blake3-" + "A" * 43 + "="}"#,
            "Unsupported Bazel acquisition",
        ),
    ] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\nattrs = dict({attrs}, urls = ['https://example.invalid/tool'])\nresult = repr(_bazel_http_repo_pins('http_file', 'tool', attrs))",
            all_prelude_source()
        )).expect_err(attrs);
        assert!(error.contains(expected), "{attrs}: {error}");
    }
}

#[test]
fn bazel_review_single_version_override_can_downgrade() {
    let result = eval_bazel_json(
        r#"
root = _bazel_module_from_calls([{"kind":"module","attrs":{"name":"app"}},{"kind":"bazel_dep","attrs":{"name":"lib","version":"2"}},{"kind":"single_version_override","attrs":{"module_name":"lib","version":"1"}}], is_root = True)
lib = _bazel_module_from_calls([{"kind":"module","attrs":{"name":"lib","version":"1"}}])
result = _json_encode(_bazel_select_modules(root, {"lib@1": lib}))
"#,
    );
    assert_eq!(result["modules"]["<root>"]["deps"]["lib"], "lib@1");
    assert!(result["modules"].get("lib@2").is_none());
}

#[test]
fn bazel_repository_markers_use_the_content_hash_algorithm() {
    use sha1::Digest as _;
    use sha2::Digest;
    let result = eval_bazel_json(
        r#"
result = _json_encode([_bazel_repository_cache_entry(_bazel_pin("file", "tool", ["https://example.invalid/file"], {"algorithm": algorithm, "hex": "ab" * size}, "custom-id")) for algorithm, size in [("sha1", 20), ("sha256", 32), ("sha384", 48), ("sha512", 64)]])
"#,
    );
    let expected = [
        ("sha1", 20, hex::encode(sha1::Sha1::digest(b"custom-id"))),
        (
            "sha256",
            32,
            hex::encode(sha2::Sha256::digest(b"custom-id")),
        ),
        (
            "sha384",
            48,
            hex::encode(sha2::Sha384::digest(b"custom-id")),
        ),
        (
            "sha512",
            64,
            hex::encode(sha2::Sha512::digest(b"custom-id")),
        ),
    ];
    for (entry, (algorithm, size, marker)) in result.as_array().unwrap().iter().zip(expected) {
        let directory = format!("content_addressable/{algorithm}/{}", "ab".repeat(size));
        assert_eq!(entry["file"], format!("{directory}/file"));
        assert_eq!(
            entry["markers"],
            serde_json::json!([format!("{directory}/id-{marker}")])
        );
    }
}

#[test]
fn bazel_extension_evaluates_imported_intents_and_tag_defaults() {
    let extension = r#"
load("//:helper.bzl", "emit")
def _impl(ctx):
    for mod in ctx.modules:
        for tag in mod.tags.archive:
            emit(tag.name, tag.url, tag.sha256, tag.strip_prefix)
    return ctx.extension_metadata(reproducible = True)
archives = module_extension(implementation = _impl, tag_classes = {"archive": tag_class(attrs = {
    "name": attr.string(mandatory = True),
    "url": attr.string(mandatory = True),
    "sha256": attr.string(mandatory = True),
    "strip_prefix": attr.string(default = "source"),
})})
"#;
    let helper = r#"
load("@bazel_tools//tools/build_defs/repo:http.bzl", "http_archive")
def emit(name, url, sha256, strip_prefix):
    http_archive(name = name, urls = [url], sha256 = sha256, strip_prefix = strip_prefix)
"#;
    let result = eval_bazel_json(&format!(
        r#"
evaluated = _bazel_evaluate_extension({extension:?}, "archives", [
    {{"name": "app", "version": "", "is_root": True, "tags": {{"archive": [{{"name": "first", "url": "https://example.invalid/one.tar.gz", "sha256": "1111"}}]}}}},
    {{"name": "dependency", "version": "2", "is_root": False, "tags": {{"archive": [{{"name": "second", "url": "https://example.invalid/two.tar.gz", "sha256": "2222", "strip_prefix": "custom"}}]}}}},
], loads = {{"//:helper.bzl": {helper:?}}})
result = _json_encode(evaluated)
"#
    ));
    let repositories = &result["repositories"];
    assert_eq!(
        repositories["first"]["attributes"]["strip_prefix"],
        "source"
    );
    assert_eq!(
        repositories["second"]["attributes"]["strip_prefix"],
        "custom"
    );
    assert_eq!(
        repositories["first"]["attributes"]["urls"],
        serde_json::json!(["https://example.invalid/one.tar.gz"])
    );
    assert_eq!(repositories["second"]["attributes"]["sha256"], "2222");
    assert_eq!(
        repositories["first"]["repoRuleId"],
        "@@bazel_tools//tools/build_defs/repo:http.bzl%http_archive"
    );
    assert_eq!(result["metadata"]["reproducible"], true);
}

#[test]
fn bazel_extension_rejects_invalid_tags_duplicate_repos_and_undeclared_policy() {
    let source = r#"
load("@bazel_tools//tools/build_defs/repo:http.bzl", "http_file")
def _impl(ctx):
    for mod in ctx.modules:
        for tag in mod.tags.file:
            http_file(name = tag.name, urls = [tag.url])
files = module_extension(implementation = _impl, tag_classes = {"file": tag_class(attrs = {"name": attr.string(mandatory = True), "url": attr.string()})})
"#;
    for (tags, expected) in [
        (r#"{"file":[{"url":"one"}]}"#, "Missing mandatory"),
        (
            r#"{"file":[{"name":"a","url":7}]}"#,
            "Invalid Bazel extension tag attribute",
        ),
        (
            r#"{"file":[{"name":"a","extra":"unknown"}]}"#,
            "Unknown Bazel extension tag attributes",
        ),
        (r#"{"unknown":[]}"#, "Unknown Bazel extension tag class"),
        (
            r#"{"file":[{"name":"a"},{"name":"a"}]}"#,
            "duplicate Bazel extension repository",
        ),
    ] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\nresult = repr(_bazel_evaluate_extension({source:?}, \"files\", [{{\"name\":\"app\",\"version\":\"\",\"is_root\":True,\"tags\":json_decode({tags:?})}}]))",
            all_prelude_source()
        )).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    let platform_source = source.replace(
        "implementation = _impl,",
        "implementation = _impl, os_dependent = True,",
    );
    let error = eval_prelude_source_to_repr(format!(
        "{}\nresult = repr(_bazel_evaluate_extension({platform_source:?}, \"files\", []))",
        all_prelude_source()
    ))
    .unwrap_err();
    assert!(
        error.contains("requires declared environment or platform"),
        "{error}"
    );
    let ignored_metadata = "def _impl(ctx):\n    ctx.extension_metadata(reproducible = True)\nfiles = module_extension(implementation = _impl)";
    assert!(eval_bazel_json(&format!(
        "result = _json_encode(_bazel_evaluate_extension({ignored_metadata:?}, \"files\", []))"
    ))["metadata"]
        .is_null());
}

#[test]
fn bazel_extension_validates_metadata_and_replays_declared_facts() {
    let source = r#"
load("@bazel_tools//tools/build_defs/repo:http.bzl", "http_file")
def _impl(ctx):
    http_file(name = "warm" if ctx.facts.get("seen") else "cold", urls = ["https://example.invalid/file"])
    return ctx.extension_metadata(facts = {"seen": True})
files = module_extension(implementation = _impl)
"#;
    let result = eval_bazel_json(&format!(
        "cold = _bazel_evaluate_extension({source:?}, \"files\", [])\nwarm = _bazel_evaluate_extension({source:?}, \"files\", [], facts = cold[\"metadata\"][\"facts\"])\nresult = _json_encode([cold, warm])"
    ));
    assert!(result[0]["repositories"].get("cold").is_some());
    assert!(result[1]["repositories"].get("warm").is_some());
    for (body, expected) in [
        (
            "return ctx.extension_metadata(root_module_direct_deps = ['r'])",
            "must both be specified",
        ),
        (
            "return ctx.extension_metadata(root_module_direct_deps = ['r'], root_module_direct_dev_deps = ['r'])",
            "Duplicate Bazel extension metadata",
        ),
        (
            "return ctx.extension_metadata(reproducible = 'false')",
            "metadata types",
        ),
        ("return ctx.extension_metadata(unknown = True)", "unknown"),
        (
            "http_file(name = '../outside')",
            "Invalid Bazel repository name",
        ),
        ("http_file(name = 1)", "Invalid Bazel repository name"),
        (
            "http_file(name = 'safe', canonical_id = 7)",
            "Invalid Bazel HTTP repository attribute",
        ),
        (
            "http_file(name = 'safe', unknown = True)",
            "Unsupported Bazel HTTP repository attribute",
        ),
        ("ctx.modules.clear()", "Immutable"),
    ] {
        let source = format!(
            "load(\"@bazel_tools//tools/build_defs/repo:http.bzl\", \"http_file\")\ndef _impl(ctx):\n    {body}\nfiles = module_extension(implementation = _impl)"
        );
        let error = eval_prelude_source_to_repr(format!(
            "{}\nresult = repr(_bazel_evaluate_extension({source:?}, \"files\", []))",
            all_prelude_source()
        ))
        .unwrap_err();
        assert!(
            error.to_lowercase().contains(&expected.to_lowercase()),
            "{error}"
        );
    }
}

#[test]
#[ignore = "requires Bazel 9.3.3 and python3"]
fn bazel_native_registry_oracle_accepts_starlark_selection_and_encoded_lock() {
    for isolated in [false, true] {
        run_bazel_native_registry_oracle(isolated);
    }
}

#[allow(clippy::too_many_lines)]
fn run_bazel_native_registry_oracle(isolated: bool) {
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let workspace = TempDir::new().unwrap();
    let output_root = TempDir::new().unwrap();
    let tools = workspace.path().join("tools");
    std::fs::create_dir(&tools).unwrap();
    std::fs::write(tools.join("MODULE.bazel"), "module(name = 'bazel_tools')\n").unwrap();
    let http_package = tools.join("tools/build_defs/repo");
    std::fs::create_dir_all(&http_package).unwrap();
    std::fs::write(http_package.join("BUILD.bazel"), "").unwrap();
    std::fs::write(http_package.join("http.bzl"), "def _impl(ctx):\n    pass\nhttp_file = repository_rule(implementation = _impl, attrs = {\"urls\": attr.string_list(), \"sha256\": attr.string(), \"canonical_id\": attr.string()})\n").unwrap();
    let extension_source = r#"load("@bazel_tools//tools/build_defs/repo:http.bzl", "http_file")
def _impl(ctx):
    seen = []
    for module in ctx.modules:
        for tag in module.tags._struo_usage:
            if tag not in seen:
                seen.append(tag)
                http_file(name = "tool" + str(len(seen)), urls = [tag.url], sha256 = "ab" * 32, canonical_id = "@@literal-id" + str(tag.enabled) + str(tag.count))
    return ctx.extension_metadata(facts = {"seen": True})
files = module_extension(implementation = _impl, tag_classes = {"_struo_usage": tag_class(attrs = {"url": attr.string(default = "https://example.invalid/file"), "enabled": attr.bool(), "count": attr.int(), "note": attr.string(), "settings": attr.string_dict()})})
"#;
    std::fs::write(workspace.path().join("BUILD.bazel"), "").unwrap();
    std::fs::write(workspace.path().join("ext.bzl"), extension_source).unwrap();
    let root_source = "module(name = 'app')\nbazel_dep(name = 'a', version = '1')\nbazel_dep(name = 'b', version = '1')\nlocal_path_override(module_name = 'bazel_tools', path = 'tools')\nfiles = use_extension('//:ext.bzl', 'files')\nsettings = {'z':'last'}\nfiles._struo_usage(url = None, enabled = 1, count = 2147483647, note = 'café🚀<&>\u{2028}', settings = settings)\nfiles._struo_usage(url = None, enabled = 1, count = 2147483647)\nsettings.update({'a':'first'})\nuse_repo(files, 'tool1', 'tool2')\n";
    let root_source = root_source.replace(
        "files = use_extension('//:ext.bzl', 'files')",
        if isolated {
            "files = use_extension('//:ext.bzl', 'files', isolate = True)\nalias = files"
        } else {
            "files = use_extension('//:ext.bzl', 'files')\nalias = files"
        },
    );
    std::fs::write(workspace.path().join("MODULE.bazel"), &root_source).unwrap();
    let registry = workspace.path().join("registry");
    std::fs::create_dir(&registry).unwrap();
    std::fs::write(registry.join("bazel_registry.json"), "{}").unwrap();
    let sources = [
        (
            "a@1",
            "module(name = 'a', version = '1')\nbazel_dep(name = 'c', version = '1')",
        ),
        (
            "a@2",
            "module(name = 'a', version = '2')\nbazel_dep(name = 'c', version = '2')",
        ),
        (
            "b@1",
            "module(name = 'b', version = '1')\nbazel_dep(name = 'a', version = '2')",
        ),
        (
            "c@1",
            "module(name = 'c', version = '1')\nbazel_dep(name = 'obsolete', version = '1')",
        ),
        ("c@2", "module(name = 'c', version = '2')"),
        ("obsolete@1", "module(name = 'obsolete', version = '1')"),
    ];
    for (key, source) in sources {
        let (name, version) = key.split_once('@').unwrap();
        let directory = registry.join("modules").join(name).join(version);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("MODULE.bazel"), source).unwrap();
        std::fs::write(directory.join("source.json"), r#"{"url":"https://archive.invalid/source.tar.gz","integrity":"sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}"#).unwrap();
    }
    for (name, version) in [
        ("rules_license", "1.0.0"),
        ("buildozer", "8.5.1"),
        ("platforms", "1.0.0"),
        ("zlib", "1.3.1.bcr.5"),
        ("protobuf", "33.4"),
        ("rules_java", "9.1.0"),
        ("rules_cc", "0.2.17"),
        ("rules_python", "1.7.0"),
        ("rules_shell", "0.6.1"),
        ("apple_support", "2.5.2"),
    ] {
        let directory = registry.join("modules").join(name).join(version);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("MODULE.bazel"),
            format!("module(name = {name:?}, version = {version:?})\n"),
        )
        .unwrap();
        std::fs::write(directory.join("source.json"), r#"{"url":"https://archive.invalid/source.tar.gz","integrity":"sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}"#).unwrap();
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let _server = Server(
        Command::new("python3")
            .args([
                "-m",
                "http.server",
                &address.port().to_string(),
                "--bind",
                "127.0.0.1",
                "--directory",
            ])
            .arg(&registry)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    for _ in 0..100 {
        if std::net::TcpStream::connect(address).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(std::net::TcpStream::connect(address).is_ok());
    let native = |verb: &str, mode: &str| {
        let output_base = TempDir::new().unwrap();
        Command::new("bazelisk")
            .env("USE_BAZEL_VERSION", "9.3.3")
            .current_dir(workspace.path())
            .arg("--batch")
            .arg(format!(
                "--output_user_root={}",
                output_root.path().display()
            ))
            .arg(format!("--output_base={}", output_base.path().display()))
            .args([
                "mod",
                verb,
                "--noshow_progress",
                "--repository_disable_download",
                "--incompatible_autoload_externally=",
                "--experimental_isolated_extension_usages",
            ])
            .arg(format!(
                "--override_repository=bazel_tools={}",
                tools.display()
            ))
            .arg(format!("--registry=http://{address}"))
            .arg(format!("--lockfile_mode={mode}"))
            .output()
            .unwrap()
    };
    let oracle = native("graph", "update");
    assert!(
        oracle.status.success(),
        "{}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    let printed = String::from_utf8(oracle.stdout).unwrap();
    assert!(
        printed.contains("a@2") && printed.contains("c@2"),
        "{printed}"
    );
    assert!(
        !printed.contains("c@1") && !printed.contains("obsolete@1"),
        "{printed}"
    );
    let generated = native("deps", "update");
    assert!(
        generated.status.success(),
        "{}",
        String::from_utf8_lossy(&generated.stderr)
    );
    let module_sources: serde_json::Value = sources
        .into_iter()
        .map(|(key, source)| (key.to_owned(), serde_json::Value::String(source.to_owned())))
        .collect();
    let lock_path = workspace.path().join("MODULE.bazel.lock");
    let mut lock: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&lock_path).unwrap()).unwrap();
    lock["futurePreserved"] = serde_json::json!({"opaque": ["keep", 7]});
    let result = eval_bazel_json(&format!(
        r#"
root = _bazel_evaluate_module({root_source}, evaluate_starlark, "9.3.3", is_root = True, isolated_extensions = {isolation_enabled})
sources = json_decode({sources:?})
available = {{key: _bazel_evaluate_module(source, evaluate_starlark, "9.3.3") for key, source in sources.items()}}
root["deps"].append({{"name": "bazel_tools", "version": "", "repo_name": "bazel_tools"}})
available["bazel_tools@"] = _bazel_evaluate_module("module(name = 'bazel_tools')", evaluate_starlark, "9.3.3")
selected = _bazel_select_modules(root, available)
lock = json_decode({lock:?})
tags = [_bazel_ordered_attributes(call["attrs"]["values"], call["attrs"]["attribute_order"]) for call in root["extensions"] if call["kind"] == "extension_tag"]
generated = _bazel_evaluate_extension({extension_source:?}, "files", [{{"name": "app", "version": "", "is_root": True, "tags": {{"_struo_usage": tags}}}}])
usage = _bazel_extension_usage(root, "@app//:ext.bzl", "files", [call["attrs"]["usage"] for call in root["extensions"] if call["kind"] == "use_extension"], module_key = "<root>")
usage_digest = _bazel_extension_usage_digest({{"<root>": usage}}, {unique_name:?}, [{{"name": "app", "version": "", "key": "<root>"}}], {{}})
http_source = {http_source:?}
bzl_digest = _bazel_bzl_closure("extension", {{"extension": {extension_source:?}, "http": http_source}}, {{"extension": {{"@bazel_tools//tools/build_defs/repo:http.bzl": "http"}}}})["digest"]
lock_record = _bazel_extension_lock_record(generated, bzl_digest, usage_digest, ["REPO_MAPPING:,bazel_tools bazel_tools"])
def replace_specs(lock, generated):
    matched = []
    for identity, factors in lock["moduleExtensions"].items():
        if identity.split("%")[0].endswith("//:ext.bzl") and identity.split("%")[1] == "files":
            for factor, record in factors.items():
                if record["generatedRepoSpecs"] != generated["repositories"]:
                    fail("Struo repository specs differ from native Bazel: " + repr(record["generatedRepoSpecs"]))
                if record["usagesDigest"] != usage_digest:
                    fail("Struo usage digest differs from native Bazel: " + repr([record["usagesDigest"], usage_digest]))
                if record["bzlTransitiveDigest"] != bzl_digest:
                    fail("Struo bzl digest differs from native Bazel: " + repr([record["bzlTransitiveDigest"], bzl_digest]))
                if record != lock_record:
                    fail("Struo extension lock record differs from native Bazel: " + repr([record, lock_record]))
                factors[factor] = lock_record
                matched.append(identity)
    if len(matched) != 1:
        fail("Native fixture did not evaluate its extension")
replace_specs(lock, generated)
encoded = _bazel_lock_encode(lock, lock["registryFileHashes"], lock["selectedYankedVersions"], lock["moduleExtensions"], lock.get("facts", {{}}), lock.get("factsVersions", {{}}))
result = _json_encode([selected, encoded])
"#,
        sources = module_sources.to_string(),
        lock = lock.to_string(),
        root_source = serde_json::to_string(&root_source).unwrap(),
        unique_name = if isolated {
            "+_files+++files"
        } else {
            "+files"
        },
        isolation_enabled = if isolated { "True" } else { "False" },
        http_source = std::fs::read_to_string(http_package.join("http.bzl")).unwrap()
    ));
    assert_eq!(result[0]["modules"]["<root>"]["deps"]["a"], "a@2");
    assert_eq!(result[0]["modules"]["a@2"]["deps"]["c"], "c@2");
    assert!(result[0]["modules"].get("obsolete@1").is_none());
    let encoded = result[1].as_str().unwrap();
    std::fs::write(&lock_path, encoded).unwrap();
    let accepted = native("deps", "error");
    assert!(
        accepted.status.success(),
        "{}",
        String::from_utf8_lossy(&accepted.stderr)
    );
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), encoded);
    let mut poisoned: serde_json::Value = serde_json::from_str(encoded).unwrap();
    let url = poisoned["registryFileHashes"]
        .as_object()
        .unwrap()
        .keys()
        .find(|key| key.ends_with("/a/1/MODULE.bazel"))
        .unwrap()
        .clone();
    poisoned["registryFileHashes"][url] = serde_json::Value::String("00".repeat(32));
    std::fs::write(lock_path, poisoned.to_string()).unwrap();
    assert!(
        !native("graph", "error").status.success(),
        "poisoned registry hash must fail"
    );
}

#[test]
fn bazel_lock_encoding_preserves_unknown_fields_and_replaces_observed_registry_state() {
    let result = eval_bazel_json(
        r#"
lock = {"lockFileVersion": 28, "registryFileHashes": {"https://old": "00" * 32}, "selectedYankedVersions": {}, "moduleExtensions": {}, "facts": {}, "factsVersions": {}, "future": {"keep": [1, "two"]}}
updated = _bazel_lock_encode(lock, {"https://new": "ab" * 32, "https://absent": "not found", "file:///local/MODULE.bazel": "cd" * 32, "file:/missing": "not found"}, {}, {}, {}, {})
result = _json_encode([json_decode(updated), lock])
"#,
    );
    assert_eq!(result[0]["future"], serde_json::json!({"keep": [1, "two"]}));
    assert!(result[0]["registryFileHashes"].get("https://old").is_none());
    assert_eq!(
        result[0]["registryFileHashes"]["https://new"],
        "ab".repeat(32)
    );
    assert_eq!(
        result[0]["registryFileHashes"]["https://absent"],
        "not found"
    );
    assert!(result[0]["registryFileHashes"]
        .get("file:///local/MODULE.bazel")
        .is_none());
    assert!(result[0]["registryFileHashes"]
        .get("file:/missing")
        .is_none());
    assert!(result[1]["registryFileHashes"].get("https://old").is_some());
}

#[test]
fn bazel_evaluates_module_declarations_and_keeps_extension_usage_identity() {
    let result = eval_bazel_json(
        r#"
source = '''module(name = "app")
bazel_dep(name = "lib", version = "1.0+build")
single_version_override(module_name = "lib", version = "2.0")
prod = use_extension("@lib//:ext.bzl", "tools")
dev = use_extension("@lib//:ext.bzl", "tools", dev_dependency = True)
dev.archive(name = "dev_tool", url = "https://example.test/dev")
prod.archive(name = "tool", url = "https://example.test/tool")
use_repo(dev, "dev_tool")
use_repo(prod, renamed = "tool")
'''
root = _bazel_evaluate_module(source, evaluate_starlark, "9.3.3", is_root = True)
dependency = _bazel_evaluate_module(source, evaluate_starlark, "9.3.3")
result = _json_encode([root, dependency])
"#,
    );
    assert_eq!(result[0]["deps"][0]["version"], "1.0");
    assert_eq!(result[0]["overrides"]["lib"]["version"], "2.0");
    let calls = result[0]["extensions"].as_array().unwrap();
    assert_eq!(calls.len(), 6);
    assert_eq!(calls[2]["attrs"]["usage"], calls[1]["attrs"]["usage"]);
    assert_eq!(calls[3]["attrs"]["usage"], calls[0]["attrs"]["usage"]);
    assert_eq!(calls[5]["attrs"]["renamed"]["renamed"], "tool");
    let transitive = result[1]["extensions"].as_array().unwrap();
    assert_eq!(transitive.len(), 3);
    assert_eq!(transitive[1]["attrs"]["values"]["name"], "tool");
    assert_eq!(transitive[2]["attrs"]["renamed"]["renamed"], "tool");
}

#[test]
fn bazel_module_selection_converges_before_publishing_and_prunes_old_branches() {
    let result = eval_bazel_json(
        r#"
def mod(name, version, deps = [], compatibility = 0, repo_name = None):
    attrs = {"name": name, "version": version, "compatibility_level": compatibility}
    if repo_name != None:
        attrs["repo_name"] = repo_name
    calls = [{"kind": "module", "attrs": attrs}]
    calls.extend([{"kind": "bazel_dep", "attrs": {"name": n, "version": v}} for n, v in deps])
    return _bazel_module_from_calls(calls)
root = mod("app", "", [("a", "1"), ("b", "1")], repo_name = "application")
modules = {
    "a@1": mod("a", "1", [("c", "1")]),
    "b@1": mod("b", "1", [("a", "2")]),
    "a@2": mod("a", "2", [("c", "2")]),
    "c@1": mod("c", "1", [("obsolete", "1")]),
    "obsolete@1": mod("obsolete", "1"),
}
pending = _bazel_select_modules(root, modules)
modules["c@2"] = mod("c", "2")
selected = _bazel_select_modules(root, modules)
reordered = _bazel_select_modules(root, {key: modules[key] for key in reversed(sorted(modules.keys()))})
result = _json_encode([pending, selected, selected == reordered])
"#,
    );
    assert_eq!(result[0]["missing"], serde_json::json!(["c@2"]));
    assert_eq!(result[0]["modules"], serde_json::json!({}));
    assert_eq!(result[1]["missing"], serde_json::json!([]));
    assert_eq!(result[1]["modules"]["<root>"]["deps"]["a"], "a@2");
    assert_eq!(result[1]["modules"]["a@2"]["deps"]["c"], "c@2");
    assert_eq!(result[1]["modules"]["<root>"]["repo_name"], "application");
    assert_eq!(result[1]["modules"]["a@2"]["repo_name"], "a");
    assert_eq!(
        result[1]["module_order"],
        serde_json::json!(["<root>", "a@2", "b@1", "c@2"])
    );
    assert!(result[1]["modules"].get("c@1").is_none());
    assert!(result[1]["modules"].get("obsolete@1").is_none());
    assert_eq!(result[2], true);
}

#[test]
fn bazel_selection_handles_nearest_allowed_versions_and_compatibility_backtracking() {
    let result = eval_bazel_json(
        r#"
def mod(name, version, deps = [], level = 0, overrides = []):
    return _bazel_module_from_calls([
        {"kind": "module", "attrs": {"name": name, "version": version, "compatibility_level": level}},
    ] + [{"kind": "bazel_dep", "attrs": dep} for dep in deps] + overrides, is_root = name == "app", bazel_version = "9.0.0")
modules = {"lib@" + v: mod("lib", v) for v in ["1.0", "1.3", "1.5", "2.0"]}
modules.update({name + "@1": mod(name, "1", [{"name": "lib", "version": version}]) for name, version in [("a", "1.0"), ("b", "1.3"), ("c", "1.5"), ("d", "2.0")]})
root = mod("app", "", [{"name": n, "version": "1"} for n in ["a", "b", "c", "d"]], overrides = [{"kind": "multiple_version_override", "attrs": {"module_name": "lib", "versions": ["1.3", "1.5", "2.0"]}}])
multiple = _bazel_select_modules(root, modules)
backtrack_root = mod("app", "", [{"name": "lib", "version": "1", "max_compatibility_level": 2}, {"name": "other", "version": "1"}])
backtrack = _bazel_select_modules(backtrack_root, {
    "lib@1": mod("lib", "1", level = 1),
    "lib@2": mod("lib", "2", level = 2),
    "other@1": mod("other", "1", [{"name": "lib", "version": "2"}]),
})
result = _json_encode([multiple, backtrack])
"#,
    );
    assert_eq!(result[0]["modules"]["a@1"]["deps"]["lib"], "lib@1.3");
    assert_eq!(result[0]["modules"]["b@1"]["deps"]["lib"], "lib@1.3");
    assert_eq!(result[0]["modules"]["c@1"]["deps"]["lib"], "lib@1.5");
    assert_eq!(result[0]["modules"]["d@1"]["deps"]["lib"], "lib@2.0");
    assert_eq!(result[1]["modules"]["<root>"]["deps"]["lib"], "lib@2");
    assert!(result[1]["modules"].get("lib@1").is_none());
}

#[test]
fn bazel_nodep_constraints_upgrade_existing_modules_without_introducing_new_ones() {
    let result = eval_bazel_json(
        r#"
def mod(name, version, deps = []):
    return _bazel_module_from_calls([{"kind": "module", "attrs": {"name": name, "version": version}}] + [{"kind": "bazel_dep", "attrs": d} for d in deps])
root = mod("app", "", [{"name": "lib", "version": "1"}, {"name": "helper", "version": "1"}])
helper = mod("helper", "1", [{"name": "lib", "version": "2", "repo_name": None}, {"name": "absent", "version": "9", "repo_name": None}])
selected = _bazel_select_modules(root, {"helper@1": helper, "lib@1": mod("lib", "1"), "lib@2": mod("lib", "2")})
result = _json_encode(selected)
"#,
    );
    assert_eq!(result["modules"]["<root>"]["deps"]["lib"], "lib@2");
    assert_eq!(result["modules"]["helper@1"]["deps"], serde_json::json!({}));
    assert!(result["modules"].get("absent@9").is_none());
}

#[test]
fn bazel_module_calls_preserve_extensions_and_apply_root_only_overrides() {
    let result = eval_bazel_json(
        r#"
calls = [
    {"kind": "module", "attrs": {"name": "app"}},
    {"kind": "bazel_dep", "attrs": {"name": "lib", "version": "1", "repo_name": "renamed"}},
    {"kind": "bazel_dep", "attrs": {"name": "tests", "version": "1", "dev_dependency": True}},
    {"kind": "single_version_override", "attrs": {"module_name": "lib", "version": "2+build", "patches": ["//:fix.patch"]}},
    {"kind": "use_extension", "attrs": {"extension_bzl_file": "@lib//:ext.bzl", "extension_name": "tools", "dev_dependency": True}},
]
root = _bazel_module_from_calls(calls, is_root = True)
transitive = _bazel_module_from_calls(calls)
ignored = _bazel_module_from_calls(calls, is_root = True, ignore_dev = True)
lib = _bazel_module_from_calls([{"kind": "module", "attrs": {"name": "lib", "version": "2"}}])
old = _bazel_module_from_calls([{"kind": "module", "attrs": {"name": "lib", "version": "1"}}])
selection = _bazel_select_modules(ignored, {"lib@1": old, "lib@2": lib})
result = _json_encode([root, transitive, ignored, selection])
"#,
    );
    assert_eq!(result[0]["deps"].as_array().unwrap().len(), 2);
    assert_eq!(result[1]["deps"].as_array().unwrap().len(), 1);
    assert_eq!(result[1]["overrides"], serde_json::json!({}));
    assert_eq!(result[1]["extensions"], serde_json::json!([]));
    assert_eq!(result[2]["extensions"], serde_json::json!([]));
    assert_eq!(result[0]["overrides"]["lib"]["version"], "2");
    assert_eq!(
        result[0]["overrides"]["lib"]["patches"],
        serde_json::json!(["//:fix.patch"])
    );
    assert_eq!(result[2]["overrides"], serde_json::json!({}));
    assert_eq!(result[3]["modules"]["<root>"]["deps"]["renamed"], "lib@1");
}

#[test]
fn bazel_module_declarations_follow_version_specific_levels_and_native_validation() {
    let result = eval_bazel_json(
        r#"
calls = [{"kind": "module", "attrs": {"name": "lib", "version": "1", "compatibility_level": 2}}, {"kind": "bazel_dep", "attrs": {"name": "dep", "version": "1", "repo_name": "", "max_compatibility_level": 3}}]
modern = _bazel_module_from_calls(calls, bazel_version = "9.3.3")
legacy = _bazel_module_from_calls(calls, bazel_version = "9.0.0")
injection = [{"kind": "module", "attrs": {"name": "app"}}, {"kind": "inject_repo", "attrs": {"extension_proxy": "e", "tool": "local_tool"}}]
result = _json_encode([modern, legacy, _bazel_module_from_calls(injection)["extensions"], _bazel_module_from_calls(injection, is_root = True, ignore_dev = True)["extensions"]])
"#,
    );
    assert_eq!(result[0]["compatibility_level"], 0);
    assert_eq!(result[0]["deps"][0]["max_compatibility_level"], -1);
    assert_eq!(result[0]["deps"][0]["repo_name"], "dep");
    assert_eq!(result[1]["compatibility_level"], 2);
    assert_eq!(result[1]["deps"][0]["max_compatibility_level"], 3);
    assert_eq!(result[2], serde_json::json!([]));
    assert_eq!(result[3], serde_json::json!([]));
    for (calls, expected) in [
        (
            r#"[{"kind":"module","attrs":{"name":"app"}},{"kind":"single_version_override","attrs":{"module_name":"app","version":"1"}}]"#,
            "root module",
        ),
        (
            r#"[{"kind":"module","attrs":{"name":"app"}},{"kind":"multiple_version_override","attrs":{"module_name":"lib","versions":["1"]}}]"#,
            "at least two",
        ),
        (
            r#"[{"kind":"module","attrs":{"name":"app","repo_name":"self"}},{"kind":"bazel_dep","attrs":{"name":"lib","version":"1","repo_name":"self"}}]"#,
            "repository name",
        ),
        (
            r#"[{"kind":"module","attrs":{"name":"app"}},{"kind":"bazel_dep","attrs":{"name":"tests","version":"1","repo_name":"shared","dev_dependency":True}},{"kind":"bazel_dep","attrs":{"name":"lib","version":"1","repo_name":"shared"}}]"#,
            "repository name",
        ),
        (
            r#"[{"kind":"module","attrs":{"name":"app"}},{"kind":"multiple_version_override","attrs":{"module_name":"ghost","versions":["1","2"]}}]"#,
            "nonexistent module",
        ),
    ] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\nroot = _bazel_module_from_calls({calls}, is_root = True)\nresult = _bazel_select_modules(root, {{}})", all_prelude_source()
        )).unwrap_err();
        assert!(error.contains(expected), "expected {expected}: {error}");
    }
    let error = eval_prelude_source_to_repr(format!(
        "{}\nroot = _bazel_evaluate_module(\"module(name = 'app')\\nbazel_dep(name = 'lib', version = '1')\\nmultiple_version_override(module_name = 'lib', versions = ['1', '2'])\", evaluate_starlark, '9.3.3', is_root = True)\nlib = _bazel_evaluate_module(\"module(name = 'lib', version = '1')\", evaluate_starlark, '9.3.3')\nresult = _json_encode(_bazel_select_modules(root, {{'lib@1': lib}}))",
        all_prelude_source()
    )).unwrap_err();
    assert!(
        error.contains("version absent") && error.contains("lib@2"),
        "{error}"
    );
}

#[test]
fn bazel_versions_follow_native_relaxed_order_and_reject_invalid_segments() {
    let result = eval_bazel_json(
        r#"
pairs = [["1.9", "1.10"], ["1.0-rc.9", "1.0-rc.10"], ["1.0-rc", "1.0"], ["1.0", "1.0.0"], ["1.0", "1.a"], ["1.01", "1.1"], ["1.0", ""]]
result = _json_encode([[_bazel_version_key(a) < _bazel_version_key(b) for a, b in pairs], _bazel_version("1.2+metadata")])
"#,
    );
    assert_eq!(
        result[0],
        serde_json::json!([true, true, true, true, true, true, true])
    );
    assert_eq!(result[1], "1.2");
    for version in ["1..0", "1/2", "1.0-", "1.0+", "18446744073709551616"] {
        let error = eval_prelude_source_to_repr(format!(
            "{}\nresult = _bazel_version({version:?})",
            all_prelude_source()
        ))
        .unwrap_err();
        assert!(error.contains("Bazel module version"), "{error}");
    }
}

#[test]
fn bazel_http_pins_decode_native_strings_and_include_remote_module_files() {
    let pins = eval_bazel_json(
        r#"
attrs = {
    "url": "https://origin.example/archive",
    "urls": ["https://backup.example/archive"],
    "sha256": "ab" * 32,
    "canonical_id": "'@@archive-id'",
    "remote_module_file_urls": ["https://origin.example/MODULE.bazel"],
    "remote_module_file_integrity": "sha256-" + "A" * 43 + "=",
    "remote_file_urls": {"'@@overlay'": ["https://origin.example/overlay"]},
    "remote_file_integrity": {"'@@overlay'": "sha256-" + "A" * 43 + "="},
}
pins = _bazel_http_repo_pins("http_archive", "repo", attrs)
quoted = dict(attrs, canonical_id = "''literal-id''")
label = dict(attrs, canonical_id = "@@actual_label//:value")
result = _json_encode([pins, _bazel_http_repo_pins("http_archive", "quoted", quoted)[0]["canonical_ids"], _bazel_http_repo_pins("http_archive", "label", label)])
"#,
    );
    assert_eq!(
        pins[0][0]["urls"],
        serde_json::json!([
            "https://origin.example/archive",
            "https://backup.example/archive"
        ])
    );
    assert_eq!(
        pins[0][0]["canonical_ids"],
        serde_json::json!(["@@archive-id"])
    );
    assert_eq!(pins[0][1]["kind"], "overlay");
    assert_eq!(
        pins[0][1]["canonical_ids"],
        serde_json::json!(["@@archive-id"])
    );
    assert_eq!(pins[0][2]["kind"], "module");
    assert_eq!(pins[0][2]["canonical_ids"], serde_json::json!([]));
    assert_eq!(pins[1], serde_json::json!(["'literal-id'"]));
    assert_eq!(pins[2], serde_json::json!([]));
}

#[test]
fn bazel_sri_rejects_invalid_padding_but_accepts_native_unpadded_hashes() {
    let digests = eval_bazel_json(
        r#"
result = _json_encode([
    _bazel_integrity_digest("sha256-" + "A" * 43 + "="),
    _bazel_integrity_digest("sha256-" + "A" * 43),
    _bazel_integrity_digest("sha256-" + "A" * 43 + "===="),
    _bazel_integrity_digest(" sha256-" + "A" * 43 + "="),
    _bazel_integrity_digest("sha512-" + "A" * 86 + "="),
    _bazel_integrity_digest("blake3-" + "A" * 43 + "="),
    _bazel_integrity_digest("sha384-" + "A" * 64),
])
"#,
    );
    assert_eq!(
        digests[0],
        serde_json::json!({"algorithm": "sha256", "hex": "00".repeat(32)})
    );
    assert_eq!(digests[0], digests[1]);
    assert_eq!(digests[2], serde_json::Value::Null);
    assert_eq!(digests[3], serde_json::Value::Null);
    assert_eq!(digests[4], serde_json::Value::Null);
    assert_eq!(
        digests[5],
        serde_json::json!({"algorithm": "blake3", "hex": "00".repeat(32)})
    );
    assert_eq!(
        digests[6],
        serde_json::json!({"algorithm": "sha384", "hex": "00".repeat(48)})
    );
}

#[test]
fn bazel_registry_mirror_ids_follow_native_version_and_raw_url_parts() {
    let pins = eval_bazel_json(
        r#"
source = '{"url":"https://origin.example?download=1#frag", "integrity":"sha256-' + "A" * 43 + '=", "mirror_urls":["https://backup.example/archive"]}'
registry = '{"mirrors":["https://mirror.example/", "https://mirror.example/"]}'
url = "https://registry.example/modules/example/1.0/source.json"
result = _json_encode([
    _bazel_module_source_pins(url, source, registry, bazel_version = "7.6.1")[0],
    _bazel_module_source_pins(url, source, registry, bazel_version = "8.3.0")[0],
    _bazel_module_source_pins(url, source, registry, bazel_version = "8.4.0", module_mirrors = ["https://cli.example/"])[0],
])
"#,
    );
    let mirror = "https://mirror.example/origin.example/?download=1";
    let origin = "https://origin.example?download=1#frag";
    let backup = "https://backup.example/archive";
    // Bazel before 8.4 retains duplicate registry mirrors; 8.3 introduced
    // source-specific fallback URLs; 8.4 prepends CLI mirrors and dedupes.
    assert_eq!(pins[0]["urls"], serde_json::json!([mirror, mirror, origin]));
    assert_eq!(
        pins[1]["urls"],
        serde_json::json!([mirror, mirror, origin, backup])
    );
    assert_eq!(
        pins[2]["urls"],
        serde_json::json!([
            "https://cli.example/origin.example/?download=1",
            mirror,
            origin,
            backup
        ])
    );
    for pin in pins.as_array().unwrap() {
        let urls = pin["urls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(pin["canonical_ids"], serde_json::json!([urls]));
    }
}

// Real BCR source.json for zlib 1.3.1.bcr.5, whose sha256 the lockfile pins.
const ZLIB_SOURCE_JSON: &str = r#"{
    "url": "https://github.com/madler/zlib/releases/download/v1.3.1/zlib-1.3.1.tar.gz",
    "integrity": "sha256-mpOyt9/ax3zrpaVYpYDnRmfdb+3kWFuR7vtg8Dty3yM=",
    "strip_prefix": "zlib-1.3.1",
    "patches": {
        "add_build_file.patch": "sha256-SdbiiqOKN9dcerx8E+mFC2Pd/Q2KuL67/3+50WxCJLc=",
        "module_dot_bazel.patch": "sha256-ln6iWXu370RclA0exBzU2YboB6sDIn76lsAzkNXWuvk="
    },
    "patch_strip": 0
}"#;

#[test]
fn bazel_integrity_decodes_sri_and_hex_pins_to_cache_digests() {
    let result = eval_bazel(
        r#"
result = repr([
    _bazel_integrity_digest("sha256-mpOyt9/ax3zrpaVYpYDnRmfdb+3kWFuR7vtg8Dty3yM="),
    _bazel_integrity_digest("sha512-pKvURIxJVi2CgRXROh/M6pJ/UrTVRZKX+LQ+QtqJI4vBNibkPcs43bCCSIkn7JBPtCBXRDmD6IWFF51QVRr+Yg=="),
    _bazel_integrity_digest("sha1-lcsL/Sl3x2EpjZYk5LTUxyo5l0o="),
    _bazel_integrity_digest({"sha256": "AB" * 32}),
    _bazel_integrity_digest("sha256-q6urq6urq6urq6urq6urq6urq6urq6urq6urq6ur"),
    _bazel_integrity_digest("md5-q6urq6urq6urq6urq6urqw=="),
    _bazel_integrity_digest("sha256-not*base64"),
])
"#,
    );
    assert_eq!(
        result,
        format!(
            r#"[{{"algorithm": "sha256", "hex": "9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23"}}, {{"algorithm": "sha512", "hex": "a4abd4448c49562d828115d13a1fccea927f52b4d5459297f8b43e42da89238bc13626e43dcb38ddb082488927ec904fb42057443983e88585179d50551afe62"}}, {{"algorithm": "sha1", "hex": "95cb0bfd2977c761298d9624e4b4d4c72a39974a"}}, {{"algorithm": "sha256", "hex": "{}"}}, None, None, None]"#,
            "ab".repeat(32)
        )
    );
}

#[test]
fn bazel_shared_content_keeps_all_mirrors_without_changing_cache_paths() {
    use sha2::Digest;
    let result = eval_bazel(
        r#"
digest = {"algorithm": "sha256", "hex": "c" * 64}
a = _bazel_pin("archive", "a", ["https://a.example/file", "https://mirror.example/file"], digest, "repo-a")
b = _bazel_pin("archive", "b", ["https://b.example/file", "https://mirror.example/file"], digest, "repo-b")
merged = _bazel_merge_pins([a, b])[0]
entry = _bazel_repository_cache_entry(merged)
result = repr([merged["urls"], entry["file"], entry["markers"], a["canonical_ids"], b["canonical_ids"]])
"#,
    );
    assert_eq!(
        result,
        format!(
            r#"[["https://a.example/file", "https://mirror.example/file", "https://b.example/file"], "content_addressable/sha256/{hash}/file", ["content_addressable/sha256/{hash}/id-{a}", "content_addressable/sha256/{hash}/id-{b}"], ["repo-a"], ["repo-b"]]"#,
            hash = "c".repeat(64),
            a = hex::encode(sha2::Sha256::digest(b"repo-a")),
            b = hex::encode(sha2::Sha256::digest(b"repo-b")),
        )
    );
}

#[test]
fn bazel_lockfile_pins_registry_files_and_recorded_http_repositories_for_this_host() {
    let result = eval_bazel(
        r#"
lock = json_decode('''{
  "lockFileVersion": 28,
  "registryFileHashes": {
    "https://bcr.bazel.build/bazel_registry.json": "8a28e4aff06ee60aed2a8c281907fb8bcbf3b753c91fb5a5c57da3215d5b3497",
    "https://bcr.bazel.build/modules/zlib/1.3.1.bcr.5/source.json": "22bc55c47af97246cfc093d0acf683a7869377de362b5d1c552c2c2e16b7a806",
    "https://bcr.bazel.build/modules/zlib/metadata.json": "not found"
  },
  "moduleExtensions": {
    "@@rules_rust+//crate_universe:extension.bzl%crate": {
      "general": {
        "generatedRepoSpecs": {
          "crates__serde-1.0.0": {
            "repoRuleId": "@@bazel_tools//tools/build_defs/repo:http.bzl%http_archive",
            "attributes": {"urls": ["https://static.crates.io/crates/serde/serde-1.0.0.crate"], "sha256": "ABABABABABABABABABABABABABABABABABABABABABABABABABABABABABABABAB", "type": "tar.gz"}
          },
          "crates": {
            "repoRuleId": "@@rules_rust+//crate_universe/private:crates_vendor.bzl%crates_vendor_remote_repository",
            "attributes": {"urls": ["https://never.example/hub.tar.gz"], "sha256": "CDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCDCD"}
          }
        }
      }
    },
    "@@tools+//:tools.bzl%tools": {
      "os:linux,arch:amd64": {
        "generatedRepoSpecs": {
          "linux_tool": {
            "bzlFile": "@@bazel_tools//tools/build_defs/repo:http.bzl",
            "ruleClassName": "http_archive",
            "attributes": {"url": "https://example.com/linux.tar.gz", "integrity": "sha256-q6urq6urq6urq6urq6urq6urq6urq6urq6urq6urq6s=", "remote_patches": {"https://example.com/fix.patch": "sha256-mpOyt9/ax3zrpaVYpYDnRmfdb+3kWFuR7vtg8Dty3yM="}}
          }
        }
      },
      "os:osx,arch:aarch64": {
        "generatedRepoSpecs": {
          "mac_tool": {
            "repoRuleId": "@@bazel_tools//tools/build_defs/repo:http.bzl%http_file",
            "attributes": {"urls": ["https://example.com/mac.bin"], "sha256": "EFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEF"}
          }
        }
      },
      "general": {
        "generatedRepoSpecs": {
          "tool": {
            "repoRuleId": "@@bazel_tools//tools/build_defs/repo:http.bzl%http_file",
            "attributes": {"urls": ["https://a.example/tool.bin", "https://b.example/tool.bin"], "sha256": "0101010101010101010101010101010101010101010101010101010101010101", "canonical_id": "tool-v1"}
          }
        }
      }
    }
  }
}''')
pins = _bazel_lockfile_pins(lock, {"os": "linux", "arch": "amd64"})
result = repr([[pin["kind"], pin["name"], pin["algorithm"] + ":" + pin["hex"][:8], pin["urls"], pin["canonical_ids"], _bazel_repository_cache_entry(pin)["markers"]] for pin in pins])
"#,
    );
    // Sorted by content hash. The hub repo is not an http rule, metadata.json
    // was recorded as absent, and the macOS evaluation is not this host's. The
    // serde crate and the linux archive pin equal bytes, so they share one
    // cache entry that carries both canonical id markers.
    assert_eq!(
        result,
        concat!(
            r#"[["file", "tool", "sha256:01010101", ["https://a.example/tool.bin", "https://b.example/tool.bin"], ["tool-v1"], ["content_addressable/sha256/0101010101010101010101010101010101010101010101010101010101010101/id-dc0d766981c85d12f41dec89bf8cddb4a1629265e25265ec02189226b1deebdd"]], "#,
            r#"["registry", "https://bcr.bazel.build/modules/zlib/1.3.1.bcr.5/source.json", "sha256:22bc55c4", ["https://bcr.bazel.build/modules/zlib/1.3.1.bcr.5/source.json"], [], []], "#,
            r#"["registry", "https://bcr.bazel.build/bazel_registry.json", "sha256:8a28e4af", ["https://bcr.bazel.build/bazel_registry.json"], [], []], "#,
            r#"["patch", "linux_tool", "sha256:9a93b2b7", ["https://example.com/fix.patch"], [], []], "#,
            r#"["archive", "crates__serde-1.0.0", "sha256:abababab", ["https://static.crates.io/crates/serde/serde-1.0.0.crate", "https://example.com/linux.tar.gz"], ["https://example.com/linux.tar.gz", "https://static.crates.io/crates/serde/serde-1.0.0.crate"], ["content_addressable/sha256/abababababababababababababababababababababababababababababababab/id-26ef5dd643fdbf1995104fa5fae6a762577e4550372e589d5d01690a738b2f44", "content_addressable/sha256/abababababababababababababababababababababababababababababababab/id-33a8977ae5e515492927ef99464eea922c856060a1bc743240822ebe9506ba66"]]]"#,
        )
    );
}

#[test]
fn bazel_module_sources_follow_index_registry_urls_patches_and_mirrors() {
    let result = eval_bazel(&format!(
        r#"
lock = json_decode('''{{
  "registryFileHashes": {{
    "https://bcr.bazel.build/bazel_registry.json": "not found",
    "https://bcr.bazel.build/modules/absent/1/source.json": "not found",
    "https://registry.example/bazel_registry.json": "8a28e4aff06ee60aed2a8c281907fb8bcbf3b753c91fb5a5c57da3215d5b3497",
    "https://registry.example/modules/zlib/1.3.1.bcr.5/MODULE.bazel": "0101010101010101010101010101010101010101010101010101010101010101",
    "https://registry.example/modules/zlib/1.3.1.bcr.5/source.json": "22bc55c47af97246cfc093d0acf683a7869377de362b5d1c552c2c2e16b7a806",
    "https://bcr.bazel.build/modules/git_dep/1.0/source.json": "0202020202020202020202020202020202020202020202020202020202020202"
  }}
}}''')
sources = _bazel_module_source_hints(lock)
pins = _bazel_module_source_pins(sources[1]["source_json"], '''{ZLIB_SOURCE_JSON}''', '{{"mirrors": ["https://mirror.example/"]}}', bazel_version = "9.3.3")
git = _bazel_module_source_pins(sources[0]["source_json"], '{{"type": "git_repository", "remote": "https://example.com/x.git", "commit": "abc"}}', "", bazel_version = "9.3.3")
result = repr([sources, git, [[pin["kind"], pin["name"], pin["hex"][:8], pin["urls"], _bazel_repository_cache_entry(pin)] for pin in pins]])
"#
    ));
    assert_eq!(
        result,
        concat!(
            r#"[[{"source_json": "https://bcr.bazel.build/modules/git_dep/1.0/source.json", "registry": "https://bcr.bazel.build", "registry_json": ""}, "#,
            r#"{"source_json": "https://registry.example/modules/zlib/1.3.1.bcr.5/source.json", "registry": "https://registry.example", "registry_json": "https://registry.example/bazel_registry.json"}], [], ["#,
            r#"["patch", "zlib@1.3.1.bcr.5", "49d6e28a", ["https://registry.example/modules/zlib/1.3.1.bcr.5/patches/add_build_file.patch"], {"file": "content_addressable/sha256/49d6e28aa38a37d75c7abc7c13e9850b63ddfd0d8ab8bebbff7fb9d16c4224b7/file", "markers": []}], "#,
            r#"["patch", "zlib@1.3.1.bcr.5", "967ea259", ["https://registry.example/modules/zlib/1.3.1.bcr.5/patches/module_dot_bazel.patch"], {"file": "content_addressable/sha256/967ea2597bb7ef445c940d1ec41cd4d986e807ab03227efa96c03390d5d6baf9/file", "markers": []}], "#,
            r#"["archive", "zlib@1.3.1.bcr.5", "9a93b2b7", ["https://mirror.example/github.com/madler/zlib/releases/download/v1.3.1/zlib-1.3.1.tar.gz", "https://github.com/madler/zlib/releases/download/v1.3.1/zlib-1.3.1.tar.gz"], {"file": "content_addressable/sha256/9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23/file", "markers": ["content_addressable/sha256/9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23/id-8bce68d682cc15afcda03af0e4f8adfec9b0b13ea65097d250a6b20b13f08960"]}]]]"#,
        )
    );
}

#[test]
fn bazel_registry_archive_specs_preserve_native_materialization_semantics() {
    let spec = eval_bazel_json(
        r#"
source = _json_encode({"url": "https://origin.example/pkg.tgz", "mirror_urls": ["https://backup.example/pkg.tgz"], "integrity": "sha256-" + _bazel_hex_base64("ab" * 32), "strip_prefix": "pkg-1", "archive_type": "tar.gz", "patch_strip": 2, "patches": {"z.patch": "sha256-" + _bazel_hex_base64("cd" * 32), "a.patch": "sha256-" + _bazel_hex_base64("ef" * 32)}, "overlay": {"BUILD.bazel": "sha256-" + _bazel_hex_base64("12" * 32)}})
result = _json_encode(_bazel_registry_archive_spec("https://registry.example/modules/pkg/1/source.json", source, '{"mirrors":["https://mirror.example/"]}', "9.3.3", "https://registry.example/modules/pkg/1/MODULE.bazel", "34" * 32))
"#,
    );
    assert_eq!(
        spec["repoRuleId"],
        "@@bazel_tools//tools/build_defs/repo:http.bzl%http_archive"
    );
    let attrs = &spec["attributes"];
    assert_eq!(
        attrs["urls"],
        serde_json::json!([
            "https://mirror.example/origin.example/pkg.tgz",
            "https://origin.example/pkg.tgz",
            "https://backup.example/pkg.tgz"
        ])
    );
    assert_eq!(attrs["strip_prefix"], "pkg-1");
    assert_eq!(attrs["type"], "tar.gz");
    assert_eq!(attrs["remote_patch_strip"], 2);
    assert!(
        attrs["remote_patches"]["https://registry.example/modules/pkg/1/patches/z.patch"]
            .as_str()
            .unwrap()
            .starts_with("sha256-")
    );
    assert_eq!(
        attrs["remote_file_urls"]["BUILD.bazel"],
        serde_json::json!(["https://registry.example/modules/pkg/1/overlay/BUILD.bazel"])
    );
    assert_eq!(
        attrs["remote_module_file_urls"],
        serde_json::json!(["https://registry.example/modules/pkg/1/MODULE.bazel"])
    );
    assert_eq!(
        attrs["remote_module_file_integrity"],
        "sha256-NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ="
    );
}

#[test]
fn bazel_registry_origins_follow_the_actual_selected_module_response() {
    use sha2::Digest;

    let selected = eval_bazel_json(
        r#"
root = _bazel_evaluate_module("module(name='app')\nbazel_dep(name='lib', version='1')", evaluate_starlark, "9.3.3", is_root=True)
state = {"root":root, "available":{}, "origins":{"unused@1":{"module_url":"https://obsolete.example/MODULE.bazel","module_sha256":"00" * 32}}, "indices":{}, "lock":{}, "reads":[], "lock_path":"MODULE.bazel.lock", "lock_expected":{"kind":"absent"}, "lock_hashes":{}, "registries":["https://selected.example"], "refresh_identity":"initial", "cache_only":False, "bazel_version":"9.3.3", "result":"selected", "prefix":"metadata_", "round":0}
round = _bazel_resolution_round(state)
request = round["deferred"][0]["args"]["requested"][0]
body = "module(name='lib', version='1')\n"
ctx = {"label":{"package":""}, "args":round["deferred"][0]["args"], "inputs":{request["producer"][2:]:[{"files":{"body":body, "response.json":'{"status":"ok"}'}}]}}
result = _json_encode(bazel_module_resolution_expand(ctx)["targets"][0]["attrs"]["_selected"])
"#,
    );
    assert_eq!(
        selected["registry_origins"]["lib@1"]["module_url"],
        "https://selected.example/modules/lib/1/MODULE.bazel"
    );
    assert_eq!(selected["registry_origins"].as_object().unwrap().len(), 1);
    assert_eq!(
        selected["registry_origins"]["lib@1"]["module_sha256"],
        hex::encode(sha2::Sha256::digest(b"module(name='lib', version='1')\n"))
    );
}

#[test]
fn bazel_registry_specs_keep_raw_patch_order_and_authorityless_uri_paths() {
    let value = eval_bazel_json(
        r#"
source = '{"url":"file:/srv/pkg.tgz","integrity":"sha256-NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ=","patches":{"z.patch":"sha256-NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ=","a.patch":"sha256-NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ="}}'
spec = _bazel_registry_archive_spec("https://registry.example/modules/pkg/1/source.json", source, '{"mirrors":["https://mirror.example/"]}', "9.3.3")
result = _json_encode([spec["attributes"]["urls"], list(spec["attributes"]["remote_patches"].keys())])
"#,
    );
    assert_eq!(
        value[0],
        serde_json::json!(["https://mirror.example//srv/pkg.tgz", "file:/srv/pkg.tgz"])
    );
    assert_eq!(
        value[1],
        serde_json::json!([
            "https://registry.example/modules/pkg/1/patches/z.patch",
            "https://registry.example/modules/pkg/1/patches/a.patch"
        ])
    );
}
