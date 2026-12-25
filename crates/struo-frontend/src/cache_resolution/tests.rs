use crate::starlark_manifest::write_declaring;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::{resolve_cache_provider, user_secret_sources, ResolvedCacheProviderConfig};

fn user_config_path(root: &Path) -> PathBuf {
    root.join("config").join("struo").join("config.toml")
}

fn write_user_config(root: &Path, body: &str) -> PathBuf {
    let path = user_config_path(root);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, body).unwrap();
    path
}

#[test]
fn defaults_to_local_without_configuration() {
    let tmp = TempDir::new().unwrap();

    let config = resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).unwrap();

    assert_eq!(config, ResolvedCacheProviderConfig::Local);
}

#[test]
fn workspace_provider_beats_user_default() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("struo.star"),
        r#"use_infrastructure(
    cache = {"provider": "local"},
)

infrastructure(
    name = "local",
    kind = "local",
)
"#,
    )
    .unwrap();
    let user_config = write_user_config(
        tmp.path(),
        r#"
[infrastructure.cache]
name = "tuist"

[infrastructures.tuist]
kind = "tuist"
account = "acme"
"#,
    );

    let config = resolve_cache_provider(tmp.path(), &user_config, None).unwrap();

    assert_eq!(config, ResolvedCacheProviderConfig::Local);
}

#[test]
fn override_beats_workspace_provider() {
    let tmp = TempDir::new().unwrap();
    write_declaring(
        tmp.path(),
        "",
        r#"
[cache_provider]
kind = "tuist"
account = "acme"
"#,
    );

    let config = resolve_cache_provider(
        tmp.path(),
        &user_config_path(tmp.path()),
        Some("local".to_string()),
    )
    .unwrap();

    assert_eq!(config, ResolvedCacheProviderConfig::Local);
}

#[test]
fn resolves_named_workspace_provider_scope() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("struo.star"),
        r#"use_infrastructure(
    cache = {"project": "app", "provider": "shared"},
)

infrastructure(
    name = "shared",
    account = "acme",
    kind = "tuist",
    project = "default",
    url = "https://cache.example.com",
)
"#,
    )
    .unwrap();

    let config = resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).unwrap();
    let ResolvedCacheProviderConfig::Tuist(config) = config else {
        panic!("expected remote cache provider");
    };

    assert_eq!(config.provider_name, "shared");
    assert_eq!(config.url, "https://cache.example.com");
    assert_eq!(config.account.as_deref(), Some("acme"));
    assert_eq!(config.project.as_deref(), Some("app"));
}

#[test]
fn resolves_user_default_provider() {
    let tmp = TempDir::new().unwrap();
    let user_config = write_user_config(
        tmp.path(),
        r#"
[infrastructure.cache]
name = "shared"
project = "app"

[infrastructures.shared]
kind = "tuist"
url = "https://cache.example.com"
account = "acme"

[secrets.forge-write]
source = { command = ["/usr/bin/security", "find-generic-password", "-w"] }
"#,
    );

    let config = resolve_cache_provider(tmp.path(), &user_config, None).unwrap();
    let ResolvedCacheProviderConfig::Tuist(config) = config else {
        panic!("expected remote cache provider");
    };

    assert_eq!(config.provider_name, "shared");
    assert_eq!(config.project.as_deref(), Some("app"));
}

#[test]
fn user_secret_sources_are_read_and_checked() {
    let tmp = TempDir::new().unwrap();
    assert!(user_secret_sources(&user_config_path(tmp.path()))
        .unwrap()
        .is_empty());
    let user_config = write_user_config(
        tmp.path(),
        r#"
[secrets.forge-write]
source = { command = ["/usr/bin/security", "find-generic-password", "-w"] }

[secrets.model]
source = { file = "/home/dev/.codex/auth.json", json_path = "tokens.access" }
"#,
    );
    let sources = user_secret_sources(&user_config).unwrap();
    assert_eq!(
        sources["forge-write"],
        struo_foundation::SecretSource::Command {
            json_path: None,
            version_json_path: None,
            argv: vec![
                "/usr/bin/security".into(),
                "find-generic-password".into(),
                "-w".into()
            ],
            timeout_seconds: 30,
        }
    );
    assert_eq!(
        sources["model"],
        struo_foundation::SecretSource::File {
            version_json_path: None,
            path: "/home/dev/.codex/auth.json".into(),
            json_path: Some("tokens.access".into()),
        }
    );

    for (entry, expected) in [
        (r#"source = { env = "A", file = "/a" }"#, "exactly one of"),
        (r#"source = { command = ["bin/op"] }"#, "absolute path"),
        (r#"source = { file = "token" }"#, "must be absolute"),
        (
            r#"source = { env = "A" }
extra = 1"#,
            "unknown field",
        ),
    ] {
        let user_config = write_user_config(tmp.path(), &format!("[secrets.x]\n{entry}\n"));
        let error = user_secret_sources(&user_config).unwrap_err().to_string();
        assert!(error.contains(expected), "{entry}: {error}");
        // A bad entry fails every command that reads the configuration, as
        // other typos there do.
        assert!(resolve_cache_provider(tmp.path(), &user_config, None).is_err());
    }
}

#[test]
fn resolves_legacy_tuist_manifest() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("Tuist.swift"),
        r#"
let ignored = "fullHandle: \"wrong/value\""
let tuist = Tuist(
    url: "https://cache.example.com",
    fullHandle: "acme/app"
)
"#,
    )
    .unwrap();

    let config = resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).unwrap();
    let ResolvedCacheProviderConfig::Tuist(config) = config else {
        panic!("expected remote cache provider");
    };

    assert_eq!(config.account.as_deref(), Some("acme"));
    assert_eq!(config.project.as_deref(), Some("app"));
    assert_eq!(config.url, "https://cache.example.com");
}

#[test]
fn rejects_malformed_legacy_handle() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("tuist.toml"), "project = \"invalid\"\n").unwrap();

    let error =
        resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).unwrap_err();

    assert!(error.to_string().contains("account/project"));
}

#[test]
fn object_store_providers_resolve_from_workspace_direct_and_user_config() {
    use super::ResolvedObjectStoreCacheProviderConfig;
    use crate::ObjectStoreCacheProviderConfig;
    use std::collections::BTreeMap;

    let tmp = TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("struo.star"),
        r#"use_infrastructure(
    cache = {"provider": "bucket"},
)

infrastructure(
    name = "bucket",
    kind = "object_store",
    options = {"endpoint": "http://localhost:9000", "region": "us-east-1"},
    read_only = True,
    url = "s3://team-cache/struo",
)
"#,
    )
    .unwrap();
    let config = resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).unwrap();
    assert_eq!(
        config,
        ResolvedCacheProviderConfig::ObjectStore(ResolvedObjectStoreCacheProviderConfig {
            provider_name: "bucket".to_string(),
            store: ObjectStoreCacheProviderConfig {
                url: "s3://team-cache/struo".to_string(),
                options: BTreeMap::from([
                    ("endpoint".to_string(), "http://localhost:9000".to_string()),
                    ("region".to_string(), "us-east-1".to_string()),
                ]),
                read_only: true,
            },
        })
    );

    write_declaring(
        tmp.path(),
        "",
        "[cache_provider]\nkind = \"object_store\"\nurl = \"gs://team-cache\"\n",
    );
    let ResolvedCacheProviderConfig::ObjectStore(direct) =
        resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).unwrap()
    else {
        panic!("expected object store");
    };
    assert_eq!(direct.store.url, "gs://team-cache");
    assert!(!direct.store.read_only);

    std::fs::remove_file(tmp.path().join("struo.star")).unwrap();
    let user_config = write_user_config(
        tmp.path(),
        "[infrastructure.cache]\nname = \"dev\"\n\n[infrastructures.dev]\nkind = \"object_store\"\nurl = \"az://cache\"\n",
    );
    let ResolvedCacheProviderConfig::ObjectStore(user) =
        resolve_cache_provider(tmp.path(), &user_config, None).unwrap()
    else {
        panic!("expected object store");
    };
    assert_eq!(
        (user.provider_name.as_str(), user.store.url.as_str()),
        ("dev", "az://cache")
    );
}

#[test]
fn object_store_providers_reject_unknown_fields() {
    let tmp = TempDir::new().unwrap();
    write_declaring(
        tmp.path(),
        "",
        "[cache_provider]\nkind = \"object_store\"\nurl = \"s3://b\"\nsecret_access_key = \"x\"\n",
    );
    assert!(resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).is_err());
}

#[test]
fn reapi_providers_resolve_and_keep_credentials_out_of_the_manifest() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("struo.star"),
        r#"use_infrastructure(
    cache = {"provider": "bazel"},
)

infrastructure(
    name = "bazel",
    headers_env = {"x-api-key": "BAZEL_API_KEY"},
    instance_name = "main",
    kind = "reapi",
    platform = {"OSFamily": "linux"},
    url = "grpcs://remote.example.com",
)
"#,
    )
    .unwrap();
    let ResolvedCacheProviderConfig::Reapi(resolved) =
        resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).unwrap()
    else {
        panic!("expected a reapi provider");
    };
    assert_eq!(resolved.provider_name, "bazel");
    assert_eq!(resolved.service.instance_name, "main");
    assert_eq!(
        resolved
            .service
            .headers_env
            .get("x-api-key")
            .map(String::as_str),
        Some("BAZEL_API_KEY")
    );
    assert_eq!(
        resolved
            .service
            .platform
            .get("OSFamily")
            .map(String::as_str),
        Some("linux")
    );

    for invalid in [
        "url = \"\"",
        "url = \"grpc://c\"\ntoken = \"literal\"",
        "url = \"grpc://c\"\nmax_concurrency = 0",
    ] {
        write_declaring(tmp.path(), "", &format!("[infrastructure.cache]\nprovider = \"bazel\"\n\n[infrastructures.bazel]\nkind = \"reapi\"\n{invalid}\n"));
        assert!(
            resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).is_err(),
            "{invalid}"
        );
    }

    write_declaring(tmp.path(), "", "[cache_provider]\nkind = \"reapi\"\nurl = \"https://bazel-cache.example.com\"\nread_only = true\n");
    let ResolvedCacheProviderConfig::Reapi(direct) =
        resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).unwrap()
    else {
        panic!("expected a direct reapi provider");
    };
    assert_eq!(
        (direct.service.url.as_str(), direct.service.read_only),
        ("https://bazel-cache.example.com", true)
    );
    write_declaring(
        tmp.path(),
        "",
        "[cache_provider]\nkind = \"reapi\"\nurl = \"grpc://c\"\nmax_concurrency = 0\n",
    );
    assert!(resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).is_err());

    std::fs::remove_file(tmp.path().join("struo.star")).unwrap();
    let user_config = write_user_config(
        tmp.path(),
        "[infrastructure.cache]\nname = \"team\"\n\n[infrastructures.team]\nkind = \"reapi\"\nurl = \"grpcs://remote.example.com\"\n\n[infrastructures.team.auth]\nkind = \"basic\"\nusername_env = \"CACHE_USER\"\npassword_env = \"CACHE_PASSWORD\"\n",
    );
    let ResolvedCacheProviderConfig::Reapi(user) =
        resolve_cache_provider(tmp.path(), &user_config, None).unwrap()
    else {
        panic!("expected a personal reapi provider");
    };
    assert_eq!(user.provider_name, "team");
    assert_eq!(
        user.service.auth.as_deref(),
        Some(&crate::InfrastructureAuthConfig::Basic {
            username_env: "CACHE_USER".to_string(),
            password_env: "CACHE_PASSWORD".to_string(),
        })
    );
    assert!(!user.service.read_only);
}

#[test]
fn oidc_auth_audience_and_exchange_are_user_config_only() {
    let tmp = TempDir::new().unwrap();
    for (manifest, rejected_field) in [
        (
            "[cache_provider]\nkind = \"http_cache\"\nurl = \"https://c\"\nauth = { kind = \"oidc\", audience = \"sts.amazonaws.com\" }\n",
            Some("auth.audience"),
        ),
        (
            "[infrastructure.cache]\nname = \"r\"\n\n[infrastructures.r]\nkind = \"reapi\"\nurl = \"grpcs://c\"\n\n[infrastructures.r.auth]\nkind = \"oidc\"\naudience = \"sts.amazonaws.com\"\n",
            Some("auth.audience"),
        ),
        (
            "[cache_provider]\nkind = \"http_cache\"\nurl = \"https://c\"\nauth = { kind = \"oidc\", authorization_server = \"https://auth.c\", grant = \"token-exchange\" }\n",
            Some("auth.authorization_server"),
        ),
        (
            "[infrastructure.cache]\nname = \"r\"\n\n[infrastructures.r]\nkind = \"reapi\"\nurl = \"grpcs://c\"\n\n[infrastructures.r.auth]\nkind = \"oidc\"\nauthorization_server = \"https://auth.c\"\n",
            Some("auth.authorization_server"),
        ),
        (
            "[cache_provider]\nkind = \"http_cache\"\nurl = \"https://c\"\nauth = { kind = \"oidc\" }\n",
            None,
        ),
    ] {
        write_declaring(tmp.path(), "", manifest);
        let result = resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None);
        match rejected_field {
            Some(field) => {
                let error = result
                    .unwrap_err();
                assert!(error.to_string().contains(field), "{manifest}: {error}");
            }
            None => {
                assert!(result.is_ok(), "{manifest}: {result:?}");
            }
        }
    }

    std::fs::remove_file(tmp.path().join("struo.star")).unwrap();
    let user_oidc = write_user_config(
        tmp.path(),
        "[infrastructure.cache]\nname = \"team\"\n\n[infrastructures.team]\nkind = \"reapi\"\nurl = \"grpcs://remote.example.com\"\n\n[infrastructures.team.auth]\nkind = \"oidc\"\naudience = \"https://auth.example.com\"\nauthorization_server = \"https://auth.example.com\"\ngrant = \"jwt-bearer\"\n",
    );
    let ResolvedCacheProviderConfig::Reapi(oidc_user) =
        resolve_cache_provider(tmp.path(), &user_oidc, None).unwrap()
    else {
        panic!("expected a personal oidc reapi provider");
    };
    assert_eq!(
        oidc_user.service.auth.as_deref(),
        Some(&crate::InfrastructureAuthConfig::Oidc(
            crate::OidcAuthConfig {
                audience: Some("https://auth.example.com".to_string()),
                authorization_server: Some("https://auth.example.com".to_string()),
                grant: Some(crate::OidcGrantConfig::JwtBearer),
                resource: None,
                scope: None,
            }
        ))
    );
}

#[test]
fn http_cache_providers_resolve_and_keep_credentials_out_of_the_manifest() {
    use super::ResolvedHttpCacheProviderConfig;
    use crate::{HttpCacheProviderConfig, InfrastructureAuthConfig};

    let tmp = TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("struo.star"),
        r#"use_infrastructure(
    cache = {"provider": "depot"},
)

infrastructure(
    name = "depot",
    auth = {
        "kind": "basic",
        "password_env": "DEPOT_CACHE_TOKEN",
        "username_env": "DEPOT_ORG_ID",
    },
    kind = "http_cache",
    read_only = True,
    url = "https://cache.depot.dev",
)
"#,
    )
    .unwrap();
    assert_eq!(
        resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).unwrap(),
        ResolvedCacheProviderConfig::HttpCache(ResolvedHttpCacheProviderConfig {
            provider_name: "depot".to_string(),
            cache: HttpCacheProviderConfig {
                url: "https://cache.depot.dev".to_string(),
                key_prefix: None,
                auth: Some(Box::new(InfrastructureAuthConfig::Basic {
                    username_env: "DEPOT_ORG_ID".to_string(),
                    password_env: "DEPOT_CACHE_TOKEN".to_string(),
                })),
                read_only: true,
            },
        })
    );

    write_declaring(tmp.path(), "", "[cache_provider]\nkind = \"http_cache\"\nurl = \"https://cache.example.com\"\nkey_prefix = \"team/\"\n");
    let ResolvedCacheProviderConfig::HttpCache(direct) =
        resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).unwrap()
    else {
        panic!("expected http cache");
    };
    assert_eq!(direct.provider_name, "http_cache");
    assert_eq!(direct.cache.key_prefix.as_deref(), Some("team/"));

    for invalid in [
        "[cache_provider]\nkind = \"http_cache\"\nurl = \"https://c\"\ntoken = \"literal\"\n",
        "[cache_provider]\nkind = \"http_cache\"\nurl = \"https://c\"\nauth = { kind = \"bearer\", token = \"literal\" }\n",
        "[cache_provider]\nkind = \"http_cache\"\nurl = \"https://c\"\nauth = { kind = \"oidc\", unknown = \"x\" }\n",
        "[cache_provider]\nkind = \"http_cache\"\nurl = \"https://c\"\nauth = { kind = \"bearer\", token_env = \"T\", username_env = \"U\" }\n",
    ] {
        write_declaring(tmp.path(), "", invalid);
        assert!(
            resolve_cache_provider(tmp.path(), &user_config_path(tmp.path()), None).is_err(),
            "{invalid}"
        );
    }

    std::fs::remove_file(tmp.path().join("struo.star")).unwrap();
    let user_config = write_user_config(
        tmp.path(),
        "[infrastructure.cache]\nname = \"ns\"\n\n[infrastructures.ns]\nkind = \"http_cache\"\nurl = \"https://httpcache.ord.namespaceapis.com/main\"\nauth = { kind = \"bearer\", token_env = \"NSC_CACHE_TOKEN\" }\n",
    );
    let ResolvedCacheProviderConfig::HttpCache(user) =
        resolve_cache_provider(tmp.path(), &user_config, None).unwrap()
    else {
        panic!("expected http cache");
    };
    assert_eq!(
        (user.provider_name.as_str(), user.cache.auth.as_deref()),
        (
            "ns",
            Some(&InfrastructureAuthConfig::Bearer {
                token_env: "NSC_CACHE_TOKEN".to_string(),
            })
        )
    );
}
