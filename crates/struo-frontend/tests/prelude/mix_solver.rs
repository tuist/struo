use super::{all_prelude_source, eval_prelude_string_function_in};
use serde_json::{json, Value};

#[cfg(unix)]
#[path = "mix_owned_loading.rs"]
mod owned_loading;

#[test]
fn mix_publication_snapshots_keep_portable_guards_without_windows_posix_modes() {
    for platform in ["windows", "linux", "macos"] {
        let source = format!(
            r#"{}
def host_os():
    return {platform:?}
def workspace_root():
    return "C:/repo" if host_os() == "windows" else "/repo"
def host_path_exists(path):
    return path.endswith("/project")
def host_symlink_target(path):
    return ""
def host_read_dir(path, exclude = []):
    return [name for name in ["mix.exs", "_build", "data.txt"] if name not in exclude]
def host_file_sha256(path):
    if not path.endswith("/project/data.txt"):
        fail("Unexpected file hash: " + path)
    return "2" * 64
def host_path_mode(path):
    if host_os() == "windows":
        fail("host_path_mode requires POSIX permissions")
    return 0o750
def host_file_mode(path):
    if host_os() == "windows":
        fail("host_file_mode requires POSIX permissions")
    return 0o640
def snapshot():
    ctx = {{"label": {{"package": "project"}}, "files": {{"mix.exs": "abc"}}, "configuration_preimages": {{"project/config.exs": "1" * 64, "project/optional.exs": None}}}}
    return _json_encode(_mix_publication_snapshot(ctx, ["project/mix.exs", "project/data.txt"], patterns = ["*.exs"], source_root = "project/missing"))
"#,
            all_prelude_source(),
        );
        let snapshot = eval_prelude_string_function_in(source, "snapshot", "()")
            .unwrap_or_else(|error| panic!("{platform}: {error}"));
        let mut expected = json!({
            "reads": [
                {"path": "project/config.exs", "expected": {"kind": "sha256", "digest": "1".repeat(64)}},
                {"path": "project/data.txt", "expected": {"kind": "sha256", "digest": "2".repeat(64)}},
                {"path": "project/missing", "expected": {"kind": "absent"}},
                {"path": "project/mix.exs", "expected": {"kind": "sha256", "digest": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}},
                {"path": "project/optional.exs", "expected": {"kind": "absent"}},
            ],
            "directories": [{"path": "project", "entries": ["data.txt", "mix.exs"], "exclude": [".git", ".struo", "_build", "deps", "node_modules"]}],
        });
        if platform != "windows" {
            for index in [0, 1, 3] {
                expected["reads"][index]["mode"] = json!(0o640);
            }
            expected["directories"][0]["mode"] = json!(0o750);
        }
        assert_eq!(
            serde_json::from_str::<Value>(&snapshot).unwrap(),
            expected,
            "{platform}",
        );
    }
}

#[test]
fn nested_hex_package_accepts_extracted_sources_during_graph_validation() {
    let producer = "web/mix-test-bandit-source";
    let source = format!(".struo/out/{producer}/source");
    let context = json!({
        "label": {"package": "web"},
        "after": [producer],
        "args": {"name": "mix-test-bandit", "deps": [], "attrs": {"_mix_managers": ["mix"]}},
        "inputs": {(producer): [
            {"output": source, "files": {}},
            {"output": format!(".struo/out/{producer}/package.json"), "files": {"package.json": "{}"}}
        ]}
    });
    let call = format!(
        "(mix_expand_hex_package(json_decode({})))",
        serde_json::to_string(&context.to_string()).unwrap()
    );
    let expansion = eval_prelude_string_function_in(all_prelude_source(), "_json_encode", &call)
        .expect("expand a verified Hex archive");
    let expansion: Value = serde_json::from_str(&expansion).unwrap();
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join(&source).join("lib")).unwrap();
    std::fs::write(root.path().join(&source).join("lib/bandit.ex"), "").unwrap();
    std::fs::create_dir_all(root.path().join("web")).unwrap();
    std::fs::write(
        root.path().join("struo.star"),
        format!(
            "directory(\"web\", lambda: mix_package(name = \"mix-test-bandit\", srcs = {}))\n",
            expansion["targets"][0]["srcs"]
        ),
    )
    .unwrap();
    let diagnostics = struo_frontend::validate_workspace(root.path()).unwrap();
    assert!(
        !diagnostics.iter().any(|d| d.code == "missing_source"),
        "{diagnostics:?}"
    );
    std::fs::remove_file(root.path().join(&source).join("lib/bandit.ex")).unwrap();
    let diagnostics = struo_frontend::validate_workspace(root.path()).unwrap();
    assert!(diagnostics.iter().any(|d| d.code == "missing_source"));
}

fn resolve(roots: &Value, metadata: &Value, lock: &Value) -> Value {
    let source = format!(
        "(mix_resolve(json_decode({}), json_decode({}), lock = json_decode({})))",
        serde_json::to_string(&roots.to_string()).unwrap(),
        serde_json::to_string(&metadata.to_string()).unwrap(),
        serde_json::to_string(&lock.to_string()).unwrap(),
    );
    let result =
        eval_prelude_string_function_in(all_prelude_source(), "_json_encode", &source).unwrap();
    serde_json::from_str(&result).unwrap()
}

fn release(dependencies: &Value) -> Value {
    json!({"dependencies": dependencies, "managers": ["mix"],
        "checksum": "1111111111111111111111111111111111111111111111111111111111111111",
        "outer_checksum": "2222222222222222222222222222222222222222222222222222222222222222"})
}

#[test]
#[allow(clippy::too_many_lines)]
fn mix_git_selection_preserves_matching_locks_and_peels_annotated_tags() {
    let select = |declaration: Value, prior: Value, refs: &str| {
        let arguments = format!(
            "(_mix_git_selection(json_decode({}), json_decode({}), {}))",
            serde_json::to_string(&declaration.to_string()).unwrap(),
            serde_json::to_string(&prior.to_string()).unwrap(),
            serde_json::to_string(refs).unwrap(),
        );
        let result =
            eval_prelude_string_function_in(all_prelude_source(), "_json_encode", &arguments)?;
        Ok::<Value, String>(serde_json::from_str(&result).unwrap())
    };
    let url = "https://example.com/package.git";
    let uppercase = "ABCDEF0123".repeat(4);
    let normalized = select(
        json!({"app": "package", "git": url, "ref": uppercase}),
        json!(null),
        "",
    )
    .unwrap();
    assert_eq!(normalized["revision"], uppercase.to_lowercase());
    assert_eq!(
        normalized["lock"],
        json!(["git", url, uppercase.to_lowercase(), [["ref", uppercase]]])
    );
    let old = "1".repeat(40);
    let head = "2".repeat(40);
    let tag = "3".repeat(40);
    let peeled = "4".repeat(40);
    let refs = format!(
        "ref: refs/heads/main\tHEAD\n{head}\tHEAD\n{head}\trefs/heads/main\n{tag}\trefs/tags/v1\n{peeled}\trefs/tags/v1^{{}}\n"
    );
    let declaration = json!({"app": "package", "git": url, "tag": "v1"});
    let prior = json!(["git", url, old, [["tag", "v1"]]]);
    let pinned = select(declaration.clone(), prior.clone(), &refs).unwrap();
    assert_eq!(pinned["revision"], old);
    assert_eq!(pinned["lock"], prior);
    let updated = select(declaration.clone(), json!(null), &refs).unwrap();
    assert_eq!(updated["revision"], peeled);
    assert_eq!(
        updated["lock"],
        json!(["git", url, peeled, [["tag", "v1"]]])
    );
    assert_eq!(
        select(
            json!({"app": "package", "git": url, "ref": "v1"}),
            json!(null),
            &refs
        )
        .unwrap()["revision"],
        peeled
    );
    assert_eq!(
        select(
            json!({"app": "package", "git": url, "branch": "HEAD"}),
            json!(null),
            &refs
        )
        .unwrap()["revision"],
        head
    );
    assert_eq!(
        select(json!({"app": "package", "git": url}), json!(null), &refs).unwrap()["revision"],
        head
    );
    assert_eq!(
        select(
            json!({"app": "package", "git": url, "ref": old}),
            json!(null),
            ""
        )
        .unwrap()["revision"],
        old
    );
    assert!(select(
        json!({"app": "package", "git": url, "branch": "absent"}),
        json!(null),
        &refs
    )
    .is_err());
    assert!(select(
        json!({"app": "package", "git": url, "branch": "main", "tag": "v1"}),
        json!(null),
        &refs
    )
    .is_err());
    let recursive = json!({"app": "package", "git": url, "tag": "v1", "submodules": true,
        "_mix_git_lock_options": [["tag", "v1"], ["depth", 1]]});
    let recursive_lock = json!([
        "git",
        url,
        old,
        [["tag", "v1"], ["depth", 1], ["submodules", true]]
    ]);
    assert_eq!(
        select(recursive.clone(), recursive_lock.clone(), &refs).unwrap()["lock"],
        recursive_lock
    );
    assert_eq!(
        select(recursive, json!(null), &refs).unwrap()["lock"],
        json!([
            "git",
            url,
            peeled,
            [["tag", "v1"], ["depth", 1], ["submodules", true]]
        ])
    );
    assert_eq!(
        select(
            declaration,
            json!(["git", "https://other.com/package.git", old, [["tag", "v1"]]]),
            &refs
        )
        .unwrap()["revision"],
        peeled
    );
}

#[test]
fn mix_legacy_hex_pins_require_authenticated_outer_checksums_before_acquisition() {
    let roots = json!([{"app": "parent", "requirement": "~> 1.0"}]);
    let lock = json!({"parent": ["hex", "parent", "1.2.0", "1".repeat(64), null, [], "hexpm"]});
    let missing = resolve(&roots, &json!({}), &lock);
    assert_eq!(missing["status"], "metadata", "{missing}");
    assert_eq!(missing["requests"], json!(["hexpm/parent"]));
    let solved = resolve(
        &roots,
        &json!({"hexpm/parent": {"1.2.0": release(&json!([]))}}),
        &lock,
    );
    assert_eq!(solved["status"], "solved", "{solved}");
    assert_eq!(solved["lock"]["parent"][2], "1.2.0");
    assert_eq!(solved["lock"]["parent"][7], "2".repeat(64));
    let mut changed = release(&json!([]));
    changed["checksum"] = json!("3".repeat(64));
    let refused = resolve(&roots, &json!({"hexpm/parent": {"1.2.0": changed}}), &lock);
    assert_eq!(refused["status"], "conflict", "{refused}");
}

#[test]
fn hex_repository_discovery_uses_only_the_runtime_and_forwards_hex_settings() {
    let source = format!(
        r#"{}
def host_which(name):
    if name not in ["elixir", "erl"]:
        fail("unexpected tool lookup: " + name)
    return "/tools/" + name
def host_symlink_target(path):
    return ""
def host_file_exists(path):
    return False
def host_env(name):
    return {{"HOME": "/home/user", "HEX_OFFLINE": "true", "HEX_UNSAFE_REGISTRY": "1"}}.get(name, "")
def host_command(argv, env = None, merge_stderr = False):
    if argv == ["/tools/elixir", "-e", "Mix.start()\nIO.write(Mix.path_for(:archives))"]:
        return "/home/user/.mix/archives"
    if len(argv) != 3 or argv[:2] != ["/tools/elixir", "-e"] or "Hex.Repo.get_repo" not in argv[2]:
        fail("unexpected command: " + str(argv[:2]))
    if env.get("PATH") != "/tools:/tools:/usr/bin:/bin:/usr/sbin:/sbin" or env.get("HEX_HOME") != "/home/user/.hex" or env.get("HEX_OFFLINE") != "true" or env.get("HEX_UNSAFE_REGISTRY") != "1":
        fail("Hex settings were not passed to the repository query")
    return _json_encode({{"error": "registry verification required"}})
def repository_error():
    return _mix_hex_repository()["error"]
"#,
        all_prelude_source(),
    );
    assert_eq!(
        eval_prelude_string_function_in(source, "repository_error", "()").unwrap(),
        "registry verification required"
    );
}

#[test]
fn mix_resolution_requests_repository_policy_only_for_needed_acquisition() {
    let source = format!(
        r#"{}
def defer_graph(**request):
    return request
def planned_targets(declaration, lock):
    owner = {{"label": {{"package": "", "name": "deps", "id": "deps"}}, "attrs": {{"_mix_promised_apps": [declaration["app"]]}}, "srcs": []}}
    graph = {{"environments": {{"prod": {{"mix_env": "prod", "mix_target": "host", "apps_paths": {{}}, "declarations": [declaration]}}}}, "lock": lock, "lockfile": "", "retained_terms": {{}}}}
    result = _mix_graph_locked_hex(owner, graph, round = 1)
    for request in result["deferred"]:
        if any([target["name"] in request["promises"] for target in result["targets"]]):
            fail("Acquisition producer conflicts with a promised dependency")
    return _json_encode([target["kind"] for target in result["targets"]])
"#,
        all_prelude_source(),
    );
    for (declaration, expected) in [
        (
            r#"{"app": "repository", "only": ["test"]}"#,
            "mix_resolved_dependencies",
        ),
        (
            r#"{"app": "repository", "requirement": "~> 1.0"}"#,
            "mix_repository_metadata",
        ),
        (
            r#"{"app": "remote", "git": "https://example.com/remote", "_mix_source_key": "git:remote"}"#,
            "mix_repository_metadata",
        ),
    ] {
        let lock = json!({"repository": ["hex", "repository", "1.0.0", "1".repeat(64), ["mix"], [], "hexpm", "2".repeat(64)]});
        let args = format!(
            "(json_decode({}), json_decode({}))",
            serde_json::to_string(declaration).unwrap(),
            serde_json::to_string(&lock.to_string()).unwrap(),
        );
        let targets =
            eval_prelude_string_function_in(source.clone(), "planned_targets", &args).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&targets).unwrap(),
            json!([expected])
        );
    }
}

#[test]
fn mix_deferred_local_packages_keep_native_paths_and_exclude_build_trees() {
    let source = format!(
        r#"{}
def workspace_root():
    return "/workspace"
def local_graph():
    owner = {{"label": {{"package": "app", "name": "deps", "id": "app/deps"}}, "attrs": {{"mix_env": "test"}}, "srcs": ["mix.exs", "mix.lock"]}}
    graph = {{"environments": {{"test": {{"mix_env": "test", "mix_target": "host", "apps_paths": {{}}, "declarations": [{{"app": "helper", "path": "../helper", "env": "test", "_mix_source_key": "path:helper"}}]}}}}, "lock": {{}}, "lockfile": "", "retained_terms": {{}}, "sources": {{"path:helper": {{"app": "helper", "version": "0.1.0", "mix_env": "test", "source_root": "helper", "manager": "mix", "dependencies": []}}}}}}
    result = _mix_graph_locked_hex(owner, graph, round = 1)
    targets = {{target["name"]: target for target in result["targets"]}}
    helper = targets["mix-helper"]
    inventory = helper["attrs"]["_dependency_inventory"]
    if inventory["name"] != "helper" or inventory["version"] != "0.1.0" or inventory.get("osv_ecosystem") or len(inventory["source_id"]) != 64:
        fail("Local Mix packages must retain native-only inventory identities")
    if helper["attrs"]["_mix_source_root"] != "../helper" or helper["attrs"]["_mix_immutable"]:
        fail("Local bytecode must retain its native source directory")
    if helper["attrs"]["mix_env"] != "test":
        fail("Local dependencies must use their selected environment")
    if "../helper/_build/**" not in helper["attrs"]["srcs_exclude"]:
        fail("Native dependency build directories must not affect selection")
    graph["sources"]["path:helper"]["producer"] = "./source"
    acquired = _mix_graph_locked_hex(owner, graph, round = 1)["targets"][0]
    if not acquired["attrs"]["_mix_immutable"] or acquired["dependencies"] != {{"source": ["./source"]}}:
        fail("Producer-owned sources must retain immutable staging")
    return "ok"
"#,
        all_prelude_source(),
    );
    assert_eq!(
        eval_prelude_string_function_in(source, "local_graph", "()").unwrap(),
        "ok"
    );
}

#[test]
fn mix_inventory_survives_hex_acquisition_without_guessing_private_coordinates() {
    let source = format!(
        r#"{}
def defer_graph(**request):
    return request
def inventory(url):
    owner = {{"label": {{"package": "", "name": "deps", "id": "deps"}}, "attrs": {{}}, "srcs": []}}
    graph = {{"environments": {{"prod": {{"mix_env": "prod", "mix_target": "host", "apps_paths": {{}}, "declarations": [{{"app": "alias", "hex": "real_package", "requirement": "~> 1.0"}}]}}}}, "lock": {{"alias": ["hex", "real_package", "1.2.3", "1" * 64, ["mix"], [], "hexpm", "2" * 64]}}, "lockfile": "", "retained_terms": {{}}}}
    metadata = {{"hexpm/real_package": {{"1.2.3": {{"dependencies": [], "managers": ["mix"], "checksum": "1" * 64, "outer_checksum": "2" * 64}}}}}}
    result = _mix_graph_locked_hex(owner, graph, metadata = metadata, repository = {{"url": url, "cache_home": "/cache", "offline": False}})
    request = result["deferred"][0]
    expansion = mix_expand_hex_package({{"label": owner["label"], "args": request["args"], "after": ["mix-alias-source"], "inputs": {{"mix-alias-source": [{{"output": ".struo/out/source", "files": {{}}}}, {{"output": ".struo/out/package.json", "files": {{"package.json": "{{\"managers\":[\"mix\"]}}"}}}}]}}}})
    return _json_encode(expansion["targets"][0]["attrs"]["_dependency_inventory"])
"#,
        all_prelude_source(),
    );
    let mut records = Vec::new();
    for url in [
        "https://repo.hex.pm",
        "https://user:secret@private.example/hex?token=secret",
    ] {
        let result =
            eval_prelude_string_function_in(source.clone(), "inventory", &format!("({url:?})"))
                .unwrap();
        let record: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(record["name"], "real_package");
        assert_eq!(record["version"], "1.2.3");
        assert!(!result.contains("secret"));
        records.push(record);
    }
    assert_eq!(records[0]["osv_ecosystem"], "Hex");
    assert!(records[1].get("osv_ecosystem").is_none());
    assert_ne!(records[0]["source_id"], records[1]["source_id"]);
}

#[test]
fn mix_graph_preserves_windows_volume_roots_when_mapping_path_dependencies() {
    let resolve_path = |path: &str| {
        let graph = json!({"environments": {"prod": {"mix_env": "prod", "mix_target": "host", "apps_paths": {}, "declarations": [{"app": "local", "path": path}]}}, "lock": {}, "lockfile": "", "retained_terms": {}});
        let source = format!(
            r#"{}
def host_os():
    return "windows"
def workspace_root():
    return "c:/repo"
def _mix_graph_locked_hex(ctx, graph, repository = None, round = 0):
    return {{"targets": [{{"attrs": {{"source_root": graph["environments"]["prod"]["declarations"][0]["_mix_source_root"]}}}}]}}
def mapped_source():
    owner = {{"label": {{"package": "", "name": "deps", "id": "deps"}}, "attrs": {{}}, "srcs": ["mix.exs"]}}
    graph = mix_expand_root_manifest({{"args": {{"owner": owner, "publication": {{}}, "lock_exists": False, "repository": {{}}}}, "after": ["metadata"], "inputs": {{"metadata": [{{"files": {{"manifest.json": {}}}}}]}}}})
    return graph["targets"][0]["attrs"]["source_root"]
"#,
            all_prelude_source(),
            serde_json::to_string(&graph.to_string()).unwrap(),
        );
        eval_prelude_string_function_in(source, "mapped_source", "()")
    };
    for path in ["c:/../../c:/repo/local", "c:repo/local", "c:/other/local"] {
        assert!(
            resolve_path(path).is_err(),
            "wrong Windows source accepted: {path}"
        );
    }
    for path in [
        "c:/repo/local",
        "c:/../repo/local",
        "local",
        "c:\\repo\\local",
    ] {
        assert_eq!(resolve_path(path).unwrap(), "local", "{path}");
    }
}

#[test]
fn mix_solver_rejects_divergent_compilation_options_unless_root_overridden() {
    for (option, value) in [
        ("compile", json!(false)),
        ("env", json!("dev")),
        ("manager", json!("rebar3")),
        ("_mix_app", json!(false)),
        ("system_env", json!([["FEATURE", "1"]])),
    ] {
        let mut child = json!({"app":"shared", "requirement":">= 0.0.0"});
        child[option] = value;
        let metadata = json!({
            "hexpm/a":{"1.0.0":release(&json!([child]))},
            "hexpm/b":{"1.0.0":release(&json!([{"app":"shared", "requirement":">= 0.0.0"}]))},
            "hexpm/shared":{"1.0.0":release(&json!([]))}
        });
        let roots = json!([{"app":"a"}, {"app":"b"}]);
        let conflict = resolve(&roots, &metadata, &json!({}));
        assert_eq!(conflict["status"], "conflict", "{option}: {conflict}");
        assert!(
            conflict["message"].as_str().unwrap().contains("shared"),
            "{option}: {conflict}"
        );
        let overridden = resolve(
            &json!([{"app":"a"}, {"app":"b"}, {"app":"shared", "override":true}]),
            &metadata,
            &json!({}),
        );
        assert_eq!(overridden["status"], "solved", "{option}: {overridden}");
    }
    let defaults = resolve(
        &json!([{"app":"a"}, {"app":"b"}]),
        &json!({"hexpm/a":{"1.0.0":release(&json!([{"app":"shared", "requirement":">= 0.0.0", "env":"prod"}]))},
            "hexpm/b":{"1.0.0":release(&json!([{"app":"shared", "requirement":">= 0.0.0"}]))},
            "hexpm/shared":{"1.0.0":release(&json!([]))}}),
        &json!({}),
    );
    assert_eq!(defaults["status"], "solved", "{defaults}");
}

#[test]
fn mix_source_discovery_uses_the_active_effective_declaration() {
    let mut roots = vec![
        json!({"app":"local", "_mix_source_key":"path:local", "env":"prod", "only":"prod"}),
        json!({"app":"unused", "_mix_source_key":"path:local", "env":"dev", "only":"dev"}),
    ];
    for _ in 0..2 {
        let pending = resolve(&json!(roots), &json!({}), &json!({}));
        assert_eq!(pending["status"], "sources", "{pending}");
        assert_eq!(
            pending["source_declarations"]["path:local"],
            roots[0..]
                .iter()
                .find(|r| r["app"] == "local")
                .unwrap()
                .clone()
        );
        roots.reverse();
    }
}

#[test]
fn mix_solver_converges_manifest_sources_with_hex_and_root_overrides() {
    let declarations = json!([
        {"app":"local", "path":"local", "_mix_source_key":"path:local"},
        {"app":"shared", "requirement":"~> 1.0", "override":true}
    ]);
    let metadata =
        json!({"hexpm/shared":{"1.2.0":release(&json!([])), "2.4.0":release(&json!([]))}});
    let sources = json!({"path:local":{"app":"local", "version":"0.1.0", "dependencies":[
        {"app":"shared", "requirement":"~> 2.0"},
        {"app":"git_dep", "git":"https://example.invalid/dep.git", "_mix_source_key":"git:locked"}
    ]}, "git:locked":{"app":"git_dep", "version":"1.0.0", "dependencies":[
        {"app":"shared", "requirement":">= 1.0.0"}
    ], "lock":["git", "https://example.invalid/dep.git", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", []]}});
    let invoke = |sources: &Value| {
        let expression = format!(
            "(mix_resolve(json_decode({}), json_decode({}), sources = json_decode({})))",
            serde_json::to_string(&declarations.to_string()).unwrap(),
            serde_json::to_string(&metadata.to_string()).unwrap(),
            serde_json::to_string(&sources.to_string()).unwrap(),
        );
        let result =
            eval_prelude_string_function_in(all_prelude_source(), "_json_encode", &expression)
                .unwrap();
        serde_json::from_str::<Value>(&result).unwrap()
    };
    let solved = invoke(&sources);
    assert_eq!(solved["status"], "solved", "{solved}");
    assert_eq!(solved["lock"]["shared"][2], "1.2.0");
    assert!(solved["lock"].get("local").is_none());
    assert_eq!(solved["lock"]["git_dep"], sources["git:locked"]["lock"]);
    assert_eq!(
        solved["dependencies"]["local"],
        json!(["git_dep", "shared"])
    );
    let mut incomplete = sources;
    incomplete.as_object_mut().unwrap().remove("git:locked");
    let pending = invoke(&incomplete);
    assert_eq!(pending["status"], "sources", "{pending}");
    assert_eq!(pending["requests"], json!(["git:locked"]));
    assert!(pending.get("lock").is_none());
}

#[test]
fn mix_solver_backtracks_and_requests_metadata_without_publishing_a_partial_solution() {
    let roots = json!([{"app":"a", "requirement":">= 1.0.0"},
        {"app":"shared", "requirement":"< 2.0.0"}]);
    let mut metadata = json!({"hexpm/a": {
        "2.0.0": release(&json!([{"app":"shared", "requirement":"~> 2.0"}])),
        "1.0.0": release(&json!([{"app":"shared", "requirement":"~> 1.0"}]))
    }});
    let pending = resolve(&roots, &metadata, &json!({}));
    assert_eq!(pending["status"], "metadata");
    assert_eq!(pending["requests"], json!(["hexpm/shared"]));
    assert!(pending.get("lock").is_none());
    metadata["hexpm/shared"] = json!({"1.4.0": release(&json!([])), "2.3.0": release(&json!([]))});
    let solved = resolve(&roots, &metadata, &json!({}));
    assert_eq!(solved["status"], "solved", "{solved}");
    assert_eq!(solved["lock"]["a"][2], "1.0.0");
    assert_eq!(solved["lock"]["shared"][2], "1.4.0");
    assert_eq!(solved["dependencies"]["a"], json!(["shared"]));
    let mut reversed = roots.as_array().unwrap().clone();
    reversed.reverse();
    assert_eq!(resolve(&json!(reversed), &metadata, &json!({})), solved);
}

#[test]
fn mix_solver_converges_optional_packages_and_root_overrides() {
    let parent = release(&json!([{"app":"shared", "requirement":"~> 2.0", "optional":true}]));
    let metadata = json!({"hexpm/parent":{"1.0.0":parent},
        "hexpm/shared":{"1.2.0":release(&json!([])), "2.0.0":release(&json!([]))}});
    let roots = json!([{"app":"parent", "requirement":"~> 1.0"}]);
    let dormant = resolve(&roots, &metadata, &json!({}));
    assert_eq!(dormant["status"], "solved", "{dormant}");
    assert!(dormant["lock"].get("shared").is_none());
    let mut roots = roots.as_array().unwrap().clone();
    roots.push(json!({"app":"shared", "requirement":"~> 1.0"}));
    let conflict = resolve(&json!(roots), &metadata, &json!({}));
    assert_eq!(conflict["status"], "conflict", "{conflict}");
    roots[1]["override"] = json!(true);
    let overridden = resolve(&json!(roots), &metadata, &json!({}));
    assert_eq!(overridden["status"], "solved", "{overridden}");
    assert_eq!(overridden["lock"]["shared"][2], "1.2.0");
    assert_eq!(overridden["dependencies"]["parent"], json!(["shared"]));
    roots[1] = json!({"app":"alias", "hex":"shared", "requirement":"~> 1.0", "override":true});
    let aliases = resolve(&json!(roots), &metadata, &json!({}));
    assert_eq!(aliases["status"], "conflict", "{aliases}");
    assert!(aliases["message"].as_str().unwrap().contains("alias"));
}

#[test]
fn mix_solver_prefers_compatible_pins_and_preserves_unrelated_lock_entries() {
    let metadata = json!({"hexpm/pkg":{"1.0.0":release(&json!([])), "1.9.0":release(&json!([]))}});
    let initial = resolve(
        &json!([{"app":"pkg", "requirement":"== 1.0.0"}]),
        &metadata,
        &json!({}),
    );
    let mut lock = initial["lock"].clone();
    lock["unrelated"] = json!(["git", "https://example.invalid/unrelated.git", "abcdef", []]);
    let solved = resolve(
        &json!([{"app":"pkg", "requirement":"~> 1.0"}]),
        &metadata,
        &lock,
    );
    assert_eq!(solved["status"], "solved", "{solved}");
    assert_eq!(solved["lock"], lock);
}

#[test]
fn mix_solver_requests_alternatives_when_a_locked_parent_cannot_converge() {
    let initial = resolve(
        &json!([{"app":"a", "requirement":"~> 1.0"}]),
        &json!({"hexpm/a":{"1.0.0":release(&json!([{"app":"shared", "requirement":"~> 2.0"}]))},
            "hexpm/shared":{"2.0.0":release(&json!([]))}}),
        &json!({}),
    );
    let result = resolve(
        &json!([{"app":"a", "requirement":"~> 1.0"}, {"app":"shared", "requirement":"~> 1.0"}]),
        &json!({"hexpm/shared":{"1.0.0":release(&json!([]))}}),
        &initial["lock"],
    );
    assert_eq!(result["status"], "metadata", "{result}");
    assert_eq!(result["requests"], json!(["hexpm/a"]));
}

#[test]
fn mix_solver_rejects_cycles_and_does_not_rewrite_locked_integrity() {
    let cyclic = resolve(
        &json!([{"app":"a", "requirement":"~> 1.0"}]),
        &json!({"hexpm/a":{"1.0.0":release(&json!([{"app":"b", "requirement":"~> 1.0"}]))},
            "hexpm/b":{"1.0.0":release(&json!([{"app":"a", "requirement":"~> 1.0"}]))}}),
        &json!({}),
    );
    assert_eq!(cyclic["status"], "conflict", "{cyclic}");
    let roots = json!([{"app":"pkg", "requirement":"~> 1.0"}]);
    let mut metadata = json!({"hexpm/pkg":{"1.0.0":release(&json!([]))}});
    let initial = resolve(&roots, &metadata, &json!({}));
    metadata["hexpm/pkg"]["1.0.0"]["outer_checksum"] = json!("changed");
    let result = resolve(&roots, &metadata, &initial["lock"]);
    assert_eq!(result["status"], "conflict", "{result}");
    assert!(result["message"].as_str().unwrap().contains("checksum"));
}

#[test]
fn mix_solver_filters_raw_root_declarations_and_normalizes_organization_repositories() {
    let solved = resolve(
        &json!([
            {"app":"prod_only", "requirement":"~> 1.0", "only":["prod"], "organization":"private"},
            {"app":"test_only", "requirement":"~> 1.0", "only":"test"},
            {"app":"other_target", "requirement":"~> 1.0", "targets":["embedded"]}
        ]),
        &json!({"hexpm:private/prod_only":{"1.0.0":release(&json!([]))}}),
        &json!({}),
    );
    assert_eq!(solved["status"], "solved", "{solved}");
    assert_eq!(solved["lock"].as_object().unwrap().len(), 1);
    assert_eq!(solved["lock"]["prod_only"][6], "hexpm:private");
}

#[test]
fn mix_solver_preserves_the_selected_repository_and_checks_optional_source_conflicts() {
    let initial = resolve(
        &json!([{"app":"a"}]),
        &json!({"hexpm/a":{"1.0.0":release(&json!([]))}}),
        &json!({}),
    );
    let moved = resolve(
        &json!([{"app":"a", "repo":"private"}]),
        &json!({"private/a":{"1.0.0":release(&json!([]))}}),
        &initial["lock"],
    );
    assert_eq!(moved["status"], "solved", "{moved}");
    assert_eq!(moved["lock"]["a"][6], "private");
    let metadata = json!({"hexpm/parent":{"1.0.0":release(&json!([
        {"app":"foo", "hex":"optional_pkg", "requirement":">= 0.0.0", "optional":true}
    ]))}, "hexpm/other":{"1.0.0":release(&json!([]))}});
    let mut roots = json!([{"app":"parent"}, {"app":"foo", "hex":"other"}]);
    let conflict = resolve(&roots, &metadata, &json!({}));
    assert_eq!(conflict["status"], "conflict", "{conflict}");
    roots[1]["override"] = json!(true);
    let overridden = resolve(&roots, &metadata, &json!({}));
    assert_eq!(overridden["status"], "solved", "{overridden}");
    assert_eq!(overridden["dependencies"]["parent"], json!(["foo"]));
}

#[test]
fn mix_solver_rejects_authenticated_child_disagreement_and_incomplete_children() {
    let roots = json!([{"app":"a"}]);
    let initial = resolve(
        &roots,
        &json!({"hexpm/a":{"1.0.0":release(&json!([]))}}),
        &json!({}),
    );
    let conflict = resolve(
        &roots,
        &json!({"hexpm/a":{"1.0.0":release(&json!([
            {"app":"b", "requirement":">= 0.0.0"}
        ]))}}),
        &initial["lock"],
    );
    assert_eq!(conflict["status"], "conflict", "{conflict}");
    let incomplete = resolve(
        &roots,
        &json!({"hexpm/a":{"1.0.0":release(&json!([
            {"app":"b", "optional":true}
        ]))}}),
        &json!({}),
    );
    assert_eq!(incomplete["status"], "conflict", "{incomplete}");
}

#[test]
fn mix_solver_has_a_stable_tie_break_and_distinguishes_limits_from_conflicts() {
    let release = serde_json::to_string(&release(&json!([]))).unwrap();
    let run = |versions: &str| {
        let source = format!("(mix_resolve([{{\"app\":\"a\"}}], {{\"hexpm/a\":{{{versions}}}}}))");
        let result =
            eval_prelude_string_function_in(all_prelude_source(), "_json_encode", &source).unwrap();
        serde_json::from_str::<Value>(&result).unwrap()
    };
    let a = run(&format!("\"1.0.0+a\":{release}, \"1.0.0+b\":{release}"));
    let b = run(&format!("\"1.0.0+b\":{release}, \"1.0.0+a\":{release}"));
    assert_eq!(a, b);
    let limit = resolve(
        &json!(vec![json!({"app":"a"}); 4097]),
        &json!({}),
        &json!({}),
    );
    assert_eq!(limit["status"], "limit", "{limit}");
}

#[test]
fn mix_solver_rejects_non_native_requirement_whitespace() {
    for requirement in [">=1.0.0\tand\t<2.0.0", ">=\t1.0.0", "\n1.0.0"] {
        let call = format!(
            "(mix_version_matches(\"1.0.0\", {}))",
            serde_json::to_string(requirement).unwrap()
        );
        assert!(
            eval_prelude_string_function_in(all_prelude_source(), "_json_encode", &call).is_err(),
            "{requirement:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn mix_solver_does_not_treat_empty_source_options_as_public_hex() {
    for source in ["git", "github", "path", "hex", "repo", "organization"] {
        let call = format!("(mix_resolve([{{\"app\":\"a\", \"{source}\":\"\"}}], {{}}))");
        assert!(
            eval_prelude_string_function_in(all_prelude_source(), "_json_encode", &call).is_err(),
            "{source}"
        );
    }
}

#[test]
fn mix_solver_preserves_native_first_keyword_precedence_in_locked_children() {
    let lock = json!({"a":["hex", "a", "1.0.0", "inner", ["mix"], [
        ["b", ">= 0.0.0", [["hex","b"], ["hex","other"], ["repo","hexpm"], ["optional",false]]]
    ], "hexpm", "outer"]});
    let result = resolve(
        &json!([{"app":"a"}]),
        &json!({"hexpm/b":{"1.0.0":release(&json!([]))}}),
        &lock,
    );
    assert_eq!(result["status"], "solved", "{result}");
    assert_eq!(result["lock"]["b"][1], "b");
    assert_eq!(result["lock"]["a"], lock["a"]);
}

#[cfg(unix)]
#[test]
fn mix_solver_requirement_matching_agrees_with_native_hex_semantics() {
    let versions = [
        "0.9.0",
        "1.0.0-rc.1",
        "1.0.0",
        "1.2.0-dev",
        "1.2.0",
        "1.3.0-0",
        "1.3.0",
        "2.0.0-rc.1",
        "2.0.0",
        "2.0.0+build.5",
    ];
    let requirements = [
        "~> 1.0",
        "~> 1.2.0",
        "~> 1.2-dev",
        ">= 1.0.0 and < 2.0.0",
        ">= 1.0.0 or == 0.9.0",
        "< 2.0.0",
        "<= 1.2.0",
        "!= 1.2.0",
        "== 2.0.0",
        "> 1.0.0-rc.1",
        "~> 1.2.0-dev",
        ">=1.0.0 and <1.3.0 or ==2.0.0",
    ];
    let pairs = versions
        .iter()
        .flat_map(|version| {
            requirements
                .iter()
                .map(move |requirement| json!([version, requirement]))
        })
        .collect::<Vec<_>>();
    let pairs_json = serde_json::to_string(&pairs).unwrap();
    let call = format!(
        "([mix_version_matches(p[0], p[1]) for p in json_decode({})])",
        serde_json::to_string(&pairs_json).unwrap()
    );
    let actual =
        eval_prelude_string_function_in(all_prelude_source(), "_json_encode", &call).unwrap();
    let output = std::process::Command::new("elixir")
        .args(["-e", "[input] = System.argv(); input |> :json.decode() |> Enum.map(fn [v,r] -> Version.match?(v,r,allow_pre: false) end) |> :json.encode() |> IO.binwrite()", "--", &pairs_json])
        .env("ERL_FLAGS", "+S 2:2").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected: Value = serde_json::from_slice(&output.stdout).unwrap();
    let actual: Value = serde_json::from_str(&actual).unwrap();
    for (index, pair) in pairs.iter().enumerate() {
        assert_eq!(actual[index], expected[index], "{pair}");
    }
}

#[cfg(unix)]
#[test]
fn mix_solver_writes_native_atom_keyed_locks_without_mutating_previous_bytes() {
    let metadata = json!({"hexpm/actual_pkg":{"1.2.3":release(&json!([
        {"app":"unused", "hex":"unused_pkg", "requirement":"~> 2.0", "optional":true}
    ]))}});
    let solved = resolve(
        &json!([{"app":"aliased", "hex":"actual_pkg", "requirement":"~> 1.0"}]),
        &metadata,
        &json!({}),
    );
    let text = solved["lock_text"].as_str().unwrap();
    let temp = tempfile::TempDir::new().unwrap();
    std::fs::write(temp.path().join("mix.lock"), text).unwrap();
    let output = std::process::Command::new("elixir")
        .args(["-e", "Mix.start(); [path] = System.argv(); lock = Mix.Dep.Lock.read(path); {:hex, :actual_pkg, \"1.2.3\", _, [:mix], [{:unused, \"~> 2.0\", opts}], \"hexpm\", _} = lock[:aliased]; true = opts[:optional]; :unused_pkg = opts[:hex]; IO.write(\"native lock accepted\")", "--"])
        .arg(temp.path().join("mix.lock"))
        .env("ERL_FLAGS", "+S 2:2").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"native lock accepted");
    let previous = format!("# retain formatting\n{text}");
    let call = format!(
        "(mix_encode_lock(json_decode({}), previous = json_decode({}), previous_text = {}))",
        serde_json::to_string(&solved["lock"].to_string()).unwrap(),
        serde_json::to_string(&solved["lock"].to_string()).unwrap(),
        serde_json::to_string(&previous).unwrap()
    );
    let retained =
        eval_prelude_string_function_in(all_prelude_source(), "_json_encode", &call).unwrap();
    assert_eq!(serde_json::from_str::<String>(&retained).unwrap(), previous);
}

#[cfg(unix)]
#[test]
#[ignore = "requires native Hex and cached telemetry 1.4.2 metadata/archive"]
fn mix_solver_native_hex_accepts_generated_rebar_lock_offline_without_rewriting() {
    let solved = resolve(
        &json!([{"app":"telemetry", "requirement":"~> 1.0"}]),
        &json!({"hexpm/telemetry":{"1.4.2":{
            "dependencies":[], "managers":["rebar3"],
            "checksum":"a0cb522801dffb1c49fe6e30561badffc7b6d0e180db1300df759faa22062855",
            "outer_checksum":"928f6495066506077862c0d1646609eed891a4326bee3126ba54b60af61febb1"
        }}}),
        &json!({}),
    );
    assert_eq!(solved["status"], "solved", "{solved}");
    let temp = tempfile::TempDir::new().unwrap();
    std::fs::write(temp.path().join("mix.exs"), "defmodule Demo.MixProject do\n use Mix.Project\n def project, do: [app: :demo, version: \"0.1.0\", deps: [{:telemetry, \"~> 1.0\"}]]\nend\n").unwrap();
    let lock_text = solved["lock_text"].as_str().unwrap();
    std::fs::write(temp.path().join("mix.lock"), lock_text).unwrap();
    let output = std::process::Command::new("mix")
        .args(["deps.get", "--check-locked"])
        .env("HEX_OFFLINE", "true")
        .env("ERL_FLAGS", "+S 2:2")
        .current_dir(temp.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(temp.path().join("deps/telemetry/rebar.config").is_file());
    assert_eq!(
        std::fs::read_to_string(temp.path().join("mix.lock")).unwrap(),
        lock_text
    );
}

#[cfg(unix)]
#[test]
fn mix_manifest_evaluation_returns_raw_declarations_without_resolving_or_fetching() {
    let temp = tempfile::TempDir::new().unwrap();
    std::fs::create_dir(temp.path().join("apps")).unwrap();
    std::fs::write(
        temp.path().join("mix.exs"),
        r#"defmodule Raw.MixProject do
  use Mix.Project
  @environment Mix.env()
  def project, do: [apps_path: "apps", deps: [
    {:missing, "~> 1.0", optional: true, only: :test, hex: :aliased, organization: "private"},
    {:from_git, git: "https://example.invalid/repo", ref: "abcdef", submodules: true},
    {:local, path: "../local", override: true, env: @environment}
  ]]
end
"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("mix.lock"),
        "%{future: {:future_scm, :opaque, [setting: true]}}\n",
    )
    .unwrap();
    let script =
        eval_prelude_string_function_in(all_prelude_source(), "_mix_manifest_reader_source", "()")
            .unwrap();
    std::fs::write(temp.path().join("reader.exs"), script).unwrap();
    let output = std::process::Command::new("elixir")
        .arg(temp.path().join("reader.exs"))
        .arg(temp.path().join("mix.exs"))
        .arg(temp.path().join("mix.lock"))
        .args(["dev", "test"])
        .env("ERL_FLAGS", "+S 2:2")
        .env("MIX_HOME", temp.path().join("empty-home"))
        .env("MIX_ARCHIVES", temp.path().join("empty-archives"))
        .current_dir(temp.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let raw: Value = serde_json::from_slice(&output.stdout).unwrap();
    let declarations = &raw["environments"]["dev"]["declarations"];
    assert_eq!(declarations[0]["app"], "missing");
    assert_eq!(declarations[0]["optional"], true);
    assert_eq!(declarations[0]["only"], "test");
    assert_eq!(declarations[0]["hex"], "aliased");
    assert_eq!(declarations[1]["submodules"], true);
    assert_eq!(declarations[2]["env"], "dev");
    assert_eq!(
        raw["environments"]["test"]["declarations"][2]["env"],
        "test"
    );
    assert_eq!(
        raw["retained_terms"]["future"],
        "{:future_scm, :opaque, [setting: true]}"
    );
    assert!(!temp.path().join("deps").exists());
    assert!(!temp.path().join("_build").exists());
    assert_eq!(
        std::fs::read_to_string(temp.path().join("mix.lock")).unwrap(),
        "%{future: {:future_scm, :opaque, [setting: true]}}\n"
    );
    let mut updated = raw["lock"].clone();
    updated["git_dep"] = json!([
        "git",
        "https://example.invalid/#{raise :interpolated}",
        "abcdef",
        [
            ["submodules", true],
            ["sparse", "lib"],
            ["branch", "a\u{2028}b\u{2029}c"],
            ["depth", 1]
        ]
    ]);
    let call = format!(
        "(mix_encode_lock(json_decode({}), previous = json_decode({}), retained_terms = json_decode({})))",
        serde_json::to_string(&updated.to_string()).unwrap(),
        serde_json::to_string(&raw["lock"].to_string()).unwrap(),
        serde_json::to_string(&raw["retained_terms"].to_string()).unwrap(),
    );
    let encoded =
        eval_prelude_string_function_in(all_prelude_source(), "_json_encode", &call).unwrap();
    let encoded: String = serde_json::from_str(&encoded).unwrap();
    std::fs::write(temp.path().join("proposal.lock"), encoded).unwrap();
    let output = std::process::Command::new("elixir")
        .args(["-e", "Mix.start(); [path] = System.argv(); lock = Mix.Dep.Lock.read(path); {:future_scm, :opaque, [setting: true]} = lock[:future]; {:git, url, \"abcdef\", opts} = lock[:git_dep]; true = opts[:submodules]; \"lib\" = opts[:sparse]; 1 = opts[:depth]; [97, 8232, 98, 8233, 99] = String.to_charlist(opts[:branch]); IO.binwrite(url)", "--"])
        .arg(temp.path().join("proposal.lock"))
        .env("ERL_FLAGS", "+S 2:2").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        output.stdout,
        b"https://example.invalid/#{raise :interpolated}"
    );
}

#[cfg(unix)]
#[test]
fn mix_manifest_comparison_preserves_native_configuration_types() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("reader.exs"),
        eval_prelude_string_function_in(all_prelude_source(), "_mix_manifest_reader_source", "()")
            .unwrap(),
    )
    .unwrap();
    let read = |expected: bool| {
        let mut command = std::process::Command::new("elixir");
        command
            .arg("reader.exs")
            .args(["mix.exs", "mix.lock", "dev", "prod"])
            .env("ERL_FLAGS", "+S 2:2")
            .current_dir(temp.path());
        if expected {
            command.env(
                "STRUO_MIX_EXPECTED_MANIFEST",
                temp.path().join("expected.json"),
            );
        } else {
            command.env_remove("STRUO_MIX_EXPECTED_MANIFEST");
        }
        command.output().unwrap()
    };
    for (native, projected) in [
        (":enabled", "\"enabled\""),
        ("{:enabled}", "[:enabled]"),
        ("%{:enabled => true}", "%{\"enabled\" => true}"),
        ("1", "1.0"),
        (
            "[groups: [Checks: ~r/^Credo[.]Check/i]]",
            "[groups: [Checks: ~r/^Credo[.]Plugin/i]]",
        ),
        ("[~r/fixtures/i]", "[~r/fixtures/]"),
        (
            "[Regex.compile!(\"fixtures\", [newline: :cr])]",
            "[Regex.compile!(\"fixtures\", [newline: :lf])]",
        ),
    ] {
        std::fs::write(temp.path().join("mix.exs"), format!("defmodule Types.Project do\n use Mix.Project\n def project, do: [app: :types, version: \"1.0.0\", mode: if(File.exists?(\"marker\"), do: {native}, else: {projected})]\nend\n")).unwrap();
        std::fs::write(temp.path().join("marker"), "present").unwrap();
        let original = read(false);
        assert!(
            original.status.success(),
            "{}",
            String::from_utf8_lossy(&original.stderr)
        );
        std::fs::write(temp.path().join("expected.json"), original.stdout).unwrap();
        let unchanged = read(true);
        assert!(
            unchanged.status.success(),
            "{}",
            String::from_utf8_lossy(&unchanged.stderr)
        );
        std::fs::remove_file(temp.path().join("marker")).unwrap();
        let changed = read(true);
        assert!(
            !changed.status.success(),
            "{native} compared equal to {projected}"
        );
        assert!(
            String::from_utf8_lossy(&changed.stderr).contains("resolver_inputs"),
            "{}",
            String::from_utf8_lossy(&changed.stderr)
        );
    }

    std::fs::write(
        temp.path().join("mix.exs"),
        r#"defmodule Types.Project do
  use Mix.Project
  def project do
    a = Regex.compile!("fixtures")
    b = Regex.compile!("fixtures")
    # Older OTP releases can give equal terms for independent compilations.
    b = if a === b, do: %{b | re_pattern: Regex.re_pattern(~r/other/)}, else: b
    [app: :types, version: "1.0.0", docs: %{selected: a, rules: %{a => :enabled, b => :disabled}}]
  end
end
"#,
    )
    .unwrap();
    let ambiguous = read(false);
    assert!(!ambiguous.status.success());
    assert!(
        String::from_utf8_lossy(&ambiguous.stderr).contains("ambiguous compiled regex"),
        "{}",
        String::from_utf8_lossy(&ambiguous.stderr)
    );
}
