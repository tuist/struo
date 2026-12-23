#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};

fn invoke(root: &Path, cache: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root)
        .args(args)
        .env("HEX_OFFLINE", "true")
        .env("XDG_CACHE_HOME", cache.join("cache"))
        .env("XDG_STATE_HOME", cache.join("state"))
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .output()
        .unwrap()
}

#[cfg(target_os = "macos")]
fn success(output: Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn fixture(root: &Path) {
    std::fs::create_dir_all(root.join("local/lib")).unwrap();
    std::fs::create_dir_all(root.join("helpers/empty")).unwrap();
    std::fs::write(
        root.join("struo.star"),
        r#"mix_dependencies(
    name = "deps",
    srcs = ["mix.exs", "helpers/**/*"],
    resolver_inputs = ["mix.exs", "mix.lock", "helpers/**/*"],
)
"#,
    )
    .unwrap();
    std::fs::write(root.join("mix.exs"), "defmodule Root.Project do\n use Mix.Project\n def project, do: [app: :root, version: \"1.0.0\", context: File.read!(\"helpers/value.bin\"), deps: [{:local, path: \"local\"}]]\nend\n").unwrap();
    std::fs::write(root.join("helpers/value.bin"), [255, 3]).unwrap();
    std::fs::write(root.join("local/mix.exs"), "defmodule Local.Project do\n use Mix.Project\n def project, do: [app: :local, version: \"1.0.0\"]\nend\n").unwrap();
    std::fs::write(
        root.join("local/lib/value.ex"),
        "defmodule Local.Value do\n def value, do: :local\nend\n",
    )
    .unwrap();
}

#[test]
fn mix_manifest_evaluation_cannot_write_original_sources() {
    for manifest in ["mix.exs", "local/mix.exs"] {
        let root = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        fixture(root.path());
        #[cfg(target_os = "macos")]
        success(invoke(root.path(), cache.path(), &["build", "deps"]));
        std::fs::write(root.path().join("sentinel"), "original").unwrap();
        let path = root.path().join(manifest);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            format!(
                "File.write!({}, \"changed\")\n{text}",
                serde_json::to_string(root.path().join("sentinel").to_str().unwrap()).unwrap()
            ),
        )
        .unwrap();
        let output = invoke(root.path(), cache.path(), &["build", "deps"]);
        assert_eq!(
            std::fs::read_to_string(root.path().join("sentinel")).unwrap(),
            "original",
            "manifest {manifest} wrote to the workspace\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !output.status.success(),
            "write-capable manifest was accepted"
        );
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        #[cfg(target_os = "macos")]
        assert!(
            diagnostic.contains("File.Error")
                && diagnostic.contains("sentinel")
                && diagnostic.contains("not owner"),
            "{diagnostic}"
        );
        #[cfg(not(target_os = "macos"))]
        assert!(
            diagnostic.contains("File.Error") || diagnostic.contains("Landlock"),
            "{diagnostic}"
        );
    }
}

#[test]
#[cfg(target_os = "macos")]
fn mix_lock_publication_rejects_a_file_becoming_a_selected_directory() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    fixture(root.path());
    let config = root.path().join("struo.star");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        config,
        text.replace(
            "\"helpers/**/*\"",
            "\"helpers/**/*\", \"apps/*/config/*.exs\"",
        ),
    )
    .unwrap();
    let manifest = root.path().join("mix.exs");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        manifest,
        text.replace(
            "File.read!(\"helpers/value.bin\")",
            "{File.read!(\"helpers/value.bin\"), Path.wildcard(\"apps/*/config/*.exs\")}",
        ),
    )
    .unwrap();
    std::fs::create_dir_all(root.path().join("apps/foo")).unwrap();
    std::fs::create_dir_all(root.path().join("apps/other/config")).unwrap();
    std::fs::write(
        root.path().join("apps/other/config/dev.exs"),
        "# existing selection\n",
    )
    .unwrap();
    let intermediate = root.path().join("apps/foo/config");
    std::fs::write(&intermediate, "not a directory").unwrap();
    success(invoke(root.path(), cache.path(), &["build", "deps"]));
    std::fs::remove_file(&intermediate).unwrap();
    std::fs::create_dir(&intermediate).unwrap();
    std::fs::write(intermediate.join("dev.exs"), "# newly selected\n").unwrap();
    let output = invoke(
        root.path(),
        cache.path(),
        &[
            "edit",
            "sources",
            "--file",
            ".struo/out/mix-resolved/source-update.json",
            "--outputs",
            ".struo/out/mix-resolved",
            "--check",
        ],
    );
    assert!(
        !output.status.success(),
        "file-to-directory substitution evaded publication guards"
    );
    assert!(!root.path().join("mix.lock").exists());
}

#[test]
#[cfg(target_os = "macos")]
fn mix_multisegment_resolver_globs_ignore_unrelated_nested_symlinks() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    fixture(root.path());
    let config = root.path().join("struo.star");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        config,
        text.replace(
            "\"helpers/**/*\"",
            "\"helpers/**/*\", \"apps/*/config/*.exs\"",
        ),
    )
    .unwrap();
    std::fs::create_dir_all(root.path().join("apps/foo/config")).unwrap();
    std::fs::write(root.path().join("apps/foo/config/dev.exs"), "# selected\n").unwrap();
    std::fs::create_dir_all(root.path().join("apps/foo/vendor")).unwrap();
    std::os::unix::fs::symlink(
        "/missing-toolchain",
        root.path().join("apps/foo/vendor/current"),
    )
    .unwrap();
    success(invoke(root.path(), cache.path(), &["build", "deps"]));
}

#[test]
#[cfg(target_os = "macos")]
fn mix_lock_publication_preserves_glob_classes_containing_separators() {
    for (pattern, directory) in [("[a/b]", "a"), ("[]/]", "]")] {
        let root = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        fixture(root.path());
        let selected = format!("{directory}/config/dev.exs");
        std::fs::create_dir_all(root.path().join(directory).join("config")).unwrap();
        std::fs::write(root.path().join(&selected), "original").unwrap();
        let config = root.path().join("struo.star");
        let text = std::fs::read_to_string(&config).unwrap();
        std::fs::write(
            config,
            text.replace(
                "resolver_inputs = [",
                &format!("resolver_inputs = [\"{pattern}/config/*.exs\", "),
            ),
        )
        .unwrap();
        let manifest = root.path().join("mix.exs");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(
            manifest,
            text.replace(
                "File.read!(\"helpers/value.bin\")",
                &format!("{{File.read!(\"helpers/value.bin\"), File.read!({selected:?})}}"),
            ),
        )
        .unwrap();
        success(invoke(root.path(), cache.path(), &["build", "deps"]));
        let check = [
            "edit",
            "sources",
            "--file",
            ".struo/out/mix-resolved/source-update.json",
            "--outputs",
            ".struo/out/mix-resolved",
            "--check",
        ];
        success(invoke(root.path(), cache.path(), &check));
        let added = root.path().join(directory).join("config/new.exs");
        std::fs::write(&added, "new selection").unwrap();
        assert!(
            !invoke(root.path(), cache.path(), &check).status.success(),
            "new class-selected file evaded directory membership guards"
        );
        std::fs::remove_file(added).unwrap();
        success(invoke(root.path(), cache.path(), &check));
        std::fs::write(root.path().join(selected), "changed").unwrap();
        assert!(
            !invoke(root.path(), cache.path(), &check).status.success(),
            "stale class-selected context was accepted"
        );
        assert!(!root.path().join("mix.lock").exists());
    }
}

#[test]
#[cfg(target_os = "macos")]
fn mix_lock_publication_rejects_permission_only_dependency_changes() {
    use std::os::unix::fs::PermissionsExt;
    for path in ["helpers/value.bin", "helpers"] {
        let root = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        fixture(root.path());
        let manifest = root.path().join("mix.exs");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(
            manifest,
            text.replace(
                "File.read!(\"helpers/value.bin\")",
                &format!("File.stat!({path:?}).mode"),
            ),
        )
        .unwrap();
        success(invoke(root.path(), cache.path(), &["build", "deps"]));
        let helper = root.path().join(path);
        let content = root.path().join("helpers/value.bin");
        let before = std::fs::read(&content).unwrap();
        let mode = std::fs::metadata(&helper).unwrap().permissions().mode();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(mode ^ 0o010)).unwrap();
        assert_eq!(std::fs::read(content).unwrap(), before);
        let output = invoke(
            root.path(),
            cache.path(),
            &[
                "edit",
                "sources",
                "--file",
                ".struo/out/mix-resolved/source-update.json",
                "--outputs",
                ".struo/out/mix-resolved",
                "--check",
            ],
        );
        assert!(
            !output.status.success(),
            "stale permission-dependent proposal was accepted"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("mode changed"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!root.path().join("mix.lock").exists());
    }
}

#[test]
#[cfg(target_os = "macos")]
fn mix_shallow_resolver_globs_ignore_unrelated_nested_symlinks() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    fixture(root.path());
    let config = root.path().join("struo.star");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(config, text.replace("[\"mix.exs\"", "[\"*.exs\"")).unwrap();
    std::fs::create_dir(root.path().join("tools")).unwrap();
    std::os::unix::fs::symlink("/missing-toolchain", root.path().join("tools/current")).unwrap();
    success(invoke(root.path(), cache.path(), &["build", "deps"]));
    std::fs::write(root.path().join("tools/unrelated"), "not selected").unwrap();
    success(invoke(
        root.path(),
        cache.path(),
        &[
            "edit",
            "sources",
            "--file",
            ".struo/out/mix-resolved/source-update.json",
            "--outputs",
            ".struo/out/mix-resolved",
            "--check",
        ],
    ));
}

#[test]
#[cfg(target_os = "macos")]
fn mix_lock_publication_guards_declared_context_and_native_mix_accepts_it() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    fixture(root.path());
    success(invoke(root.path(), cache.path(), &["build", "deps"]));
    assert!(!root.path().join("mix.lock").exists());
    let proposal = ".struo/out/mix-resolved/source-update.json";
    let outputs = ".struo/out/mix-resolved";
    let check = [
        "edit",
        "sources",
        "--file",
        proposal,
        "--outputs",
        outputs,
        "--check",
    ];
    success(invoke(root.path(), cache.path(), &check));
    assert!(!root.path().join("mix.lock").exists(), "check wrote a lock");
    for path in [
        "mix.exs",
        "struo.star",
        "local/mix.exs",
        "helpers/value.bin",
    ] {
        let before = std::fs::read(root.path().join(path)).unwrap();
        let mut changed = before.clone();
        changed.push(b' ');
        std::fs::write(root.path().join(path), changed).unwrap();
        let output = invoke(root.path(), cache.path(), &check);
        assert!(!output.status.success(), "stale {path} was accepted");
        std::fs::write(root.path().join(path), before).unwrap();
    }
    for path in ["helpers/new.bin", "helpers/empty/new.bin", "mix.lock"] {
        std::fs::write(root.path().join(path), "%{}\n").unwrap();
        assert!(
            !invoke(root.path(), cache.path(), &check).status.success(),
            "new {path} was accepted"
        );
        std::fs::remove_file(root.path().join(path)).unwrap();
    }
    success(invoke(root.path(), cache.path(), &check));
    success(invoke(
        root.path(),
        cache.path(),
        &["edit", "sources", "--file", proposal, "--outputs", outputs],
    ));
    let lock = std::fs::read(root.path().join("mix.lock")).unwrap();
    success(
        Command::new("mix")
            .current_dir(root.path())
            .args(["deps.get", "--check-locked"])
            .env("HEX_OFFLINE", "true")
            .output()
            .unwrap(),
    );
    assert_eq!(std::fs::read(root.path().join("mix.lock")).unwrap(), lock);
}
