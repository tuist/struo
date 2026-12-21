use struo_frontend::analysis::SecretCaching;

use super::*;

#[test]
fn secret_declarations_hold_names_and_sources_never_values() {
    let declared = eval_prelude_source_to_repr(
        r#"
forge_write = secret("forge-write", sources = [
    secret_from_user_config(),
    secret_from_env("STRUO_FORGE_WRITE"),
    secret_from_command(["op", "read", "op://eng/bot/token"], timeout_seconds = 10),
    secret_from_file("/home/dev/.codex/auth.json", json_path = "tokens.access"),
])
model = secret("model", source = secret_from_env("ANTHROPIC_API_KEY"))
result = repr([forge_write, model, forge_write == model, secret_from_env("A") == secret_from_env("A")])
"#
        .into(),
    )
    .unwrap();
    assert_eq!(
        declared,
        r#"[secret("forge-write"), secret("model"), False, True]"#
    );

    for (source, expected) in [
        (
            r#"secret("x", source = secret_from_env("A"), sources = [])"#,
            "exactly one of",
        ),
        (r#"secret("x")"#, "exactly one of"),
        (
            r#"secret("x", sources = ["STRUO_TOKEN"])"#,
            "expected a secret source",
        ),
        (r#"secret("x", sources = [])"#, "at least one source"),
        (
            r#"secret("Forge Write", source = secret_from_env("A"))"#,
            "lowercase",
        ),
        (
            r#"secret("x", sources = [secret_from_user_config(), secret_from_user_config()])"#,
            "more than once",
        ),
        (
            r#"secret_from_command(["bin/op", "read"])"#,
            "absolute path or a bare program name",
        ),
        (
            r#"secret_from_command(["op"], timeout_seconds = 0)"#,
            "between 1 and",
        ),
        (r#"secret_from_file("token")"#, "must be absolute"),
        (r#"secret_from_env("NOT-A-NAME")"#, "variable name"),
    ] {
        let error = eval_prelude_source_to_repr(format!("result = repr({source})")).unwrap_err();
        assert!(error.contains(expected), "{source}: {error}");
    }
}

fn declare(source: &str) -> Result<AnalysisStore, String> {
    let workspace = TempDir::new().unwrap();
    let store = store_for(workspace.path(), "p");
    let (store, result) = with_active_store(store, || {
        Module::with_temp_heap(|module| {
            let ast = AstModule::parse("secrets.star", source.to_string(), &Dialect::Standard)
                .map_err(|error| error.to_string())?;
            Evaluator::new(&module)
                .eval_module(ast, &globals_for_prelude())
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
    });
    result.map(|()| store)
}

#[test]
fn run_action_hands_secrets_over_as_markers_in_uncached_actions() {
    let store = declare(
        r#"
run_action(
    argv = ["publish"],
    outputs = [".struo/out/p/receipt"],
    env = {"MODE": "release"},
    secrets = {"REGISTRY_TOKEN": secret("registry", source = secret_from_env("CI_REGISTRY_TOKEN"))},
    cacheable = False,
    identifier = "publish",
)
"#,
    )
    .unwrap();
    let action = action_by_identifier(&store, "publish");
    assert_eq!(action.env["REGISTRY_TOKEN"], "{{struo.secret:registry}}");
    assert_eq!(action.env["MODE"], "release");
    assert_eq!(
        action.secrets.by_variable["REGISTRY_TOKEN"].name,
        "registry"
    );
    assert_eq!(action.secrets.caching, SecretCaching::Never);
    assert!(!action.cacheable);

    let store = declare(
        r#"
run_action(
    argv = ["fetch"],
    secrets = {"TOKEN": secret("registry", source = secret_from_env("CI_REGISTRY_TOKEN"))},
    secret_caching = "identity",
    identifier = "fetch",
)
"#,
    )
    .unwrap();
    let action = action_by_identifier(&store, "fetch");
    assert_eq!(action.secrets.caching, SecretCaching::Identity);
    assert!(action.cacheable);
}

#[test]
fn run_action_refuses_secrets_where_struo_cannot_keep_them_hidden() {
    let declared = r#"secret("registry", source = secret_from_env("CI_REGISTRY_TOKEN"))"#;
    for (call, expected) in [
        (
            format!(r#"run_action(argv = ["publish"], secrets = {{"TOKEN": {declared}}})"#),
            "cacheable = False",
        ),
        (
            format!(
                r#"run_action(argv = ["publish"], env = {{"TOKEN": "x"}}, secrets = {{"TOKEN": {declared}}}, cacheable = False)"#
            ),
            "both env and secrets",
        ),
        (
            format!(
                r#"run_action(argv = ["fetch"], secrets = {{"TOKEN": {declared}}}, secret_caching = "local", cacheable = False)"#
            ),
            "reuses results",
        ),
        (
            format!(
                r#"run_action(argv = ["fetch"], secrets = {{"TOKEN": {declared}}}, secret_caching = "always")"#
            ),
            "\"never\", \"local\", or \"identity\"",
        ),
        (
            format!(
                r#"run_action(argv = ["fetch"], secrets = {{"TOKEN": {declared}}}, secret_caching = "identity", inherit_parent_env = True, sandbox = "off")"#
            ),
            "inherit_parent_env",
        ),
        (
            format!(
                r#"run_action(argv = ["publish"], secrets = {{"TOKEN": {declared}}}, cacheable = False, outputs = ["publish.log"], stderr = "publish.log")"#
            ),
            "stdout or stderr",
        ),
        (
            r#"run_action(argv = ["fetch"], secret_caching = "local")"#.to_owned(),
            "secret_caching needs secrets",
        ),
        (
            r#"run_action(argv = ["publish"], secrets = {"TOKEN": "CI_REGISTRY_TOKEN"}, cacheable = False)"#
                .to_owned(),
            "must be a secret(...) value",
        ),
        (
            r#"run_action(argv = ["publish"], env = {"TOKEN": "{{struo.secret:registry}}"}, cacheable = False)"#
                .to_owned(),
            "can't name a secret directly",
        ),
        (
            format!(
                r#"run_action(argv = ["publish"], secrets = {{"LD_PRELOAD": {declared}}}, cacheable = False)"#
            ),
            "dynamic loader variable",
        ),
        (
            r#"run_action(argv = ["curl", "-H", "{{struo.secret:registry}}"], cacheable = False)"#
                .to_owned(),
            "can't name a secret directly",
        ),
    ] {
        let error = declare(&call).map(|_| ()).unwrap_err();
        assert!(error.contains(expected), "{call}: {error}");
    }
}
