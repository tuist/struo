use super::test_support::FakeIssuer;
use super::*;

fn settings(server: Option<&str>, grant: Option<OidcGrant>) -> OidcSettings {
    OidcSettings {
        authorization_server: server.map(str::to_string),
        grant,
        resource: server.map(|_| "https://cache.example.com".to_string()),
        scope: server.map(|_| "cache:write".to_string()),
        ..OidcSettings::default()
    }
}

#[tokio::test]
async fn without_an_authorization_server_the_identity_token_is_the_bearer_for_the_service_origin() {
    let issuer = FakeIssuer::start().await;
    let credential = OidcCredential::with_source(
        "grpcs://remote.example.com:8443/instance",
        OidcSettings::default(),
        Some(issuer.source()),
        "test",
    )
    .unwrap();
    let token = credential.token().await.unwrap();
    assert_eq!(token, credential.token().await.unwrap(), "cached");
    let recorded = issuer.recorded.lock().unwrap();
    assert_eq!(recorded.audiences, ["https://remote.example.com:8443"]);
    assert!(recorded.forms.is_empty());
}

#[tokio::test]
async fn jwt_bearer_and_token_exchange_send_their_standard_forms() {
    for (grant, expected) in [
        (
            None,
            vec![
                ("assertion", "<identity>"),
                ("grant_type", JWT_BEARER_GRANT),
                ("resource", "https://cache.example.com"),
                ("scope", "cache:write"),
            ],
        ),
        (
            Some(OidcGrant::TokenExchange),
            vec![
                ("grant_type", TOKEN_EXCHANGE_GRANT),
                ("requested_token_type", ACCESS_TOKEN_TYPE),
                ("resource", "https://cache.example.com"),
                ("scope", "cache:write"),
                ("subject_token", "<identity>"),
                ("subject_token_type", JWT_TOKEN_TYPE),
            ],
        ),
    ] {
        let issuer = FakeIssuer::start().await;
        let credential = OidcCredential::with_source(
            "https://cache.example.com",
            settings(Some(&issuer.url), grant),
            Some(issuer.source()),
            "test",
        )
        .unwrap();
        assert_eq!(credential.token().await.unwrap(), "access-1");
        let recorded = issuer.recorded.lock().unwrap();
        assert_eq!(
            recorded.audiences,
            std::slice::from_ref(&issuer.url),
            "audience is the issuer"
        );
        let form: Vec<(String, String)> = recorded.forms[0]
            .iter()
            .map(|(name, value)| {
                let shown = if value.starts_with("eyJ") {
                    "<identity>"
                } else {
                    value
                };
                (name.clone(), shown.to_string())
            })
            .collect();
        let expected: Vec<(String, String)> = expected
            .into_iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        assert_eq!(form, expected, "{grant:?}");
    }
}

#[tokio::test]
async fn a_rejection_refreshes_once_for_many_concurrent_refusals() {
    let issuer = FakeIssuer::start().await;
    let credential = OidcCredential::with_source(
        "https://cache.example.com",
        settings(Some(&issuer.url), None),
        Some(issuer.source()),
        "test",
    )
    .unwrap();
    let first = credential.token().await.unwrap();
    for _ in 0..8 {
        credential.invalidate(Some(&first)).await;
        let current = credential.token().await.unwrap();
        assert_eq!(
            current, "access-2",
            "one refresh serves every refused request"
        );
    }
    assert_eq!(issuer.recorded.lock().unwrap().forms.len(), 2);
}

#[tokio::test]
async fn a_short_lived_identity_token_is_minted_again_before_it_expires() {
    let issuer = FakeIssuer::start().await;
    issuer.recorded.lock().unwrap().lifetime = Some(2);
    let credential = OidcCredential::with_source(
        "https://cache.example.com",
        OidcSettings::default(),
        Some(issuer.source()),
        "test",
    )
    .unwrap();
    let first = credential.token().await.unwrap();
    assert_eq!(
        first,
        credential.token().await.unwrap(),
        "reused while fresh"
    );
    // A two-second token is replaced halfway through its life.
    tokio::time::sleep(Duration::from_millis(2100)).await;
    assert_ne!(first, credential.token().await.unwrap());
}

#[tokio::test]
async fn refusals_report_the_oauth_code_without_server_text() {
    let issuer = FakeIssuer::start().await;
    issuer.recorded.lock().unwrap().refuse = Some((
        400,
        r#"{"error":"invalid_grant","error_description":"token eyJsecret rejected"}"#.into(),
    ));
    let credential = OidcCredential::with_source(
        "https://cache.example.com",
        settings(Some(&issuer.url), None),
        Some(issuer.source()),
        "test",
    )
    .unwrap();
    let error = credential.token().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Refused);
    let text = format!("{error} {error:?}");
    assert!(text.contains("invalid_grant"), "{text}");
    assert!(!text.contains("eyJ"), "{text}");
    assert_eq!(
        issuer.recorded.lock().unwrap().forms.len(),
        1,
        "refusals are not retried"
    );
}

#[tokio::test]
async fn metadata_must_name_the_issuer_and_support_the_grant() {
    let issuer = FakeIssuer::start().await;
    issuer.recorded.lock().unwrap().metadata_issuer = Some("https://evil.example.com".into());
    let credential = OidcCredential::with_source(
        "https://cache.example.com",
        settings(Some(&issuer.url), None),
        Some(issuer.source()),
        "test",
    )
    .unwrap();
    assert!(credential.token().await.is_err());

    let issuer = FakeIssuer::start().await;
    issuer.recorded.lock().unwrap().grants = Some(vec!["client_credentials".into()]);
    let credential = OidcCredential::with_source(
        "https://cache.example.com",
        settings(Some(&issuer.url), None),
        Some(issuer.source()),
        "test",
    )
    .unwrap();
    let error = credential.token().await.unwrap_err();
    assert!(error.to_string().contains(JWT_BEARER_GRANT), "{error}");
    assert!(
        issuer.recorded.lock().unwrap().audiences.is_empty(),
        "no token minted first"
    );
}

#[test]
fn configuration_refuses_plaintext_and_dangling_exchange_settings() {
    for (url, settings) in [
        ("http://cache.example.com", OidcSettings::default()),
        ("grpc://cache.example.com", OidcSettings::default()),
        (
            "https://cache.example.com",
            OidcSettings {
                authorization_server: Some("http://auth.example.com".into()),
                ..OidcSettings::default()
            },
        ),
        (
            "https://user:pass@cache.example.com",
            OidcSettings::default(),
        ),
        (
            "https://cache.example.com",
            OidcSettings {
                authorization_server: Some("https://user:pass@auth.example.com".into()),
                ..OidcSettings::default()
            },
        ),
        (
            "https://cache.example.com",
            OidcSettings {
                scope: Some("read".into()),
                ..OidcSettings::default()
            },
        ),
    ] {
        assert!(OidcCredential::new(url, settings, "test").is_err(), "{url}");
    }
    OidcCredential::new("grpc://127.0.0.1:9092", OidcSettings::default(), "test").unwrap();
    assert_eq!(
        origin(&Url::parse("grpcs://cache.example.com:443/v1").unwrap()),
        "https://cache.example.com"
    );
    assert_eq!(
        origin(&Url::parse("grpcs://cache.example.com:8443/v1").unwrap()),
        "https://cache.example.com:8443"
    );
    assert_eq!(
        origin(&Url::parse("grpc://127.0.0.1:80").unwrap()),
        "http://127.0.0.1"
    );
}

#[tokio::test]
async fn discovery_falls_back_to_openid_configuration_and_rejects_userinfo_endpoints() {
    let issuer = FakeIssuer::start().await;
    issuer.recorded.lock().unwrap().openid_discovery_only = true;
    let credential = OidcCredential::with_source(
        "https://cache.example.com",
        settings(Some(&issuer.url), None),
        Some(issuer.source()),
        "test",
    )
    .unwrap();
    assert_eq!(credential.token().await.unwrap(), "access-1");

    let issuer = FakeIssuer::start().await;
    issuer.recorded.lock().unwrap().metadata_token_endpoint =
        Some("https://user:pass@auth.example.com/token".into());
    let credential = OidcCredential::with_source(
        "https://cache.example.com",
        settings(Some(&issuer.url), None),
        Some(issuer.source()),
        "test",
    )
    .unwrap();
    assert!(credential.token().await.is_err());
}

#[test]
fn metadata_urls_follow_rfc_8414() {
    for (issuer, expected) in [
        (
            "https://auth.example.com",
            "https://auth.example.com/.well-known/oauth-authorization-server",
        ),
        (
            "https://auth.example.com/",
            "https://auth.example.com/.well-known/oauth-authorization-server",
        ),
        (
            "https://auth.example.com/tenant/a",
            "https://auth.example.com/.well-known/oauth-authorization-server/tenant/a",
        ),
    ] {
        assert_eq!(
            metadata_url(&Url::parse(issuer).unwrap()).as_str(),
            expected
        );
    }
}

#[test]
fn detection_prefers_an_explicit_token_then_github_then_amp() {
    let detect = |vars: &[(&str, &str)]| {
        IdentitySource::detect_with(|name| {
            vars.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v).to_string())
        })
        .map(|source| format!("{source:?}"))
    };
    let github = [
        ("ACTIONS_ID_TOKEN_REQUEST_URL", "https://x"),
        ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "t"),
    ];
    assert_eq!(detect(&github).unwrap(), "GitHubActions");
    let mut both = github.to_vec();
    both.push((OIDC_TOKEN_ENV, "jwt"));
    assert_eq!(detect(&both).unwrap(), "Environment");
    assert_eq!(detect(&[("AMP_ORB", "1")]).unwrap(), "Amp");
    let error = detect(&[("CI", "true")]).unwrap_err();
    assert!(error.to_string().contains(OIDC_TOKEN_ENV));
}

#[test]
fn environment_token_audience_matches_string_or_array_claims() {
    let make = |payload: &str| {
        let header = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"alg":"none"}"#);
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload);
        format!("{header}.{payload}.sig")
    };
    let single = make(r#"{"aud":"https://cache.example.com"}"#);
    let array = make(r#"{"aud":["https://other.example.com","https://cache.example.com"]}"#);
    let missing = make(r#"{"sub":"job-1"}"#);

    let float_exp = make(r#"{"aud":"https://cache.example.com","exp":4102444800.5}"#);

    assert!(jwt_has_audience(&single, "https://cache.example.com"));
    assert!(jwt_has_audience(&float_exp, "https://cache.example.com"));
    assert!(jwt_lifetime(&float_exp).is_some());
    assert!(!jwt_has_audience(&single, "https://attacker.example.com"));
    assert!(jwt_has_audience(&array, "https://cache.example.com"));
    assert!(!jwt_has_audience(&array, "https://attacker.example.com"));
    assert!(!jwt_has_audience(&missing, "https://cache.example.com"));
    assert!(!jwt_has_audience(
        "opaque-token",
        "https://cache.example.com"
    ));
}
