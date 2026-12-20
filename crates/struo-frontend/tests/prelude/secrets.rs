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
