use super::{package_archive, success, write_file, Command, Registry};

#[test]
fn cargo_cache_uses_local_metadata_and_archives_or_fetches_on_miss() {
    let (archive, checksum) = package_archive(
        "leaf",
        "[package]\nname='leaf'\nversion='1.0.0'\nedition='2021'\n",
        "pub const VALUE: u32 = 42;\n",
    );
    let record =
        serde_json::json!({"name": "leaf", "vers": "1.0.0", "deps": [], "cksum": checksum});

    for case in ["valid", "absent", "corrupt", "wrong-pin"] {
        let root = tempfile::tempdir().unwrap();
        let registry = Registry::new(
            [
                ("/index/le/af/leaf".into(), record.to_string().into_bytes()),
                ("/crates/leaf/1.0.0/download".into(), archive.clone()),
            ]
            .into(),
        );
        let cache = root.path().join("registry");
        let index = cache.join("index/index.crates.io-1949cf8c6b5b557f/.cache/le/af/leaf");
        let crate_file = cache.join("cache/index.crates.io-1949cf8c6b5b557f/leaf-1.0.0.crate");
        if case != "absent" {
            let mut cached = record.clone();
            if case == "corrupt" {
                cached["deps"] = serde_json::json!("invalid dependency list");
            } else if case == "wrong-pin" {
                cached["cksum"] = serde_json::json!("0".repeat(64));
            }
            std::fs::create_dir_all(index.parent().unwrap()).unwrap();
            std::fs::write(
                index,
                format!("\x03\x02\0\0\0etag: fixture\x001.0.0\0{cached}\0"),
            )
            .unwrap();
            std::fs::create_dir_all(crate_file.parent().unwrap()).unwrap();
            std::fs::write(
                &crate_file,
                if case == "valid" {
                    &archive[..]
                } else {
                    b"corrupt"
                },
            )
            .unwrap();
        }
        write_file(
            root.path(),
            "struo.toml",
            &format!(
                r#"
[[target]]
name = "metadata"
kind = "cargo_registry_metadata"
[target.attrs]
url = "{url}/index/le/af/leaf"
cache_root = "{cache}"
cache_pins = {{ "1.0.0" = "{checksum}" }}

[[target]]
name = "archive"
kind = "cargo_source"
[target.attrs]
url = "{url}/crates/leaf/1.0.0/download"
checksum = "{checksum}"
cache_urls = ["file://{crate_file}"]
"#,
                url = registry.url,
                cache = cache.display(),
                crate_file = crate_file.display()
            ),
        );

        for target in ["metadata", "archive"] {
            success(
                &Command::new(env!("CARGO_BIN_EXE_struo"))
                    .current_dir(root.path())
                    .args(["build", target])
                    .env("STRUO_CACHE_PROVIDER", "local")
                    .env("XDG_CACHE_HOME", root.path().join("cache"))
                    .output()
                    .unwrap(),
            );
        }
        let body = std::fs::read_to_string(root.path().join(if case == "valid" {
            ".struo/out/metadata/cached-index"
        } else {
            ".struo/out/metadata/response/body"
        }))
        .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&body).unwrap(),
            record,
            "{case}"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join(".struo/out/archive/source/src/lib.rs"))
                .unwrap(),
            "pub const VALUE: u32 = 42;\n"
        );
        let requests = registry.requests.lock().unwrap();
        assert_eq!(
            requests.len(),
            if case == "valid" { 0 } else { 2 },
            "{case}: {requests:?}"
        );
    }
}
