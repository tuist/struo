use struo_foundation::SecretSource;
use struo_frontend::analysis::{secret_provider_kinds, secret_provider_source};

use super::*;

fn settings(json: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    let serde_json::Value::Object(map) = json else {
        panic!("settings must be an object");
    };
    map
}

fn argv(kind: &str, settings_json: serde_json::Value, reference: &str) -> Vec<String> {
    match secret_provider_source(kind, &settings(settings_json), reference).unwrap() {
        SecretSource::Command { argv, .. } => argv,
        other => panic!("{kind} returned {other:?}"),
    }
}

fn error(kind: &str, settings_json: serde_json::Value, reference: &str) -> String {
    format!(
        "{:#}",
        secret_provider_source(kind, &settings(settings_json), reference).unwrap_err()
    )
}

#[test]
fn secret_providers_turn_references_into_their_manager_commands() {
    assert_eq!(
        secret_provider_kinds(),
        [
            "aws_secrets_manager",
            "gcp_secret_manager",
            "onepassword",
            "vault"
        ]
    );
    assert_eq!(
        argv(
            "onepassword",
            serde_json::json!({"vault": "ci", "account": "acme.1password.com"}),
            "forge/token",
        ),
        [
            "op",
            "read",
            "--account",
            "acme.1password.com",
            "op://ci/forge/token"
        ]
    );
    assert_eq!(
        argv("onepassword", serde_json::json!({}), "op://eng/bot/token"),
        ["op", "read", "op://eng/bot/token"]
    );
    assert_eq!(
        argv(
            "vault",
            serde_json::json!({"mount": "kv", "address": "https://vault.example.com"}),
            "ci/forge#token",
        ),
        [
            "vault",
            "kv",
            "get",
            "-format=json",
            "-mount=kv",
            "-address=https://vault.example.com",
            "ci/forge"
        ]
    );
    assert_eq!(
        argv(
            "aws_secrets_manager",
            serde_json::json!({"region": "eu-west-1"}),
            "ci/forge",
        ),
        [
            "aws",
            "secretsmanager",
            "get-secret-value",
            "--secret-id",
            "ci/forge",
            "--output",
            "json",
            "--region",
            "eu-west-1"
        ]
    );
    assert_eq!(
        argv(
            "gcp_secret_manager",
            serde_json::json!({"project": "acme"}),
            "forge@3"
        ),
        [
            "gcloud",
            "secrets",
            "versions",
            "access",
            "3",
            "--secret=forge",
            "--project=acme"
        ]
    );
    match secret_provider_source(
        "aws_secrets_manager",
        &settings(serde_json::json!({"timeout_seconds": 90})),
        "ci/forge",
    )
    .unwrap()
    {
        SecretSource::Command {
            timeout_seconds, ..
        } => assert_eq!(timeout_seconds, 90),
        other => panic!("{other:?}"),
    }
}

/// Managers whose CLI prints the value and its version in one JSON document
/// report the version in access records.
#[test]
fn secret_providers_read_the_version_their_manager_reports() {
    for (kind, reference, value, version) in [
        (
            "vault",
            "ci/forge#token",
            "data.data.token",
            "data.metadata.version",
        ),
        (
            "aws_secrets_manager",
            "ci/forge",
            "SecretString",
            "VersionId",
        ),
    ] {
        match secret_provider_source(kind, &settings(serde_json::json!({})), reference).unwrap() {
            SecretSource::Command {
                json_path,
                version_json_path,
                ..
            } => {
                assert_eq!(json_path.as_deref(), Some(value), "{kind}");
                assert_eq!(version_json_path.as_deref(), Some(version), "{kind}");
            }
            other => panic!("{other:?}"),
        }
    }
    // Version 1 of Vault's KV engine keeps the field directly under `data`
    // and has no versions.
    match secret_provider_source(
        "vault",
        &settings(serde_json::json!({"kv_version": 1})),
        "ci/forge#token",
    )
    .unwrap()
    {
        SecretSource::Command {
            json_path,
            version_json_path,
            ..
        } => {
            assert_eq!(json_path.as_deref(), Some("data.token"));
            assert_eq!(version_json_path, None);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn secret_providers_refuse_references_and_settings_they_cannot_read() {
    for (kind, settings_json, reference, expected) in [
        (
            "onepassword",
            serde_json::json!({}),
            "forge/token",
            "sets `vault`",
        ),
        ("vault", serde_json::json!({}), "ci/forge", "path#field"),
        (
            "gcp_secret_manager",
            serde_json::json!({}),
            "forge@",
            "name@version",
        ),
        (
            "onepassword",
            serde_json::json!({"acount": "acme"}),
            "op://a/b/c",
            "account, vault, timeout_seconds",
        ),
        (
            "bitwarden",
            serde_json::json!({}),
            "x",
            "not a secret provider kind",
        ),
        (
            "aws_secrets_manager",
            serde_json::json!({"timeout_seconds": 0}),
            "ci/forge",
            "between 1 and 300",
        ),
    ] {
        let message = error(kind, settings_json, reference);
        assert!(message.contains(expected), "{kind}: {message}");
    }
}

#[test]
fn secret_from_provider_declares_a_reference_without_reading_it() {
    let shown = eval_prelude_source_to_repr(
        r#"forge = secret("forge-write", sources = [
    secret_from_provider("team", "ci/forge#token"),
    secret_from_env("STRUO_FORGE_WRITE"),
])
result = repr(forge) + " " + repr(secret_from_provider("team", "ci/forge#token"))
"#
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        shown,
        r#"secret("forge-write") secret_from_provider("team", "ci/forge#token")"#
    );
    let refused =
        eval_prelude_source_to_repr("result = secret_from_provider(\"team/ci\", \"x\")".into())
            .unwrap_err();
    assert!(refused.contains("secret provider `team/ci`"), "{refused}");
}
