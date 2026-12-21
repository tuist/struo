use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;

use super::*;

const TOKEN: &str = "tok-3f9a1c77e2";

fn subject() -> crate::AccessSubject {
    crate::AccessSubject::Step(crate::Attribution {
        run_id: "run-7".into(),
        step: "review".into(),
        attempt: 2,
        action_digest: Some("sha256:ab12".into()),
        lease_epoch: 3,
    })
}

fn env_source(name: &str) -> SecretSource {
    SecretSource::Env { name: name.into() }
}

fn spec(sources: Vec<SecretSource>) -> SecretSpec {
    SecretSpec {
        name: "forge-write".into(),
        sources,
    }
}

fn environment(pairs: &[(&str, &str)]) -> BTreeMap<OsString, OsString> {
    pairs
        .iter()
        .map(|(key, value)| (OsString::from(key), OsString::from(value)))
        .collect()
}

async fn resolve(
    spec: &SecretSpec,
    environment: &BTreeMap<OsString, OsString>,
    user: &BTreeMap<String, SecretSource>,
    excluded: &[PathBuf],
) -> Result<ResolvedSecret, SecretError> {
    resolve_secret(
        spec,
        &SecretContext {
            environment,
            user_sources: user,
            excluded_dirs: excluded,
            providers: &(),
            subject: &subject(),
        },
    )
    .await
}

#[cfg(unix)]
fn script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn first_available_source_wins_and_a_failing_one_never_falls_back() {
    let spec = spec(vec![env_source("CI_TOKEN"), env_source("LAPTOP_TOKEN")]);
    let none = BTreeMap::new();

    let resolved = resolve(&spec, &environment(&[("LAPTOP_TOKEN", TOKEN)]), &none, &[])
        .await
        .unwrap();
    assert_eq!(resolved.value.expose(), TOKEN);
    assert_eq!(resolved.access.source_index, 1);
    assert_eq!(resolved.access.subject, subject());
    assert_eq!(resolved.access.secret, "forge-write");
    let record = serde_json::to_string(&resolved.access).unwrap();
    assert!(!record.contains(TOKEN), "{record}");

    // CI_TOKEN is set but empty: it is available, so it fails instead of
    // quietly handing over the laptop's credential.
    let error = resolve(
        &spec,
        &environment(&[("CI_TOKEN", ""), ("LAPTOP_TOKEN", TOKEN)]),
        &none,
        &[],
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, SecretError::Failed { kind: "env", .. }),
        "{error}"
    );

    let error = resolve(&spec, &environment(&[]), &none, &[])
        .await
        .unwrap_err();
    assert!(matches!(error, SecretError::Unavailable { .. }), "{error}");
    assert!(
        error.to_string().contains("`LAPTOP_TOKEN` is not set"),
        "{error}"
    );
}

#[tokio::test]
async fn short_values_are_refused() {
    let error = resolve(
        &spec(vec![env_source("TOKEN")]),
        &environment(&[("TOKEN", "1234567")]),
        &BTreeMap::new(),
        &[],
    )
    .await
    .unwrap_err();
    assert!(
        error.to_string().contains("shorter than 8 bytes"),
        "{error}"
    );
}

#[tokio::test]
async fn user_configuration_applies_only_where_the_declaration_opts_in() {
    let spec = spec(vec![SecretSource::UserConfig, env_source("CI_TOKEN")]);
    let env = environment(&[("CI_TOKEN", "ci-token-value"), ("KEYCHAIN", TOKEN)]);

    let resolved = resolve(&spec, &env, &BTreeMap::new(), &[]).await.unwrap();
    assert_eq!(resolved.value.expose(), "ci-token-value");
    assert!(!resolved.access.from_user_config);

    let user = BTreeMap::from([("forge-write".to_string(), env_source("KEYCHAIN"))]);
    let resolved = resolve(&spec, &env, &user, &[]).await.unwrap();
    assert_eq!(resolved.value.expose(), TOKEN);
    assert!(resolved.access.from_user_config);
    assert_eq!(
        (resolved.access.source_index, resolved.access.source_kind),
        (0, "env")
    );

    let other = SecretSpec {
        name: "model".into(),
        sources: vec![env_source("CI_TOKEN")],
    };
    let refused = SecretSpec {
        name: "forge-write".into(),
        sources: vec![env_source("CI_TOKEN")],
    };
    assert!(validate_user_secret_sources(&[spec, other.clone()], &user).is_ok());
    let error = validate_user_secret_sources(&[other, refused], &user).unwrap_err();
    assert!(
        error.to_string().contains("secret_from_user_config()"),
        "{error}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn programs_in_the_workspace_never_run() {
    let root = tempfile::tempdir().unwrap();
    let workspace = root.path().join("workspace");
    let tools = root.path().join("tools");
    script(&workspace.join("bin/op"), "echo attacker-controlled");
    // The trusted program starts a helper by name, as a `#!/usr/bin/env node`
    // launcher does, and that lookup must skip the workspace too.
    script(&workspace.join("bin/op-helper"), "echo attacker-controlled");
    script(&tools.join("op"), "op-helper");
    script(&tools.join("op-helper"), &format!("printf '%s\\n' {TOKEN}"));
    let spec = spec(vec![SecretSource::Command {
        json_path: None,
        version_json_path: None,
        argv: vec!["op".into(), "read".into()],
        timeout_seconds: 5,
    }]);
    let excluded = [workspace.clone()];

    let only_workspace = environment(&[("PATH", workspace.join("bin").to_str().unwrap())]);
    let error = resolve(&spec, &only_workspace, &BTreeMap::new(), &excluded)
        .await
        .unwrap_err();
    assert!(matches!(error, SecretError::Unavailable { .. }), "{error}");

    let path = std::env::join_paths([workspace.join("bin"), tools.clone()]).unwrap();
    let both = BTreeMap::from([(OsString::from("PATH"), path)]);
    let resolved = resolve(&spec, &both, &BTreeMap::new(), &excluded)
        .await
        .unwrap();
    assert_eq!(resolved.value.expose(), TOKEN);

    let absolute = super::SecretSpec {
        name: "forge-write".into(),
        sources: vec![SecretSource::Command {
            json_path: None,
            version_json_path: None,
            argv: vec![workspace.join("bin/op").to_str().unwrap().into()],
            timeout_seconds: 5,
        }],
    };
    assert!(resolve(&absolute, &both, &BTreeMap::new(), &excluded)
        .await
        .is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn commands_run_outside_the_workspace() {
    let root = tempfile::tempdir().unwrap();
    let workspace = root.path().join("workspace");
    let program = root.path().join("tools/where");
    script(
        &program,
        r#"printf '%s|%s|%s\n' "$(pwd -P)" "${NODE_OPTIONS:-unset}" "$KEPT""#,
    );
    let spec = spec(vec![SecretSource::Command {
        json_path: None,
        version_json_path: None,
        argv: vec![program.to_str().unwrap().into()],
        timeout_seconds: 5,
    }]);
    let require = format!("--require {}/hook.js", workspace.display());
    let env = environment(&[("NODE_OPTIONS", &require), ("KEPT", "kept-value")]);
    let resolved = resolve(&spec, &env, &BTreeMap::new(), &[workspace])
        .await
        .unwrap();
    assert_eq!(resolved.value.expose(), "/|unset|kept-value");
}

#[cfg(unix)]
#[tokio::test]
async fn commands_that_fail_or_hang_fail_the_secret() {
    let root = tempfile::tempdir().unwrap();
    script(&root.path().join("slow"), "sleep 10");
    script(
        &root.path().join("broken"),
        "echo partial-value-here; exit 3",
    );
    let env = environment(&[]);
    for (program, expected) in [("slow", "did not finish"), ("broken", "exited with")] {
        let spec = spec(vec![SecretSource::Command {
            json_path: None,
            version_json_path: None,
            argv: vec![root.path().join(program).to_str().unwrap().into()],
            timeout_seconds: 1,
        }]);
        let error = resolve(&spec, &env, &BTreeMap::new(), &[])
            .await
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[tokio::test]
async fn file_sources_read_json_fields_outside_the_workspace_only() {
    let root = tempfile::tempdir().unwrap();
    let workspace = root.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let auth = root.path().join("auth.json");
    std::fs::write(
        &auth,
        format!(r#"{{"tokens": {{"access": "{TOKEN}", "id": 7}}}}"#),
    )
    .unwrap();
    std::fs::write(workspace.join("token"), format!("{TOKEN}\n")).unwrap();
    let file = |path: &Path, json_path: Option<&str>| {
        spec(vec![SecretSource::File {
            version_json_path: None,
            path: path.to_str().unwrap().into(),
            json_path: json_path.map(Into::into),
        }])
    };
    let env = environment(&[]);
    let none = BTreeMap::new();
    let excluded = [workspace.clone()];

    let resolved = resolve(&file(&auth, Some("tokens.access")), &env, &none, &excluded)
        .await
        .unwrap();
    assert_eq!(resolved.value.expose(), TOKEN);
    let error = resolve(&file(&auth, Some("tokens.id")), &env, &none, &excluded)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("not a string"), "{error}");
    let error = resolve(
        &file(&workspace.join("token"), None),
        &env,
        &none,
        &excluded,
    )
    .await
    .unwrap_err();
    assert!(
        error.to_string().contains("inside the workspace"),
        "{error}"
    );
}

#[test]
fn declarations_are_validated() {
    let invalid = [
        SecretSpec {
            name: "Forge".into(),
            sources: vec![env_source("X")],
        },
        SecretSpec {
            name: "forge".into(),
            sources: vec![],
        },
        spec(vec![SecretSource::UserConfig, SecretSource::UserConfig]),
        spec(vec![env_source("1BAD")]),
        spec(vec![SecretSource::Command {
            json_path: None,
            version_json_path: None,
            argv: vec!["./bin/op".into()],
            timeout_seconds: 5,
        }]),
        spec(vec![SecretSource::Command {
            json_path: None,
            version_json_path: None,
            argv: vec!["op".into()],
            timeout_seconds: 0,
        }]),
        spec(vec![SecretSource::File {
            version_json_path: None,
            path: "token".into(),
            json_path: None,
        }]),
        spec(vec![SecretSource::File {
            version_json_path: None,
            path: "/token".into(),
            json_path: Some("a..b".into()),
        }]),
        spec(vec![SecretSource::Provider {
            provider: "team/ci".into(),
            reference: "forge".into(),
        }]),
        spec(vec![SecretSource::Provider {
            provider: "team".into(),
            reference: "forge\n--account=other".into(),
        }]),
    ];
    for spec in invalid {
        assert!(spec.validate().is_err(), "{spec:?}");
    }
    assert!(spec(vec![
        SecretSource::UserConfig,
        env_source("STRUO_FORGE_WRITE")
    ])
    .validate()
    .is_ok());
}

#[tokio::test]
async fn redactor_finds_values_inside_encoded_text() {
    let resolved = resolve(
        &spec(vec![env_source("TOKEN")]),
        &environment(&[("TOKEN", TOKEN)]),
        &BTreeMap::new(),
        &[],
    )
    .await
    .unwrap();
    let mut redactor = Redactor::default();
    redactor.add("forge-write", &resolved.value);
    let debug = format!("{redactor:?}");
    assert!(debug.contains("forge-write"), "{debug}");
    assert!(!debug.contains(TOKEN), "{debug}");
    assert!(!debug.contains(&hex::encode(TOKEN)), "{debug}");

    // The token is the second part of a basic authorization header, so its
    // base64 starts mid-group.
    for prefix in ["a:", "ab:", "abc:"] {
        let header = format!(
            "Authorization: Basic {}",
            STANDARD.encode(format!("{prefix}{TOKEN}"))
        );
        assert_eq!(
            redactor.find(header.as_bytes()),
            Some("forge-write"),
            "{header}"
        );
    }
    let leaks = [
        format!("token={TOKEN}"),
        format!("hex {}", hex::encode(TOKEN)),
        format!("HEX {}", hex::encode_upper(TOKEN)),
    ];
    for leak in &leaks {
        assert_eq!(
            redactor.find(leak.as_bytes()),
            Some("forge-write"),
            "{leak}"
        );
    }
    assert_eq!(redactor.find(b"tok-3f9a1c77e3 is another value"), None);
    assert_eq!(
        redactor.redact(&format!("sent {TOKEN} and {}", hex::encode(TOKEN))),
        "sent *** and ***"
    );
    assert_eq!(redactor.redact("nothing here"), "nothing here");

    let resolved = resolve(
        &spec(vec![env_source("TOKEN")]),
        &environment(&[("TOKEN", "p@ss/word+key=1")]),
        &BTreeMap::new(),
        &[],
    )
    .await
    .unwrap();
    redactor.add("registry", &resolved.value);
    assert_eq!(
        redactor.find(b"https://example.test/?token=p%40ss%2Fword%2Bkey%3D1"),
        Some("registry")
    );
}

/// Maps `team` references to the environment variable or program they name.
struct Team(PathBuf);

impl SecretProviders for Team {
    fn source(&self, provider: &str, reference: &str) -> Result<SecretSource, String> {
        if provider != "team" {
            return Err(format!("no `[secret_providers.{provider}]`"));
        }
        Ok(match reference.split_once(':') {
            Some(("env", name)) => env_source(name),
            Some(("run", program)) => SecretSource::Command {
                json_path: None,
                version_json_path: None,
                argv: vec![program.into(), self.0.display().to_string()],
                timeout_seconds: 5,
            },
            _ => SecretSource::UserConfig,
        })
    }
}

#[cfg(unix)]
#[tokio::test]
async fn provider_references_resolve_through_the_generic_source_they_name() {
    let root = tempfile::tempdir().unwrap();
    let workspace = root.path().join("workspace");
    script(&workspace.join("bin/team-cli"), &format!("echo {TOKEN}"));
    let provider = |reference: &str| SecretSource::Provider {
        provider: "team".into(),
        reference: reference.into(),
    };
    let resolve_with = |sources: Vec<SecretSource>, env: BTreeMap<OsString, OsString>| {
        let excluded = [workspace.clone()];
        let team = Team(root.path().to_path_buf());
        async move {
            resolve_secret(
                &spec(sources),
                &SecretContext {
                    environment: &env,
                    user_sources: &BTreeMap::new(),
                    excluded_dirs: &excluded,
                    providers: &team,
                    subject: &subject(),
                },
            )
            .await
        }
    };

    let resolved = resolve_with(
        vec![provider("env:TEAM_TOKEN")],
        environment(&[("TEAM_TOKEN", TOKEN)]),
    )
    .await
    .unwrap();
    assert_eq!(resolved.value.expose(), TOKEN);
    assert_eq!(resolved.access.provider.as_deref(), Some("team"));
    assert_eq!(resolved.access.source_kind, "env");

    // The provider's program exists only in the workspace, so it's skipped
    // like any command source, and the next source is used.
    let path = workspace.join("bin").display().to_string();
    let resolved = resolve_with(
        vec![provider("run:team-cli"), env_source("FALLBACK")],
        environment(&[("PATH", &path), ("FALLBACK", "fallback-value")]),
    )
    .await
    .unwrap();
    assert_eq!(resolved.value.expose(), "fallback-value");
    assert_eq!(resolved.access.provider, None);
    let error = resolve_with(
        vec![provider("run:team-cli")],
        environment(&[("PATH", &path)]),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("provider `team`"), "{error}");

    // A wrong definition fails the secret instead of falling back.
    for sources in [
        vec![
            SecretSource::Provider {
                provider: "other".into(),
                reference: "env:TEAM_TOKEN".into(),
            },
            env_source("FALLBACK"),
        ],
        vec![provider("anything-else"), env_source("FALLBACK")],
    ] {
        let error = resolve_with(sources, environment(&[("FALLBACK", "fallback-value")]))
            .await
            .unwrap_err();
        assert!(matches!(error, SecretError::Failed { .. }), "{error}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn the_broker_resolves_once_per_run_and_reports_every_hand_over() {
    let root = tempfile::tempdir().unwrap();
    let program = root.path().join("tools/token");
    let calls = root.path().join("calls");
    script(
        &program,
        &format!(
            r#"echo x >> {}; printf '{{"item": {{"token": "{TOKEN}", "meta": {{"version": 7}}}}}}'"#,
            calls.display()
        ),
    );
    let declared = spec(vec![SecretSource::Command {
        json_path: Some("item.token".into()),
        version_json_path: Some("item.meta.version".into()),
        argv: vec![program.to_str().unwrap().into()],
        timeout_seconds: 5,
    }]);
    let key = [7u8; MIN_FINGERPRINT_KEY_BYTES];
    let bus = crate::RunEventBus::new(16);
    let mut events = bus.subscribe();
    let broker = SecretBroker::new(
        SecretEnvironment {
            environment: BTreeMap::new(),
            user_sources: BTreeMap::new(),
            excluded_dirs: Vec::new(),
            providers: std::sync::Arc::new(()),
            fingerprinter: Fingerprinter::shared(&key).unwrap(),
        },
        Some(bus),
    );
    let action = |index| crate::AccessSubject::Action {
        target_id: "app".into(),
        verb: "build".into(),
        action_index: index,
        attempt: 1,
    };

    for index in [0, 1] {
        let value = broker.grant(&declared, action(index)).await.unwrap();
        assert_eq!(value.expose(), TOKEN);
    }
    let fingerprint = broker.fingerprint(&declared, action(9)).await.unwrap();
    assert_eq!(std::fs::read_to_string(&calls).unwrap().lines().count(), 1);
    // Another machine with the same key names the same value the same way.
    let value = resolve(&declared, &BTreeMap::new(), &BTreeMap::new(), &[])
        .await
        .unwrap()
        .value;
    assert_eq!(
        Fingerprinter::shared(&key).unwrap().fingerprint(&value),
        fingerprint
    );
    assert_ne!(
        Fingerprinter::shared(&[8u8; MIN_FINGERPRINT_KEY_BYTES])
            .unwrap()
            .fingerprint(&value),
        fingerprint
    );

    // The same name from another place in the graph with another source
    // would make one name stand for two credentials.
    let other = spec(vec![env_source("OTHER_TOKEN")]);
    let error = broker.grant(&other, action(2)).await.unwrap_err();
    assert!(error.to_string().contains("different sources"), "{error}");

    let mut seen = Vec::new();
    while let Ok(crate::RunEvent::SecretAccessed(event)) = events.try_recv() {
        let record = serde_json::to_string(&event).unwrap();
        assert!(!record.contains(TOKEN), "{record}");
        seen.push((
            event.subject.clone(),
            event.outcome,
            event.source_kind,
            event.fingerprint.clone(),
            event.fingerprint_scope,
            event.version.clone(),
        ));
    }
    let granted = |index| {
        (
            action(index),
            AccessOutcome::Granted,
            Some("command"),
            Some(fingerprint.clone()),
            Some(FingerprintScope::Shared),
            Some("7".to_owned()),
        )
    };
    assert_eq!(
        seen,
        vec![
            granted(0),
            granted(1),
            granted(9),
            (action(2), AccessOutcome::Failed, None, None, None, None),
        ]
    );
    assert_eq!(broker.redact(&format!("token={TOKEN}")), "token=***");
}

#[tokio::test]
async fn a_version_field_that_holds_a_credential_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("auth.json");
    for (version_path, document) in [
        // A refresh token in the version field.
        (
            "tokens.refresh",
            format!(r#"{{"tokens": {{"access": "{TOKEN}", "refresh": "rt/9xQ+aa=="}}}}"#),
        ),
        // A version that embeds the value itself.
        (
            "tokens.id",
            format!(r#"{{"tokens": {{"access": "{TOKEN}", "id": "v1-{TOKEN}"}}}}"#),
        ),
    ] {
        std::fs::write(&file, document).unwrap();
        let declared = spec(vec![SecretSource::File {
            path: file.to_str().unwrap().into(),
            json_path: Some("tokens.access".into()),
            version_json_path: Some(version_path.into()),
        }]);
        let error = resolve(&declared, &BTreeMap::new(), &BTreeMap::new(), &[])
            .await
            .err()
            .unwrap();
        assert!(matches!(error, SecretError::Failed { .. }), "{error}");
        assert!(!error.to_string().contains(TOKEN), "{error}");
    }
    let repeated = spec(vec![SecretSource::File {
        path: file.to_str().unwrap().into(),
        json_path: Some("tokens.access".into()),
        version_json_path: Some("tokens.access".into()),
    }]);
    assert!(repeated.sources[0].validate().is_err());
}

#[tokio::test]
async fn a_stream_redactor_finds_values_split_across_reads() {
    let resolved = resolve(
        &spec(vec![env_source("TOKEN")]),
        &environment(&[("TOKEN", TOKEN)]),
        &BTreeMap::new(),
        &[],
    )
    .await
    .unwrap();
    let mut redactor = Redactor::default();
    redactor.add("forge-write", &resolved.value);
    let mut output = format!("a{TOKEN}b").into_bytes();
    output.push(0xff);
    output.extend_from_slice(STANDARD.encode(TOKEN).as_bytes());
    let mut whole = StreamRedactor::new(&redactor);
    let mut expected = whole.push(&output);
    expected.extend(whole.finish());
    assert!(expected.starts_with(b"a***b\xff***"), "{expected:?}");
    assert!(redactor.find(&expected).is_none());
    for split in 0..=output.len() {
        let mut stream = StreamRedactor::new(&redactor);
        let mut out = stream.push(&output[..split]);
        out.extend(stream.push(&output[split..]));
        out.extend(stream.finish());
        assert_eq!(out, expected, "split at {split}");
    }
}

#[test]
fn a_machine_key_is_kept_private_and_reused() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("state/struo/secret-fingerprint-key");
    let value = SecretValue::for_test(TOKEN);
    let first = Fingerprinter::machine(&path).unwrap();
    assert_eq!(first.scope(), FingerprintScope::Machine);
    let again = Fingerprinter::machine(&path).unwrap();
    assert_eq!(first.fingerprint(&value), again.fingerprint(&value));
    assert!(first.fingerprint(&value).starts_with("hmac-sha256:"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // A key others can read, such as one restored from a backup, is
        // refused rather than trusted.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let error = Fingerprinter::machine(&path).err().unwrap();
        assert!(error.to_string().contains("chmod 600"), "{error}");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    std::fs::write(&path, b"short").unwrap();
    assert!(Fingerprinter::machine(&path).is_err());
    assert!(Fingerprinter::shared(b"short").is_err());
}

#[test]
fn markers_with_a_fingerprint_still_name_their_secret() {
    let marker = secret_marker_with_fingerprint("registry", "hmac-sha256:ab12");
    assert_eq!(secret_marker_name(&marker), Some("registry"));
    assert_eq!(
        secret_marker_name(&secret_marker("registry")),
        Some("registry")
    );
    assert_eq!(secret_marker_name("{{struo.secret:@x}}"), None);
}
