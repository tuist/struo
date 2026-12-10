use super::*;
use std::path::{Path, PathBuf};

struct Workspace {
    root: tempfile::TempDir,
    home: tempfile::TempDir,
}

impl Workspace {
    fn new(registry: &str, store: Option<&Path>, source: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        write_file(
            root.path(),
            "Cargo.toml",
            "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nfast='1'\n",
        );
        write_file(root.path(), "src/main.rs", source);
        write_file(
            root.path(),
            ".cargo/config.toml",
            &format!(
                "[source.crates-io]\nreplace-with='fixture'\n[source.fixture]\nregistry='sparse+{registry}/index/'\n"
            ),
        );
        let manifest = store.map_or_else(String::new, |store| {
            format!(
                "[infrastructure.cache]\nprovider='shared'\n[infrastructures.shared]\nkind='object_store'\nurl='file://{}'\n",
                store.display()
            )
        });
        write_file(root.path(), "struo.toml", &manifest);
        Self {
            root,
            home: tempfile::tempdir().unwrap(),
        }
    }

    fn build(&self, path: &std::ffi::OsStr, cargo: &Path, shared: bool) -> Output {
        let home = self.home.path();
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .current_dir(self.root.path())
            .args([
                "--format",
                "json",
                "--cpu-limit",
                "2",
                "build",
                "cargo_app_bin_app",
            ])
            .env("PATH", path)
            .env("CARGO", cargo)
            .env("HOME", home)
            .env("CARGO_HOME", home.join("cargo"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN")
            .env_remove("TUIST_CACHE_ENDPOINT");
        if shared {
            command.env_remove("STRUO_CACHE_PROVIDER");
        }
        command.output().unwrap()
    }

    fn assert_result(&self, expected: &str) {
        let output = Command::new(self.root.path().join(".struo/out/cargo_app_bin_app/app"))
            .output()
            .unwrap();
        success(&output);
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), expected);
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn cargo_registry_sources_restore_from_a_conditional_shared_store_without_the_origin() {
    let library = "pub fn value() -> u32 { 42 }\n";
    let (archive, checksum) = package_archive(
        "fast",
        "[package]\nname='fast'\nversion='1.0.0'\nedition='2021'\n",
        library,
    );
    let entry = serde_json::json!({
        "name": "fast", "vers": "1.0.0", "deps": [],
        "cksum": checksum, "features": {}, "yanked": false,
    });
    let registry = Registry::new(BTreeMap::from([
        (
            "/index/fa/st/fast".into(),
            format!("{entry}\n").into_bytes(),
        ),
        ("/crates/fast/1.0.0/download".into(), archive),
    ]));
    let registry_url = registry.url.clone();
    let tools = tempfile::tempdir().unwrap();
    write_file(
        tools.path(),
        "cargo",
        "#!/bin/sh\nprintf invoked >> \"$0.invoked\"\necho 'native Cargo selection forbidden' >&2\nexit 87\n",
    );
    let cargo = tools.path().join("cargo");
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
    let rustc = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .unwrap();
    success(&rustc);
    let sysroot = PathBuf::from(String::from_utf8(rustc.stdout).unwrap().trim());
    let path = std::env::join_paths(
        [tools.path().to_path_buf(), sysroot.join("bin")]
            .into_iter()
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();

    let store = tempfile::tempdir().unwrap();
    let first = Workspace::new(
        &registry_url,
        Some(store.path()),
        "fn main() { println!(\"{}\", fast::value() - 1); }\n",
    );
    success(&first.build(&path, &cargo, true));
    first.assert_result("41");
    assert!(registry
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(|path| path == "/crates/fast/1.0.0/download"));
    let source_paths = std::fs::read_dir(first.root.path().join(".struo/out"))
        .unwrap()
        .map(|entry| entry.unwrap().path().join("source/src/lib.rs"))
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    assert_eq!(source_paths.len(), 1, "{source_paths:?}");
    let source_path = source_paths[0]
        .strip_prefix(first.root.path())
        .unwrap()
        .to_path_buf();
    assert_eq!(std::fs::read_to_string(&source_paths[0]).unwrap(), library);
    // Compile the restored source itself, not just an AC-restored dependency rlib.
    let include_path = format!("../{}", source_path.display());
    let second_source = format!(
        "mod restored {{ include!({include_path:?}); }}\nfn main() {{ assert_eq!(restored::value(), fast::value()); println!(\"{{}}\", restored::value()); }}\n"
    );
    assert!(store.path().join("v2/cas").is_dir());
    assert!(store.path().join("v2/ac").is_dir());
    let first_root = first.root.path().to_path_buf();
    let first_home = first.home.path().to_path_buf();
    drop(first);
    assert!(!first_root.exists());
    assert!(!first_home.exists());
    drop(registry);

    let second = Workspace::new(&registry_url, Some(store.path()), &second_source);
    assert!(!second.root.path().join(".struo").exists());
    assert!(std::fs::read_dir(second.home.path())
        .unwrap()
        .next()
        .is_none());
    success(&second.build(&path, &cargo, true));
    second.assert_result("42");
    assert_eq!(
        std::fs::read_to_string(second.root.path().join(source_path)).unwrap(),
        library
    );
    let control = Workspace::new(&registry_url, None, &second_source);
    let rejected = control.build(&path, &cargo, false);
    assert!(
        !rejected.status.success(),
        "fresh local-only build succeeded without the registry origin: {}",
        String::from_utf8_lossy(&rejected.stdout)
    );
    assert!(
        !control
            .root
            .path()
            .join(".struo/out/cargo_app_bin_app/app")
            .exists(),
        "negative control produced a binary"
    );
    assert!(
        !tools.path().join("cargo.invoked").exists(),
        "native Cargo was invoked"
    );
}
