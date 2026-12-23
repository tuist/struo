use super::*;

#[test]
fn native_dockerfile_contexts_require_resolvable_compose_and_bake_hints() {
    use struo_frontend::analysis::{AnalysisEngine, AnalysisOptions};
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::create_dir(root.join("recipes")).unwrap();
    std::fs::create_dir(root.join("payload")).unwrap();
    std::fs::write(
        root.join("recipes/build.Dockerfile"),
        "FROM scratch\nCOPY data.txt /data\n",
    )
    .unwrap();
    std::fs::write(root.join("payload/data.txt"), "payload").unwrap();
    let projects = "workspace(projects = [\".\", \"recipes\"])\n";
    std::fs::write(root.join("struo.star"), projects).unwrap();
    for (path, source, supported) in [
        ("compose.yaml", "services:\n  app:\n    build:\n      context: payload\n      dockerfile: ../recipes/build.Dockerfile\n", true),
        ("docker-bake.json", r#"{"target":{"app":{"context":"payload","dockerfile":"../recipes/build.Dockerfile"}}}"#, true),
        ("docker-bake.hcl", "target \"app\" {\n context = \"payload\"\n dockerfile = \"../recipes/build.Dockerfile\"\n}\n", true),
        ("compose.yaml", "services:\n  app:\n    build:\n      context: ${BUILD_CONTEXT}\n      dockerfile: ../recipes/build.Dockerfile\n", false),
        ("compose.yaml", "services:\n  app:\n    build:\n      context: payload\n      dockerfile_inline: FROM scratch\n", false),
        ("docker-bake.json", r#"{"target":{"defaults":{"context":"payload"},"app":{"inherits":["defaults"],"dockerfile":"../recipes/build.Dockerfile"}}}"#, false),
        ("docker-bake.json", r#"{"target":{"app":{"context":"payload","matrix":{"arch":["amd64","arm64"]}}}}"#, false),
        ("docker-bake.hcl", "target \"app\" { context = CONTEXT }", false),
    ] {
        std::fs::write(root.join(path), source).unwrap();
        let graph = struo_frontend::load_graph_workspace(root).unwrap();
        assert_eq!(graph.len(), 1);
        assert_eq!(graph[0].label.id, "recipes/build_image");
        let engine = AnalysisEngine::for_target_kinds(root, AnalysisOptions::default(), &["dockerfile_image".into()].into()).unwrap()
            .with_tool_paths(BTreeMap::from([("docker".into(), "/forbidden/native-docker-loader".into())]));
        let result = engine.analyze_target_verb(&graph[0], root, &[], "metadata");
        if supported {
            let result = result.unwrap();
            assert!(result.actions.is_empty());
            assert!(result.provider["affected_inputs"].as_array().unwrap().contains(&serde_json::json!("payload/data.txt")), "{path}: {}", result.provider);
        } else {
            let error = result.unwrap_err();
            let diagnostic = &struo_frontend::analysis::AnalysisFailure::find(&error).unwrap().diagnostic;
            assert_eq!(diagnostic.code, "dockerfile_context_unsupported", "{path}: {error}");
            assert!(diagnostic.repairs.iter().any(|repair| repair.contains("explicit dockerfile and context")), "{diagnostic:?}");
            std::fs::write(root.join("struo.star"), format!(r#"{projects}
dockerfile_image(
    name = "chosen",
    context = "payload",
    dockerfile = "recipes/build.Dockerfile",
)
"#)).unwrap();
            let repaired = struo_frontend::load_graph_workspace(root).unwrap();
            let chosen = repaired.iter().find(|t| t.label.id == "chosen").unwrap();
            let result = engine.analyze_target_verb(chosen, root, &[], "metadata").unwrap();
            assert!(result.provider["affected_inputs"].as_array().unwrap().contains(&serde_json::json!("payload/data.txt")));
            std::fs::write(root.join("struo.star"), projects).unwrap();
        }
        assert!(engine.cacheable_tool_commands().is_empty());
        std::fs::remove_file(root.join(path)).unwrap();
    }
}

#[test]
fn default_docker_builder_provisions_a_container_builder() {
    let workspace = TempDir::new().unwrap();
    let source = format!(
        r#"{}
def _resolve_host_executable(name):
    return "/tools/docker"
def host_which(name):
    return "/tools/python3"
def host_env(name):
    return ""
def host_cached_command(argv, inputs, env = None, cwd = None, check = True, identity = None, files = None, merge_stderr = False):
    return host_command(argv, merge_stderr = merge_stderr, check = check)
def host_command(argv, merge_stderr = False, check = True):
    if argv[1:3] == ["buildx", "version"]:
        return "buildx 1.0"
    if argv[1:3] == ["buildx", "inspect"]:
        if len(argv) > 3 and argv[3].startswith("struo-images-"):
            return "Driver: docker-container\nBuildKit version: v1.0"
        return "Driver: docker\nBuildKit version: v1.0"
    if argv[1:3] == ["context", "inspect"]:
        return "endpoint"
    if argv[1:3] == ["buildx", "create"]:
        if check:
            fail("create must tolerate an existing builder")
        return ""
    fail("unexpected command: " + repr(argv))
ctx = {{"attr": {{}}, "label": {{"id": "image"}}}}
result = repr(_dockerfile_toolchain(ctx, auto_builder = True))
"#,
        dockerfile_prelude_source()
    );
    let store = AnalysisStore::new(workspace.path().to_path_buf(), String::new(), String::new());
    let (_, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    let result = result.unwrap();
    assert!(result.contains("docker-container"), "{result}");
    assert!(result.contains("struo-images-"), "{result}");
}

fn analyze(recipe: &str, verb: &str) -> (AnalysisStore, String) {
    analyze_with(
        recipe,
        verb,
        r#"{"platform": "linux/arm64", "pull": False, "cacheable": True}"#,
    )
    .unwrap()
}

fn analyze_with(recipe: &str, verb: &str, attrs: &str) -> Result<(AnalysisStore, String), String> {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("Dockerfile"), recipe).unwrap();
    std::fs::write(workspace.path().join("early.txt"), "early").unwrap();
    std::fs::write(workspace.path().join("late.txt"), "late").unwrap();
    let source = format!(
        r#"{}
def _dockerfile_toolchain(ctx, auto_builder = False):
    if {verb:?} == "metadata":
        fail("metadata must not acquire the toolchain or base configuration")
    return ("/tools/docker", "docker-test", "remote", "remote-builder")
def host_which_optional(name):
    return "/tools/" + name
def host_which(name):
    return "/tools/" + name
def host_cached_command(argv, inputs, env = None, cwd = None, check = True, identity = None, files = None, merge_stderr = False):
    return host_command(argv, merge_stderr = merge_stderr, check = check)
def host_command(argv, merge_stderr = False, check = True):
    if {verb:?} == "metadata":
        fail("metadata must not execute native commands")
    if argv[1:2] == ["manifest"]:
        return '{{"mediaType":"application/vnd.oci.image.manifest.v1+json"}}'
    if argv[1:2] == ["config"]:
        return '{{"os":"linux","architecture":"arm64","config":{{}}}}'
    return "Python 3.14"
ctx = {{
    "label": {{"package": "", "name": "image", "id": "image"}},
    "attr": {attrs},
    "srcs": [],
    "build_dir": ".struo/out/image",
    "scratch_dir": ".struo/tmp/image",
    "verb": {verb:?},
}}
result = repr(_dockerfile_image_impl(ctx))
"#,
        dockerfile_prelude_source()
    );
    let store = AnalysisStore::new(
        workspace.path().to_path_buf(),
        String::new(),
        ".struo/out/image".into(),
    );
    let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    result.map(|result| (store, result))
}

fn written(store: &AnalysisStore, suffix: &str) -> String {
    store
        .actions
        .iter()
        .find_map(|action| match &action.operation {
            Some(DeclaredActionOperation::WriteFile { path, bytes }) if path.ends_with(suffix) => {
                Some(String::from_utf8(bytes.clone()).unwrap())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing file {suffix}"))
}

#[test]
fn dockerfile_instructions_have_precise_sources_and_stage_edges() {
    let (store, provider) = analyze(
        "FROM scratch AS base\nCOPY early.txt /early\nFROM base AS build\nCOPY late.txt /late\nFROM scratch\nCOPY --from=build /late /late\nCMD [\"/late\"]\n", "build",
    );
    assert!(provider.contains("instruction-plan.json"));
    let early = action_by_identifier(&store, "image:2:copy");
    assert!(early.inputs.iter().any(|path| path == "early.txt"));
    assert!(!early
        .inputs
        .iter()
        .any(|path| path == "late.txt" || path == "Dockerfile"));
    assert!(!early.depends_on_prior_actions);
    assert!(early.cacheable);
    let base = action_by_identifier(&store, "image:3:from");
    assert!(base
        .inputs
        .iter()
        .any(|path| path.ends_with("instructions/2/image")));
    let cross = action_by_identifier(&store, "image:6:copy");
    assert!(cross
        .inputs
        .iter()
        .any(|path| path.ends_with("instructions/4/image")));
    assert!(cross
        .inputs
        .iter()
        .any(|path| path.ends_with("instructions/5/image")));
    let argv = cross.argv.join(" ");
    assert!(!argv.contains("rewrite-timestamp"), "{argv}");
    assert!(
        argv.contains(
            "--build-context struo_source=oci-layout://.struo/out/image/instructions/4/image"
        ),
        "{argv}"
    );
    assert!(
        argv.contains(
            "--build-context struo_previous=oci-layout://.struo/out/image/instructions/5/image"
        ),
        "{argv}"
    );
    assert!(!argv.contains("python"), "{argv}");
    let export = action_by_identifier(&store, "image:dockerfile-export");
    assert!(export.argv.join(" ").contains("rewrite-timestamp=true"));
    assert!(written(&store, "instructions/6/Dockerfile")
        .contains("COPY --from=struo_source /late /late"));
}

#[test]
fn dockerfile_stage_references_ignore_case() {
    let (store, _) = analyze(
        "FROM scratch AS Builder\nCOPY early.txt /early\nFROM scratch\nCOPY --from=builder /early /early\n",
        "build",
    );
    assert!(store
        .actions
        .iter()
        .any(|action| action.identifier.as_deref() == Some("image:2:copy")));
    assert!(written(&store, "instructions/4/Dockerfile")
        .contains("COPY --from=struo_source /early /early"));
}

#[test]
fn dockerfile_mount_rewrites_exact_stage_names() {
    let (store, _) = analyze(
        "FROM scratch AS base\nCOPY early.txt /early\nFROM scratch AS base_tools\nCOPY late.txt /late\nFROM scratch\nRUN --mount=from=base,target=/a --mount=from=base_tools,target=/b echo from=base,\n",
        "build",
    );
    let recipe = written(&store, "instructions/6/Dockerfile");
    assert!(recipe.contains("from=struo_stage_0,target=/a"), "{recipe}");
    assert!(recipe.contains("from=struo_stage_1,target=/b"), "{recipe}");
    assert!(recipe.contains("echo from=base,"), "{recipe}");
}

#[test]
fn dockerfile_stage_platform_is_kept_on_later_instructions() {
    let (store, _) = analyze(
        "FROM --platform=linux/amd64 scratch AS build\nCOPY early.txt /early\nFROM scratch\nCOPY --from=build /early /early\n",
        "build",
    );
    assert!(written(&store, "instructions/2/Dockerfile")
        .contains("FROM --platform=linux/amd64 struo_previous"));
}

#[test]
fn dockerfile_instructions_preserve_argument_scope_and_continuations() {
    let (store, _) = analyze("ARG BASE=scratch\nFROM ${BASE} AS base\nARG MODE=release\nENV MODE=$MODE\nFROM base\nRUN echo $MODE \\\n    && echo done\n", "build");
    let recipe = written(&store, "instructions/6/Dockerfile");
    assert!(recipe.contains("ARG MODE=\"release\""), "{recipe}");
    assert!(recipe.contains("RUN echo $MODE"));
    assert!(recipe.contains("&& echo done"));
    assert!(!recipe.contains("ENV MODE=$MODE"));
}

#[test]
fn dockerfile_lint_reports_advisory_repairs_without_building() {
    let (store, provider) = analyze("FROM debian:stable\nRUN apt-get update && apt-get install -y curl\nRUN curl https://example.com/install | sh\nRUN --mount=type=secret,id=token cat /run/secrets/token\n", "lint");
    assert!(provider.contains("lint_info"));
    assert!(store
        .actions
        .iter()
        .all(|action| action.operation.is_some()));
    let findings: serde_json::Value =
        serde_json::from_str(&written(&store, "native-results.json")).unwrap();
    assert_eq!(findings.as_array().unwrap().len(), 4);
    assert_eq!(findings[0]["code"], "mutable_base_image");
    assert_eq!(findings[0]["line"], 1);
    assert_eq!(findings[0]["severity"], "warning");
    assert!(findings[1]["repairs"][0]
        .as_str()
        .unwrap()
        .contains("false positive"));
}

#[test]
fn dockerfile_parser_reports_unsupported_syntax_with_exact_fallback() {
    for (recipe, reason) in [
        ("FROM scratch\nONBUILD COPY . /\n", "ONBUILD"),
        ("FROM scratch\nRUN <<EOF\necho hello\nEOF\n", "heredoc"),
        (
            "# syntax=docker/dockerfile:1\nFROM scratch\n",
            "syntax frontend",
        ),
        ("FROM scratch\nARG a=1 b=2\n", "multiple ARG"),
        ("ARG v=1\nARG w=${v:-2}\nFROM scratch\n", "extended ARG"),
        ("FROM ${BASE:-scratch}\n", "extended FROM"),
        ("# escape=`\nFROM scratch\n", "escape character"),
        ("FROM\n", "without an image"),
        ("# check=error=true\nFROM scratch\n", "check directive"),
        ("FROM scratch\nARG ARCH=$TARGETARCH\n", "automatic platform"),
        (
            "FROM scratch AS base\nFROM scratch\nCOPY --from=\"base\" /a /a\n",
            "quoted --from",
        ),
        (
            "ARG S=base\nFROM scratch AS base\nFROM scratch\nCOPY --from=$S /a /a\n",
            "variable stage",
        ),
    ] {
        let source = format!(
            "{}\nresult = _dockerfile_unsupported_message(_dockerfile_first_unsupported(_dockerfile_instructions({recipe:?})))",
            dockerfile_prelude_source()
        );
        let message = eval_prelude_source_to_repr(source).unwrap();
        assert!(message.contains(reason), "{message}");
        assert!(
            message.contains("execution_mode = \"buildkit\""),
            "{message}"
        );
    }
}

#[test]
fn dockerfile_instructions_skip_unreachable_stages() {
    let (store, _) = analyze("FROM unavailable.example/not-an-input AS unused\nRUN exit 1\nFROM scratch AS final\nCOPY early.txt /early\n", "build");
    assert!(!store
        .actions
        .iter()
        .any(|action| action.identifier.as_deref() == Some("image:1:from")));
    assert!(!store
        .actions
        .iter()
        .any(|action| action.identifier.as_deref() == Some("image:2:run")));
    assert!(store
        .actions
        .iter()
        .any(|action| action.identifier.as_deref() == Some("image:3:from")));
}

#[test]
fn dockerfile_parser_handles_tabs_and_global_stage_arguments() {
    let (store, _) = analyze("ARG PARENT=base\nFROM\tscratch AS base\nCOPY early.txt /early\nFROM ${PARENT}\nCOPY late.txt /late\n", "build");
    let from = action_by_identifier(&store, "image:4:from");
    assert!(from
        .inputs
        .iter()
        .any(|path| path.ends_with("instructions/3/image")));
    assert!(written(&store, "instructions/4/Dockerfile").contains("FROM struo_previous"));
}

#[test]
fn dockerfile_copy_json_retains_paths_with_spaces() {
    let source = format!(
        r#"{}
instruction = {{"opcode": "COPY", "argument": "[\"some file.txt\", \"/file.txt\"]"}}
result = repr(_dockerfile_copy_inputs(instruction, "app", ["app/some file.txt", "app/unrelated.txt"]))
"#,
        dockerfile_prelude_source()
    );
    assert_eq!(
        eval_prelude_source_to_repr(source).unwrap(),
        "[\"app/some file.txt\"]"
    );
}

#[test]
fn discovered_dockerfile_uses_its_full_context() {
    let source = format!(
        r#"{}
ctx = {{"label": {{"package": "", "name": "image", "id": "image"}}, "attr": {{"resolver_inputs": ["Dockerfile"]}}, "srcs": ["Dockerfile"]}}
result = repr(_dockerfile_inputs(ctx, "Dockerfile", "."))
"#,
        dockerfile_prelude_source()
    );
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("Dockerfile"), "FROM scratch\n").unwrap();
    std::fs::write(workspace.path().join("message.txt"), "hello").unwrap();
    let store = AnalysisStore::new(
        workspace.path().to_path_buf(),
        String::new(),
        ".struo/out/image".into(),
    );
    let result = with_active_store(store, || eval_prelude_source_to_repr(source))
        .1
        .unwrap();
    assert!(result.contains("message.txt"), "{result}");
    assert!(result.contains("context"), "{result}");
}

#[test]
fn dockerfile_cache_mounts_do_not_capture_unrelated_context_sources() {
    let (store, _) = analyze("FROM scratch\nRUN --mount=type=cache,target=/cache true\nRUN --mount=type=bind,target=/src true\n", "build");
    let cache_mount = action_by_identifier(&store, "image:2:run");
    assert!(!cache_mount.inputs.iter().any(|path| path == "early.txt"));
    let bind_mount = action_by_identifier(&store, "image:3:run");
    assert!(bind_mount.inputs.iter().any(|path| path == "early.txt"));
}

#[test]
fn dockerfile_comments_change_source_locations_without_changing_actions() {
    let (original, _) = analyze("FROM scratch\nCOPY early.txt /early\n", "build");
    let (commented, _) = analyze(
        "# explanatory comment\nFROM scratch\n\nCOPY early.txt /early\n",
        "build",
    );
    assert_eq!(
        action_by_identifier(&original, "image:2:copy").argv,
        action_by_identifier(&commented, "image:2:copy").argv
    );
    assert_eq!(
        written(&original, "instructions/2/Dockerfile"),
        written(&commented, "instructions/2/Dockerfile")
    );
    let plan: serde_json::Value =
        serde_json::from_str(&written(&commented, "instruction-plan.json")).unwrap();
    assert_eq!(plan["instructions"][1]["line"], 4);
}

#[test]
fn dockerfile_independent_stages_are_adjacent_for_bounded_scheduling() {
    let (store, _) = analyze("FROM scratch AS a\nCOPY early.txt /early\nFROM scratch AS b\nCOPY late.txt /late\nFROM a\nCOPY --from=b /late /late\n", "build");
    let commands = store
        .actions
        .iter()
        .filter(|action| action.operation.is_none())
        .map(|action| action.identifier.as_deref().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        commands,
        vec![
            "image:1:from",
            "image:3:from",
            "image:2:copy",
            "image:4:copy",
            "image:5:from",
            "image:6:copy",
            "image:dockerfile-export"
        ]
    );
}

#[test]
fn dockerfile_lint_and_metadata_survive_extended_syntax() {
    let recipe = "# syntax=docker/dockerfile:1\nFROM debian:stable\nRUN <<EOF\napt-get update\nEOF\nONBUILD RUN true\n";
    for mode in ["auto", "buildkit", "instructions"] {
        let attrs = format!(r#"{{"execution_mode": "{mode}"}}"#);
        let (store, _) = analyze_with(recipe, "lint", &attrs).unwrap();
        let lint = written(&store, "native-results.json");
        assert!(lint.contains("mutable_syntax_frontend"), "{mode}: {lint}");
        assert!(lint.contains("mutable_base_image"), "{mode}: {lint}");
        assert_eq!(
            lint.contains("whole_file_execution"),
            mode == "auto",
            "{mode}: {lint}"
        );
        analyze_with(recipe, "metadata", &attrs).unwrap();
    }
}

#[test]
fn dockerfile_auto_mode_falls_back_with_a_reason() {
    let (_, metadata) =
        analyze_with("FROM scratch\nRUN <<EOF\ntrue\nEOF\n", "metadata", "{}").unwrap();
    assert!(
        metadata.contains("\"execution_mode\": \"buildkit\""),
        "{metadata}"
    );
    assert!(
        metadata.contains("line 2 uses heredoc syntax"),
        "{metadata}"
    );
    let (_, metadata) =
        analyze_with("FROM scratch\nCOPY late.txt /late\n", "metadata", "{}").unwrap();
    assert!(
        metadata.contains("\"execution_mode\": \"instructions\""),
        "{metadata}"
    );
    let (_, metadata) =
        analyze_with("FROM scratch\n", "metadata", r#"{"export_cache": True}"#).unwrap();
    assert!(
        metadata.contains("export_cache requires whole-file execution"),
        "{metadata}"
    );
}

#[test]
fn dockerfile_explicit_instruction_mode_rejects_extended_syntax_when_building() {
    let error = analyze_with(
        "FROM scratch\nONBUILD RUN true\n",
        "build",
        r#"{"execution_mode": "instructions"}"#,
    )
    .err()
    .unwrap();
    assert!(error.contains("line 2: ONBUILD instructions"), "{error}");
}

#[test]
fn dockerfile_cacheable_requires_digest_pinned_reachable_bases() {
    let error = analyze_with(
        "FROM alpine:3.23\nCOPY early.txt /early\n",
        "build",
        r#"{"platform": "linux/arm64", "pull": False, "cacheable": True}"#,
    )
    .err()
    .unwrap();
    assert!(error.contains("name@sha256:<digest>"), "{error}");
    let error = analyze_with("FROM alpine:3.23\n", "build", r#"{"platform": "linux/arm64", "pull": False, "cacheable": True, "execution_mode": "buildkit"}"#)
        .err()
        .unwrap();
    assert!(error.contains("pinned by digest"), "{error}");
    analyze_with("FROM alpine:3.23@sha256:0000000000000000000000000000000000000000000000000000000000000000\n", "build", r#"{"platform": "linux/arm64", "pull": False, "cacheable": True}"#).unwrap();
}

#[test]
fn dockerfile_continuations_keep_inner_whitespace() {
    let (store, _) = analyze("FROM scratch\nLABEL a=\"x \\\n    y\"\n", "build");
    assert!(written(&store, "instructions/2/Dockerfile").contains("x     y"));
}

const PINNED: &str = r#"{"platform": "linux/arm64", "pull": False, "cacheable": True}"#;

#[test]
fn dockerfile_global_arguments_do_not_guess_base_images() {
    for recipe in [
        "ARG BASE=scratch\nFROM $BASE_SUFFIX\n",
        "ARG A=scratch\nARG Z='$A'\nFROM $Z\n",
    ] {
        let (_, metadata) = analyze_with(recipe, "metadata", "{}").unwrap();
        assert!(
            metadata.contains("cannot resolve from global ARG"),
            "{metadata}"
        );
        let error =
            analyze_with(recipe, "build", r#"{"execution_mode": "instructions"}"#).unwrap_err();
        assert!(error.contains("cannot resolve from global ARG"), "{error}");
    }
    let (store, _) = analyze(
        "ARG BASE=wrong\nARG BASE_SUFFIX=scratch\nFROM $BASE_SUFFIX\n",
        "build",
    );
    assert!(written(&store, "instructions/3/Dockerfile").contains("ARG BASE_SUFFIX=scratch"));
}

#[test]
fn dockerfile_later_global_defaults_win_for_pinning_and_supplied_arguments_win_over_both() {
    let error = analyze_with(
        "ARG BASE=scratch\nARG BASE=alpine:latest\nFROM $BASE\n",
        "build",
        PINNED,
    )
    .err()
    .unwrap();
    assert!(error.contains("alpine:latest"), "{error}");
    analyze_with(
        "ARG BASE=alpine:latest\nFROM $BASE\n",
        "build",
        r#"{"platform": "linux/arm64", "pull": False, "cacheable": True, "build_args": {"BASE": "scratch"}}"#,
    )
    .unwrap();
}

#[test]
fn dockerfile_entrypoint_keeps_a_command_declared_earlier_in_the_stage() {
    let (store, _) = analyze(
        "FROM scratch\nCMD [\"hello\"]\nRUN true\nENTRYPOINT [\"echo\"]\n",
        "build",
    );
    let recipe = written(&store, "instructions/4/Dockerfile");
    assert!(
        recipe.contains("ENTRYPOINT [\"echo\"]\nCMD [\"hello\"]"),
        "{recipe}"
    );
    let (store, _) = analyze(
        "FROM scratch\nCMD [\"hello\"]\nENTRYPOINT [\"echo\"]\n",
        "build",
    );
    let recipe = written(&store, "instructions/3/Dockerfile");
    assert!(
        recipe.contains("CMD [\"hello\"]\nENTRYPOINT [\"echo\"]"),
        "{recipe}"
    );
    assert_eq!(recipe.matches("CMD").count(), 1, "{recipe}");
    let (store, _) = analyze("FROM scratch\nENTRYPOINT [\"echo\"]\n", "build");
    assert!(!written(&store, "instructions/2/Dockerfile").contains("CMD"));
}

#[test]
fn dockerfile_variable_mount_types_and_unmatched_sources_keep_the_full_context() {
    let (store, _) = analyze(
        "FROM scratch\nARG KIND=bind\nRUN --mount=type=$KIND,target=/src true\n",
        "build",
    );
    let action = action_by_identifier(&store, "image:3:run");
    assert!(action.inputs.iter().any(|path| path == "early.txt"));
    assert!(action.inputs.iter().any(|path| path == "late.txt"));
    let (store, _) = analyze("FROM scratch\nCOPY linked/file.txt /file.txt\n", "build");
    let action = action_by_identifier(&store, "image:2:copy");
    assert!(action.inputs.iter().any(|path| path == "early.txt"));
}

#[test]
fn dockerfile_export_keeps_global_arguments_used_by_the_platform() {
    let (store, _) = analyze(
        "ARG P=linux/arm64\nFROM --platform=$P scratch\nCOPY early.txt /e\n",
        "build",
    );
    let recipe = written(&store, "export/Dockerfile");
    assert!(
        recipe.starts_with("ARG P=linux/arm64\nFROM --platform=$P struo_previous"),
        "{recipe}"
    );
}

#[test]
fn dockerfile_lint_reports_copy_sources_missing_from_the_context() {
    let (store, _) = analyze_with(
        "FROM scratch\nCOPY early.txt /e\nCOPY ./backend/app /app\nCOPY --from=x /y /y\n",
        "lint",
        "{}",
    )
    .unwrap();
    let lint = written(&store, "native-results.json");
    assert!(lint.contains("missing_copy_source"), "{lint}");
    assert!(lint.contains("backend/app"), "{lint}");
    assert!(!lint.contains("early.txt is not"), "{lint}");
}

#[test]
fn dockerfile_reproducible_layers_rewrite_each_snapshot_as_it_is_exported() {
    let attrs = r#"{"platform": "linux/arm64", "pull": False, "cacheable": True, "reproducible_layers": True}"#;
    let (store, _) = analyze_with("FROM scratch\nCOPY early.txt /e\n", "build", attrs).unwrap();
    assert!(action_by_identifier(&store, "image:2:copy")
        .argv
        .join(" ")
        .contains("tar=false,dest=.struo/out/image/instructions/2/image,rewrite-timestamp=true"));
    let (store, _) = analyze("FROM scratch\nCOPY early.txt /e\n", "build");
    assert!(!action_by_identifier(&store, "image:2:copy")
        .argv
        .join(" ")
        .contains("rewrite-timestamp"));
}

#[test]
fn dockerfile_steps_without_context_files_build_against_an_empty_staged_directory() {
    let (store, _) = analyze("FROM scratch\nCOPY early.txt /e\nRUN true\n", "build");
    let from = action_by_identifier(&store, "image:1:from");
    assert_eq!(
        from.create_dirs,
        vec![".struo/tmp/image/empty-context".to_string()]
    );
    assert_eq!(from.argv.last().unwrap(), ".struo/tmp/image/empty-context");
    let copy = action_by_identifier(&store, "image:2:copy");
    assert!(copy.create_dirs.is_empty());
    assert_eq!(copy.argv.last().unwrap(), ".");
    let run = action_by_identifier(&store, "image:3:run");
    assert_eq!(run.argv.last().unwrap(), ".struo/tmp/image/empty-context");
}

#[test]
fn dockerfile_ignore_rules_reach_only_steps_that_read_the_context() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(
        workspace.path().join("Dockerfile"),
        "FROM scratch\nRUN true\nCOPY early.txt /e\n",
    )
    .unwrap();
    std::fs::write(workspace.path().join("early.txt"), "early").unwrap();
    std::fs::write(workspace.path().join(".dockerignore"), "docs/\n").unwrap();
    let source = format!(
        r#"{}
def _dockerfile_toolchain(ctx, auto_builder = False):
    return ("/tools/docker", "docker-test", "remote", "remote-builder")
def host_which(name):
    return "/tools/" + name
def host_cached_command(argv, inputs, env = None, cwd = None, check = True, identity = None, files = None, merge_stderr = False):
    return host_command(argv, merge_stderr = merge_stderr, check = check)
def host_command(argv, merge_stderr = False, check = True):
    return ""
ctx = {{
    "label": {{"package": "", "name": "image", "id": "image"}},
    "attr": {{"platform": "linux/arm64", "pull": False, "cacheable": True}},
    "srcs": [],
    "build_dir": ".struo/out/image",
    "scratch_dir": ".struo/tmp/image",
    "verb": "build",
}}
result = repr(_dockerfile_image_impl(ctx))
"#,
        dockerfile_prelude_source()
    );
    let store = AnalysisStore::new(
        workspace.path().to_path_buf(),
        String::new(),
        ".struo/out/image".into(),
    );
    let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    result.unwrap();
    for step in ["1", "2"] {
        let rules = written(
            &store,
            &format!("instructions/{step}/Dockerfile.dockerignore"),
        );
        assert!(!rules.contains("docs/"), "step {step}: {rules:?}");
    }
    let copy_rules = written(&store, "instructions/3/Dockerfile.dockerignore");
    assert!(copy_rules.contains("docs/"), "{copy_rules:?}");
}

#[test]
fn dockerfile_env_assignments_in_one_instruction_see_the_previous_environment() {
    let (store, _) = analyze(
        "FROM scratch\nENV K=old\nENV K=new V=$K\nARG R=$V\nRUN true\n",
        "build",
    );
    let recipe = written(&store, "instructions/5/Dockerfile");
    assert!(recipe.contains("ARG R=\"old\""), "{recipe}");
}

#[test]
fn dockerfile_bracket_globs_are_not_mistaken_for_json_arrays() {
    let (store, _) = analyze(
        "FROM scratch\nCOPY [ab].txt /ctx/\nCOPY [\"early.txt\", \"/dst/\"]\n",
        "build",
    );
    let glob = action_by_identifier(&store, "image:2:copy");
    assert!(glob.inputs.iter().any(|path| path == "early.txt"));
    assert!(glob.inputs.iter().any(|path| path == "late.txt"));
    let json = action_by_identifier(&store, "image:3:copy");
    assert!(json.inputs.iter().any(|path| path == "early.txt"));
    assert!(!json.inputs.iter().any(|path| path == "late.txt"));
}

#[test]
fn dockerfile_malformed_from_is_reported_not_crashed_on() {
    let (store, _) = analyze_with("FROM\nRUN true\n", "lint", "{}").unwrap();
    assert!(written(&store, "native-results.json").contains("whole_file_execution"));
    let error = analyze_with("FROM\n", "build", r#"{"execution_mode": "instructions"}"#)
        .err()
        .unwrap();
    assert!(error.contains("without an image"), "{error}");
}

#[test]
fn dockerfile_cacheable_requires_pinned_images_copied_from_other_images() {
    let attrs = r#"{"platform": "linux/arm64", "pull": False, "cacheable": True}"#;
    let error = analyze_with("FROM scratch\nCOPY --from=nginx:1 /a /a\n", "build", attrs)
        .err()
        .unwrap();
    assert!(error.contains("images copied from"), "{error}");
    let error = analyze_with(
        "FROM scratch\nRUN --mount=type=bind,from=nginx:1,target=/m true\n",
        "build",
        attrs,
    )
    .err()
    .unwrap();
    assert!(error.contains("images copied from"), "{error}");
    analyze_with("FROM scratch AS a\nFROM scratch\nCOPY --from=a /a /a\nCOPY --from=0 /a /b\nCOPY --from=nginx:1@sha256:0000000000000000000000000000000000000000000000000000000000000000 /c /c\n", "build", attrs).unwrap();
}

#[test]
fn dockerfile_argument_defaults_the_resolver_cannot_decode_select_whole_file_execution() {
    for recipe in [
        "FROM scratch\nARG X=hello\nENV E=\\$X\nARG V=$E\n",
        "FROM scratch\nENV K \"hello   world\"\nARG V=$K\n",
        "FROM scratch\nARG K=hello\" world\"\n",
    ] {
        let (_, metadata) =
            analyze_with(recipe, "metadata", r#"{"execution_mode": "instructions"}"#).unwrap();
        assert!(
            metadata.contains("cannot evaluate"),
            "{recipe:?}: {metadata}"
        );
        let (_, auto) = analyze_with(recipe, "metadata", "{}").unwrap();
        assert!(
            auto.contains("\"execution_mode\": \"buildkit\""),
            "{recipe:?}: {auto}"
        );
    }
}

#[cfg(unix)]
#[test]
fn dockerfile_copying_a_symlink_declares_its_target_and_empty_directories_are_inputs() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(
        workspace.path().join("Dockerfile"),
        "FROM scratch\nCOPY link.txt /value\nCOPY tree/ /tree/\n",
    )
    .unwrap();
    std::fs::write(workspace.path().join("a.txt"), "alpha").unwrap();
    std::os::unix::fs::symlink("a.txt", workspace.path().join("link.txt")).unwrap();
    std::fs::create_dir_all(workspace.path().join("tree/empty")).unwrap();
    std::fs::write(workspace.path().join("tree/zero"), "").unwrap();
    std::fs::write(workspace.path().join("late.txt"), "late").unwrap();
    let source = format!(
        r#"{}
def _dockerfile_toolchain(ctx, auto_builder = False):
    return ("/tools/docker", "docker-test", "remote", "remote-builder")
def host_which(name):
    return "/tools/" + name
def host_cached_command(argv, inputs, env = None, cwd = None, check = True, identity = None, files = None, merge_stderr = False):
    return host_command(argv, merge_stderr = merge_stderr, check = check)
def host_command(argv, merge_stderr = False, check = True):
    return ""
ctx = {{
    "label": {{"package": "", "name": "image", "id": "image"}},
    "attr": {{"execution_mode": "instructions"}},
    "srcs": [],
    "build_dir": ".struo/out/image",
    "scratch_dir": ".struo/tmp/image",
    "verb": "build",
}}
result = repr(_dockerfile_image_impl(ctx))
"#,
        dockerfile_prelude_source()
    );
    let store = AnalysisStore::new(
        workspace.path().to_path_buf(),
        String::new(),
        ".struo/out/image".into(),
    );
    let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    result.unwrap();
    let link = action_by_identifier(&store, "image:2:copy");
    assert!(
        link.inputs.iter().any(|path| path == "link.txt"),
        "{:?}",
        link.inputs
    );
    assert!(
        link.inputs.iter().any(|path| path == "a.txt"),
        "{:?}",
        link.inputs
    );
    assert!(
        !link.inputs.iter().any(|path| path == "late.txt"),
        "{:?}",
        link.inputs
    );
    let tree = action_by_identifier(&store, "image:3:copy");
    assert!(
        tree.inputs.iter().any(|path| path == "tree/empty"),
        "{:?}",
        tree.inputs
    );
    assert!(
        tree.inputs.iter().any(|path| path == "tree/zero"),
        "{:?}",
        tree.inputs
    );
}

#[test]
fn dockerfile_auto_mode_selects_whole_file_execution_for_bases_with_onbuild_triggers() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(
        workspace.path().join("Dockerfile"),
        format!("FROM legacy@sha256:{}\nCOPY a.txt /a\n", "a".repeat(64)),
    )
    .unwrap();
    std::fs::write(workspace.path().join("a.txt"), "alpha").unwrap();
    for (mode, expectation) in [("auto", "fallback"), ("instructions", "error")] {
        let source = format!(
            r#"{}
def _dockerfile_toolchain(ctx, auto_builder = False):
    return ("/tools/docker", "docker-test", "remote", "remote-builder")
def host_cached_command(argv, inputs, env = None, cwd = None, check = True, identity = None, files = None, merge_stderr = False):
    return host_command(argv, merge_stderr = merge_stderr, check = check)
def host_command(argv, merge_stderr = False, check = True):
    if argv[1:2] == ["manifest"]:
        return '{{"mediaType":"application/vnd.oci.image.manifest.v1+json"}}'
    if argv[1:2] == ["config"]:
        return '{{"os":"linux","architecture":"amd64","config":{{"OnBuild":["COPY . /app"]}}}}'
    return ""
def _resolve_host_executable(name):
    return "/tools/" + name
ctx = {{
    "label": {{"package": "", "name": "image", "id": "image"}},
    "attr": {{"execution_mode": "{mode}", "pull": False, "platform": "linux/amd64"}},
    "srcs": [],
    "build_dir": ".struo/out/image",
    "scratch_dir": ".struo/tmp/image",
    "verb": "build",
}}
result = repr(_dockerfile_image_impl(ctx))
"#,
            dockerfile_prelude_source()
        );
        let store = AnalysisStore::new(
            workspace.path().to_path_buf(),
            String::new(),
            ".struo/out/image".into(),
        );
        let (_, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
        if expectation == "fallback" {
            let provider = result.unwrap();
            assert!(
                provider.contains("\"execution_mode\": \"buildkit\""),
                "{provider}"
            );
            assert!(provider.contains("ONBUILD triggers"), "{provider}");
        } else {
            let error = result.unwrap_err();
            assert!(error.contains("dockerfile_onbuild_base"), "{error}");
        }
    }
}

#[test]
fn dockerfile_direct_base_configuration_requires_immutable_platform_binding() {
    let workspace = TempDir::new().unwrap();
    let pinned = format!("parent@sha256:{}", "a".repeat(64));
    let pinned = pinned.as_str();
    let amd64 = r#"{"os":"linux","architecture":"amd64","config":{}}"#;
    let arm64 = r#"{"os":"linux","architecture":"arm64","config":{}}"#;
    let windows = r#"{"os":"windows","architecture":"amd64","config":{}}"#;
    let arm_v6 = r#"{"os":"linux","architecture":"arm","variant":"v6","config":{}}"#;
    let arm_v7 = r#"{"os":"linux","architecture":"arm","variant":"v7","config":{}}"#;
    let arm_from = "--platform=linux/arm64 ";
    let dynamic_from = "--platform=$BUILDPLATFORM ";
    for (base, from_platform, platform, config, supported) in [
        ("parent:latest", "", "linux/amd64", amd64, false),
        (pinned, "", "", amd64, false),
        (pinned, dynamic_from, "linux/amd64", amd64, false),
        (pinned, "", "linux/amd64", "index", false),
        (pinned, "", "linux/amd64", arm64, false),
        (pinned, "", "linux/amd64", r#"{"config":{}}"#, false),
        (pinned, "", "linux/amd64", amd64, true),
        (pinned, arm_from, "linux/amd64", arm64, true),
        (pinned, arm_from, "linux/amd64", amd64, false),
        ("parent@sha256:abc", "", "linux/amd64", amd64, false),
        (pinned, "", "linux/amd64", windows, false),
        (pinned, "", "linux/arm/v7", arm_v6, false),
        (pinned, "", "linux/arm/v7", arm_v7, true),
    ] {
        std::fs::write(
            workspace.path().join("Dockerfile"),
            format!("FROM {from_platform}{base}\nRUN true\n"),
        )
        .unwrap();
        for mode in ["auto", "instructions", "buildkit"] {
            let expected_platform = if from_platform == "--platform=linux/arm64 " {
                "linux/arm64"
            } else {
                platform
            };
            let source = format!(
                r#"{}
def _dockerfile_toolchain(ctx, auto_builder = False):
    return ("/tools/docker", "docker-test", "remote", "remote-builder")
def _resolve_host_executable(name):
    return "/tools/" + name
def host_cached_command(argv, inputs, env = None, cwd = None, check = True, identity = None, files = None, merge_stderr = False):
    return host_command(argv, merge_stderr = merge_stderr, check = check)
def host_command(argv, merge_stderr = False, check = True):
    if argv[1:3] == ["image", "inspect"]:
        return "[]"
    if argv[1:2] == ["manifest"]:
        return '{{"mediaType":"application/vnd.oci.image.index.v1+json"}}' if {config:?} == "index" else '{{"mediaType":"application/vnd.oci.image.manifest.v1+json"}}'
    if argv[1:2] == ["config"]:
        if argv != ["/tools/crane", "config", "--platform", {expected_platform:?}, {base:?}]:
            fail("unbound configuration acquisition: " + repr(argv))
        return {config:?}
    return "Python 3.14"
ctx = {{"label": {{"package": "", "name": "image", "id": "image"}},
    "attr": {{"execution_mode": {mode:?}, "platform": {platform:?}}},
    "srcs": [], "build_dir": ".struo/out/image", "scratch_dir": ".struo/tmp/image", "verb": "build"}}
result = repr(_dockerfile_image_impl(ctx))
"#,
                dockerfile_prelude_source()
            );
            let store = AnalysisStore::new(
                workspace.path().to_path_buf(),
                String::new(),
                ".struo/out/image".into(),
            );
            let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
            if supported || mode == "buildkit" {
                assert!(
                    result.is_ok(),
                    "{mode}: {base}: {from_platform}: {platform}: {result:?}"
                );
                assert!(!store.actions.is_empty());
                if supported && mode != "buildkit" {
                    let recipe = written(&store, "instructions/1/Dockerfile");
                    assert!(
                        recipe.contains(&format!("FROM {from_platform}{base}")),
                        "{recipe}"
                    );
                    let build = action_by_identifier(&store, "image:1:from");
                    assert!(build
                        .argv
                        .windows(2)
                        .any(|pair| pair == ["--platform", platform]));
                }
            } else {
                let error = result.unwrap_err();
                assert!(error.contains("dockerfile_base_config_unknown"), "{error}");
                assert!(
                    store.actions.is_empty(),
                    "unbound configuration must not declare snapshots"
                );
            }
        }
    }
}

#[test]
fn dockerfile_unknown_base_configuration_is_not_an_empty_onbuild_list() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(
        workspace.path().join("Dockerfile"),
        format!("FROM parent@sha256:{}\nCOPY . /app\n", "a".repeat(64)),
    )
    .unwrap();
    for (mode, registry) in [
        ("auto", false),
        ("instructions", false),
        ("auto", true),
        ("instructions", true),
    ] {
        for output in [
            "",
            "registry unavailable",
            "layout without configuration provenance",
            r#"{"error":"denied"}"#,
            "[]",
            "null",
            r#"{"os":"linux","architecture":"amd64","config":{}}"#,
        ] {
            let deps = if registry && output == "layout without configuration provenance" {
                r#"{"images": [{"label_id": "base", "layout": "base/layout"}]}"#
            } else if registry {
                r#"{"images": [{"label_id": "base", "layout": "base/layout", "reference": "registry/parent@sha256:digest", "platforms": ["linux/amd64"]}]}"#
            } else {
                "{}"
            };
            std::fs::write(
                workspace.path().join("Dockerfile"),
                if registry {
                    "FROM base\nCOPY . /app\n".to_string()
                } else {
                    format!("FROM parent@sha256:{}\nCOPY . /app\n", "a".repeat(64))
                },
            )
            .unwrap();
            let source = format!(
                r#"{}
def _dockerfile_toolchain(ctx, auto_builder = False):
    return ("/tools/docker", "docker-test", "remote", "remote-builder")
def _resolve_host_executable(name):
    return "/tools/" + name
def host_cached_command(argv, inputs, env = None, cwd = None, check = True, identity = None, files = None, merge_stderr = False):
    return host_command(argv, merge_stderr = merge_stderr, check = check)
def host_command(argv, merge_stderr = False, check = True):
    if argv[1:2] == ["manifest"]:
        return '{{"mediaType":"application/vnd.oci.image.manifest.v1+json"}}'
    return {output:?}
ctx = {{
    "label": {{"package": "", "name": "image", "id": "image"}},
    "attr": {{"execution_mode": {mode:?}, "platform": "linux/amd64"}},
    "deps_by_role": {deps},
    "srcs": [], "build_dir": ".struo/out/image", "scratch_dir": ".struo/tmp/image",
    "verb": "build",
}}
result = repr(_dockerfile_image_impl(ctx))
"#,
                dockerfile_prelude_source()
            );
            let store = AnalysisStore::new(
                workspace.path().to_path_buf(),
                String::new(),
                ".struo/out/image".into(),
            );
            let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
            if output == r#"{"os":"linux","architecture":"amd64","config":{}}"# {
                assert!(result
                    .unwrap()
                    .contains("\"execution_mode\": \"instructions\""));
                assert!(!store.actions.is_empty());
            } else {
                let error = result.unwrap_err();
                assert!(
                    error.contains("dockerfile_base_config_unknown"),
                    "{mode}: {output:?}: {error}"
                );
                assert!(error.contains("struo.diagnostic.v1"), "{error}");
                assert!(
                    store.actions.is_empty(),
                    "unknown base must not declare snapshots"
                );
            }
        }
    }
}

#[test]
fn dockerfile_mount_sources_do_not_accept_numeric_stage_indexes_as_docker_does() {
    let recipe = "FROM scratch AS a\nRUN true\nFROM scratch\nRUN --mount=from=0,source=/x,target=/x true\nCOPY --from=0 /x /y\n";
    let (store, _) = analyze_with(recipe, "build", r#"{"pull": False}"#).unwrap();
    let error = analyze_with(
        recipe,
        "build",
        r#"{"platform": "linux/arm64", "pull": False, "cacheable": True}"#,
    )
    .err()
    .unwrap();
    assert!(error.contains("images copied from"), "{error}");
    let mount = action_by_identifier(&store, "image:4:run");
    assert!(!mount
        .inputs
        .iter()
        .any(|path| path.ends_with("instructions/2/image")));
    let recipe = written(&store, "instructions/4/Dockerfile");
    assert!(recipe.contains("--mount=from=0,"), "{recipe}");
    let copy = action_by_identifier(&store, "image:5:copy");
    assert!(copy
        .inputs
        .iter()
        .any(|path| path.ends_with("instructions/2/image")));
}

#[test]
fn dockerfile_named_image_dependencies_that_declare_onbuild_select_whole_file_execution() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(
        workspace.path().join("Dockerfile"),
        "FROM parent\nCOPY a.txt /a\n",
    )
    .unwrap();
    std::fs::write(workspace.path().join("a.txt"), "alpha").unwrap();
    let source = format!(
        r#"{}
def _dockerfile_toolchain(ctx, auto_builder = False):
    return ("/tools/docker", "docker-test", "remote", "remote-builder")
def host_cached_command(argv, inputs, env = None, cwd = None, check = True, identity = None, files = None, merge_stderr = False):
    return host_command(argv, merge_stderr = merge_stderr, check = check)
def host_command(argv, merge_stderr = False, check = True):
    return ""
ctx = {{
    "label": {{"package": "", "name": "image", "id": "image"}},
    "attr": {{"pull": False}},
    "deps_by_role": {{"images": [{{"label_id": "parent", "layout": ".struo/out/parent/layout", "onbuild": True}}]}},
    "srcs": [],
    "build_dir": ".struo/out/image",
    "scratch_dir": ".struo/tmp/image",
    "verb": "build",
}}
result = repr(_dockerfile_image_impl(ctx))
"#,
        dockerfile_prelude_source()
    );
    let store = AnalysisStore::new(
        workspace.path().to_path_buf(),
        String::new(),
        ".struo/out/image".into(),
    );
    let (_, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    let provider = result.unwrap();
    assert!(
        provider.contains("\"execution_mode\": \"buildkit\""),
        "{provider}"
    );
    assert!(provider.contains("\"onbuild\": True"), "{provider}");
}

#[test]
fn dockerfile_named_images_select_the_layout_entry_by_their_first_tag() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(
        workspace.path().join("Dockerfile"),
        "FROM base\nCOPY a.txt /a\n",
    )
    .unwrap();
    std::fs::write(workspace.path().join("a.txt"), "alpha").unwrap();
    let source = format!(
        r#"{}
def _dockerfile_toolchain(ctx, auto_builder = False):
    return ("/tools/docker", "docker-test", "remote", "remote-builder")
def host_cached_command(argv, inputs, env = None, cwd = None, check = True, identity = None, files = None, merge_stderr = False):
    return host_command(argv, merge_stderr = merge_stderr, check = check)
def host_command(argv, merge_stderr = False, check = True):
    return ""
ctx = {{
    "label": {{"package": "", "name": "image", "id": "image"}},
    "attr": {{"execution_mode": "buildkit", "pull": False}},
    "deps_by_role": {{"images": [
        {{"label_id": "base", "layout": ".struo/out/base/layout", "tags": ["base:v1", "base:v2"], "target_kind": "oci_image"}},
    ]}},
    "srcs": [],
    "build_dir": ".struo/out/image",
    "scratch_dir": ".struo/tmp/image",
    "verb": "build",
}}
result = repr(_dockerfile_image_impl(ctx))
"#,
        dockerfile_prelude_source()
    );
    let store = AnalysisStore::new(
        workspace.path().to_path_buf(),
        String::new(),
        ".struo/out/image".into(),
    );
    let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    result.unwrap();
    let build = action_by_identifier(&store, "image:dockerfile-build");
    assert!(
        build
            .argv
            .iter()
            .any(|arg| arg.starts_with("base=oci-layout://")
                && arg.ends_with("/.struo/out/base/layout:v1")),
        "{:?}",
        build.argv
    );
}

#[test]
fn dockerfile_instruction_steps_select_the_tagged_entry_of_a_named_image_base() {
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("Dockerfile"), "FROM base\nRUN true\n").unwrap();
    let source = format!(
        r#"{}
def _dockerfile_toolchain(ctx, auto_builder = False):
    return ("/tools/docker", "docker-test", "remote", "remote-builder")
def host_cached_command(argv, inputs, env = None, cwd = None, check = True, identity = None, files = None, merge_stderr = False):
    return host_command(argv, merge_stderr = merge_stderr, check = check)
def host_command(argv, merge_stderr = False, check = True):
    return ""
ctx = {{
    "label": {{"package": "", "name": "image", "id": "image"}},
    "attr": {{"execution_mode": "instructions", "pull": False}},
    "deps_by_role": {{"images": [
        {{"label_id": "base", "layout": ".struo/out/base/layout", "tags": ["base:v1", "base:v2"], "target_kind": "oci_image", "onbuild": False}},
    ]}},
    "srcs": [],
    "build_dir": ".struo/out/image",
    "scratch_dir": ".struo/tmp/image",
    "verb": "build",
}}
result = repr(_dockerfile_image_impl(ctx))
"#,
        dockerfile_prelude_source()
    );
    let store = AnalysisStore::new(
        workspace.path().to_path_buf(),
        String::new(),
        ".struo/out/image".into(),
    );
    let (store, result) = with_active_store(store, || eval_prelude_source_to_repr(source));
    result.unwrap();
    let from = action_by_identifier(&store, "image:1:from");
    assert!(
        from.argv
            .iter()
            .any(|arg| arg == "struo_previous=oci-layout://.struo/out/base/layout:v1"),
        "{:?}",
        from.argv
    );
}

#[test]
fn dockerfile_copy_sources_resolve_the_stage_arguments_and_environment() {
    let (store, _) = analyze(
        "FROM scratch\nENV NAME=\"early\"\nARG SUFFIX=txt\nCOPY ${NAME}.$SUFFIX /early\nCOPY [\"$NAME.txt\", \"/json\"]\n",
        "build",
    );
    for identifier in ["image:4:copy", "image:5:copy"] {
        let action = action_by_identifier(&store, identifier);
        assert!(
            action.inputs.iter().any(|path| path == "early.txt"),
            "{identifier}"
        );
        assert!(
            !action.inputs.iter().any(|path| path == "late.txt"),
            "{identifier}"
        );
    }
}

#[test]
fn dockerfile_copy_sources_keep_the_full_context_when_a_variable_cannot_be_resolved() {
    let (store, _) = analyze(
        "FROM scratch\nARG UNSET\nENV LITERAL='$NAME' NAME=early\nCOPY $UNSET.txt /unset\nCOPY '$NAME.txt' /quoted\nCOPY $LITERAL.txt /literal\n",
        "build",
    );
    for identifier in ["image:4:copy", "image:5:copy", "image:6:copy"] {
        let action = action_by_identifier(&store, identifier);
        assert!(
            action.inputs.iter().any(|path| path == "early.txt"),
            "{identifier}"
        );
        assert!(
            action.inputs.iter().any(|path| path == "late.txt"),
            "{identifier}"
        );
    }
}

#[test]
fn dockerfile_copy_sources_keep_the_full_context_when_an_argument_and_environment_disagree() {
    let (store, _) = analyze(
        "FROM scratch\nARG NAME=late\nENV NAME=early\nCOPY $NAME.txt /picked\nENV OTHER=early\nARG OTHER=late\nCOPY $OTHER.txt /other\nARG ONLY=early\nCOPY $ONLY.txt /only\n",
        "build",
    );
    for identifier in ["image:4:copy", "image:7:copy"] {
        let ambiguous = action_by_identifier(&store, identifier);
        assert!(
            ambiguous.inputs.iter().any(|path| path == "early.txt"),
            "{identifier}"
        );
        assert!(
            ambiguous.inputs.iter().any(|path| path == "late.txt"),
            "{identifier}"
        );
    }
    let argument = action_by_identifier(&store, "image:9:copy");
    assert!(argument.inputs.iter().any(|path| path == "early.txt"));
    assert!(!argument.inputs.iter().any(|path| path == "late.txt"));
}

#[test]
fn dockerfile_instruction_snapshots_are_intermediate_and_the_export_is_not() {
    let (store, _) = analyze("FROM scratch\nCOPY early.txt /early\n", "build");
    assert!(action_by_identifier(&store, "image:1:from").intermediate);
    assert!(action_by_identifier(&store, "image:2:copy").intermediate);
    assert!(!action_by_identifier(&store, "image:dockerfile-export").intermediate);
    for identifier in ["image:1:from", "image:2:copy", "image:dockerfile-export"] {
        assert!(
            action_by_identifier(&store, identifier).read_only_outputs,
            "{identifier}"
        );
    }
}

#[test]
fn dockerfile_auto_exports_trailing_labels_without_rebuilding_the_copy() {
    let recipe = "FROM scratch\nCOPY early.txt /early\nLABEL example=one\n";
    let (before, _) = analyze(recipe, "build");
    let (after, _) = analyze(&recipe.replace("example=one", "example=two"), "build");
    let copy = action_by_identifier(&before, "image:2:copy");
    assert!(copy.intermediate);
    assert_eq!(copy.argv, action_by_identifier(&after, "image:2:copy").argv);
    assert_eq!(
        written(&before, "instructions/2/Dockerfile"),
        written(&after, "instructions/2/Dockerfile")
    );
    assert!(!before
        .actions
        .iter()
        .any(|action| action.identifier.as_deref() == Some("image:3:label")));
    let export = action_by_identifier(&before, "image:dockerfile-export");
    assert!(!export.intermediate);
    assert!(export
        .display_name
        .as_deref()
        .unwrap()
        .contains("LABEL line 3"));
    assert!(export
        .inputs
        .iter()
        .any(|path| path.ends_with("instructions/2/image")));
    assert!(written(&before, "export/Dockerfile").contains("LABEL example=one"));
    assert!(written(&after, "export/Dockerfile").contains("LABEL example=two"));
}

#[cfg(unix)]
#[test]
fn dockerfile_pinned_base_lookups_are_reused_across_analyses_but_failures_are_not() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::write(
        root.join("Dockerfile"),
        format!("FROM parent@sha256:{}\nRUN true\n", "a".repeat(64)),
    )
    .unwrap();
    let crane = root.join("crane");
    write_executable(
        &crane,
        r#"#!/bin/sh
cd "$(dirname "$0")"
echo "$1" >> calls
[ -e fail ] && exit 1
case "$1" in
  manifest) printf '{"mediaType":"application/vnd.oci.image.manifest.v1+json"}' ;;
  config) printf '{"os":"linux","architecture":"amd64","config":{}}' ;;
esac
"#,
    );
    let source = format!(
        r#"{}
def _dockerfile_toolchain(ctx, auto_builder = False):
    return ("/tools/docker", "docker-test", "remote", "remote-builder")
def _resolve_host_executable(name):
    return {crane:?} if name == "crane" else "/tools/" + name
ctx = {{"label": {{"package": "", "name": "image", "id": "image"}},
    "attr": {{"execution_mode": "instructions", "platform": "linux/amd64"}},
    "srcs": [], "build_dir": ".struo/out/image", "scratch_dir": ".struo/tmp/image", "verb": "build"}}
result = repr(_dockerfile_image_impl(ctx))
"#,
        dockerfile_prelude_source(),
        crane = crane.to_str().unwrap(),
    );
    let analyse = || {
        let store =
            AnalysisStore::new(root.to_path_buf(), String::new(), ".struo/out/image".into());
        with_active_store(store, || eval_prelude_source_to_repr(source.clone())).1
    };
    let calls = || std::fs::read_to_string(root.join("calls")).unwrap_or_default();

    std::fs::write(root.join("fail"), "").unwrap();
    let error = analyse().unwrap_err();
    assert!(error.contains("dockerfile_base_config_unknown"), "{error}");
    assert_eq!(calls(), "manifest\n");

    // The registry is back: the failed answer was not remembered.
    std::fs::remove_file(root.join("fail")).unwrap();
    analyse().unwrap();
    assert_eq!(calls(), "manifest\nmanifest\nconfig\n");

    // A digest-pinned base cannot change, so a later analysis asks nothing.
    analyse().unwrap();
    assert_eq!(calls(), "manifest\nmanifest\nconfig\n");
}

#[cfg(unix)]
#[test]
fn buildx_version_is_reused_until_its_plugin_changes() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    let docker = root.join("docker");
    write_executable(
        &docker,
        r#"#!/bin/sh
cd "$(dirname "$0")"
echo "$1 $2" >> calls
printf 'buildx %s\n' "$(cat config/cli-plugins/docker-buildx)"
"#,
    );
    let plugins = root.join("config/cli-plugins");
    std::fs::create_dir_all(&plugins).unwrap();
    std::fs::write(plugins.join("docker-buildx"), "v1").unwrap();
    let source = format!(
        r#"{}
_DOCKER_SYSTEM_PLUGIN_DIRS = []
def host_env(name):
    return {config:?} if name == "DOCKER_CONFIG" else ""
result = repr(_dockerfile_buildx_version({docker:?}))
"#,
        dockerfile_prelude_source(),
        config = root.join("config").to_str().unwrap(),
        docker = docker.to_str().unwrap(),
    );
    let version = || {
        let store = AnalysisStore::new(root.to_path_buf(), String::new(), String::new());
        with_active_store(store, || eval_prelude_source_to_repr(source.clone()))
            .1
            .unwrap()
    };
    let calls = || {
        std::fs::read_to_string(root.join("calls"))
            .unwrap_or_default()
            .lines()
            .count()
    };

    assert_eq!(version(), "\"buildx v1\"");
    assert_eq!(version(), "\"buildx v1\"");
    assert_eq!(calls(), 1);

    std::fs::write(plugins.join("docker-buildx"), "v2").unwrap();
    assert_eq!(version(), "\"buildx v2\"");
    assert_eq!(calls(), 2);

    // Docker may run a plugin from a directory its settings add, which the
    // remembered answer would not follow.
    std::fs::write(
        root.join("config/config.json"),
        r#"{"cliPluginsExtraDirs": ["/opt"]}"#,
    )
    .unwrap();
    version();
    version();
    assert_eq!(calls(), 4);
}
