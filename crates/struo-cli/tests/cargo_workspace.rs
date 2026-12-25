use std::process::{Command, Output};

fn workspace() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for (path, contents) in [
        (
            "Cargo.toml",
            r#"[package]
name = "derive_demo"
version = "0.1.0"
edition = "2021"
[lib]
proc-macro = true
[dependencies]
helper = { path = "helper" }
shared = { path = "shared" }
[workspace]
members = ["helper", "shared", "leaf"]
resolver = "2"
"#,
        ),
        (
            "src/lib.rs",
            r"use proc_macro::TokenStream;
#[proc_macro]
pub fn identity(input: TokenStream) -> TokenStream { input }
#[test]
fn dependency_values() { assert_eq!(helper::value() + shared::value(), 42); }
",
        ),
        (
            "helper/Cargo.toml",
            "[package]\nname = \"helper\"\nversion = \"0.1.0\"\n[dependencies]\nshared = { path = \"../shared\" }\n",
        ),
        ("helper/src/lib.rs", "pub fn value() -> u8 { shared::value() }\n"),
        (
            "shared/Cargo.toml",
            "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n[features]\ndefault = [\"extra\"]\nextra = []\n[dependencies]\nleaf = { path = \"../leaf\" }\n",
        ),
        ("shared/src/lib.rs", "pub fn value() -> u8 { 21 }\n"),
        (
            "leaf/Cargo.toml",
            "[package]\nname = \"leaf\"\nversion = \"0.1.0\"\n",
        ),
        ("leaf/src/lib.rs", ""),
    ] {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    root
}

/// Caches for this run only. Keys do not depend on the checkout path, so a
/// shared cache would serve a result an earlier run stored for the same edit.
static CACHES: std::sync::LazyLock<tempfile::TempDir> =
    std::sync::LazyLock::new(|| tempfile::tempdir().unwrap());

fn struo(root: &std::path::Path, color: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root)
        .args(["--format", "json", "--cpu-limit", "1"])
        .args(args)
        .env("CARGO_TERM_COLOR", color)
        .env(
            "XDG_CACHE_HOME",
            CACHES.path().join(root.file_name().unwrap()),
        )
        .env("CARGO", env!("CARGO"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap()
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn cargo_discovery_ignores_native_projects_under_root_tests() {
    for tool in ["cmake", "ctest", "ninja"] {
        if !Command::new(tool)
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success())
        {
            return;
        }
    }
    let root = tempfile::tempdir().unwrap();
    write_files(root.path(), &[
        ("Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\n"),
        ("src/lib.rs", ""),
        ("tests/fixtures/cmake/CMakeLists.txt", "\x1b[0m not a project"),
        ("tests-extra/cmake/CMakeLists.txt", "cmake_minimum_required(VERSION 3.20)\nproject(Tool C)\nadd_library(native_tool STATIC tool.c)\n"),
        ("tests-extra/cmake/tool.c", "int tool(void) { return 1; }"),
        ("struo.star", "workspace(projects = ['.', 'tests-extra/*'])\n"),
    ]);
    let output = struo(root.path(), "never", &["query", "targets"]);
    success(&output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("cargo_app"), "{stdout}");
    assert!(stdout.contains("tests-extra/cmake/native_tool"), "{stdout}");
}

#[test]
fn cargo_feature_resolution_is_independent_of_terminal_color() {
    let root = workspace();
    let mut features = Vec::new();
    for color in ["always", "never"] {
        let output = struo(root.path(), color, &["query", "target", "cargo_shared"]);
        success(&output);
        let target: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        features.push(target["attrs"]["features"].clone());
    }
    assert_eq!(features[0], serde_json::json!(["default", "extra"]));
    assert_eq!(features[0], features[1]);
}

#[test]
#[cfg(unix)]
fn cargo_workspace_resolves_without_invoking_native_cargo_or_writing_a_lock() {
    use std::os::unix::fs::PermissionsExt;

    let root = workspace();
    let tools = tempfile::tempdir().unwrap();
    let cargo = tools.path().join("cargo");
    std::fs::write(
        &cargo,
        "#!/bin/sh\nprintf 'native Cargo selection forbidden\\n' >&2\nexit 87\n",
    )
    .unwrap();
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        tools.path().display(),
        std::env::var("PATH").unwrap()
    );
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root.path())
        .args(["--format", "json", "query", "target", "cargo_shared"])
        .env("PATH", path)
        .env("CARGO", &cargo)
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap();
    success(&output);
    let target: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        target["attrs"]["features"],
        serde_json::json!(["default", "extra"])
    );
    assert!(!root.path().join("Cargo.lock").exists());
}

#[test]
fn cargo_proc_macro_unit_tests_can_import_the_compiler_builtin() {
    let root = workspace();
    let output = struo(
        root.path(),
        "never",
        &["test", "cargo_derive_demo_unit_tests"],
    );
    success(&output);
    let output = struo(
        root.path(),
        "never",
        &["query", "test-results", "cargo_derive_demo_unit_tests"],
    );
    success(&output);
    let results: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(results["summary"]["passed"], 1);

    let source = root.path().join("src/lib.rs");
    let original = std::fs::read_to_string(&source).unwrap();
    std::fs::write(
        source,
        format!("{original}\n#[test]\nfn changed_test_fails() {{ panic!(\"invalidation control\"); }}\n"),
    )
    .unwrap();
    let output = struo(
        root.path(),
        "never",
        &["test", "cargo_derive_demo_unit_tests"],
    );
    assert!(!output.status.success());
    let output = struo(
        root.path(),
        "never",
        &["query", "test-results", "cargo_derive_demo_unit_tests"],
    );
    success(&output);
    let results: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(results["summary"]["passed"], 1);
    assert_eq!(results["summary"]["failed"], 1);
}

#[test]
fn cargo_workspace_can_explicitly_run_host_dependent_tests_without_caching() {
    let root = workspace();
    std::fs::write(
        root.path().join("struo.star"),
        r#"cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml"],
    test_cacheable = False,
    test_env = {"STRUO_TEST_VALUE": "declared"},
    test_env_inherit = ["CARGO"],
)
"#,
    )
    .unwrap();
    let source = root.path().join("src/lib.rs");
    let original = std::fs::read_to_string(&source).unwrap();
    std::fs::write(
        source,
        format!(
            r#"{original}
#[test]
fn host_dependent_test() {{
    assert_eq!(std::env::var("STRUO_TEST_VALUE").unwrap(), "declared");
    let cargo = std::env::var_os("CARGO").unwrap();
    assert!(std::process::Command::new(cargo).arg("--version").status().unwrap().success());
}}
"#
        ),
    )
    .unwrap();
    for _ in 0..2 {
        let output = struo(
            root.path(),
            "never",
            &["test", "cargo_derive_demo_unit_tests"],
        );
        success(&output);
        assert!(String::from_utf8_lossy(&output.stdout).contains("\"cache\":\"bypass\""));
    }
    let output = struo(
        root.path(),
        "never",
        &["query", "test-results", "cargo_derive_demo_unit_tests"],
    );
    success(&output);
    let results: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(results["summary"]["passed"], 2);
}

fn write_files(root: &std::path::Path, files: &[(&str, &str)]) {
    for (path, contents) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
}

#[test]
fn cargo_local_independent_workspace_inheritance_invalidates_builds_and_tests() {
    for package in ["", "app/"] {
        let root = tempfile::tempdir().unwrap();
        let dep_path = if package.is_empty() { "dep" } else { "../dep" };
        let target = format!("{package}cargo_app_bin_app");
        let dependency = "[package]\nname='dep'\nversion.workspace=true\nedition.workspace=true\n[dependencies]\nhelper.workspace=true\n[workspace]\n[workspace.package]\nversion='2.0.0'\nedition='2021'\n[workspace.dependencies]\nhelper={path='helper',version='3'}\n";
        write_files(root.path(), &[
            (&format!("{package}Cargo.toml"), &format!("[package]\nname='app'\nversion='1.0.0'\nedition='2018'\n[dependencies]\ndep={{path='{dep_path}',version='2'}}\n[workspace]\nexclude=['{dep_path}']\n[workspace.package]\nversion='9.0.0'\nedition='2018'\n")),
            (&format!("{package}src/main.rs"), "fn main() { println!(\"{}:{}\", dep::version(), dep::value()); }"),
            ("dep/Cargo.toml", dependency),
            ("dep/src/lib.rs", "pub fn version() -> &'static str { env!(\"CARGO_PKG_VERSION\") } pub fn value() -> u8 { helper::value() }"),
            ("dep/helper/Cargo.toml", "[package]\nname='helper'\nversion='3.0.0'\nedition='2021'\n"),
            ("dep/helper/src/lib.rs", "pub fn value() -> u8 { 42 }"),
        ]);
        if !package.is_empty() {
            write_files(
                root.path(),
                &[
                    (
                        "struo.star",
                        "directory('app', lambda: cargo_workspace(name = 'cargo', srcs = ['Cargo.toml']))\n",
                    ),
                ],
            );
        }
        for version in ["2.0.0", "2.1.0"] {
            write_files(
                root.path(),
                &[("dep/Cargo.toml", &dependency.replace("2.0.0", version))],
            );
            success(&struo(root.path(), "never", &["build", &target]));
            let output = Command::new(root.path().join(format!(".struo/out/{target}/app")))
                .output()
                .unwrap();
            success(&output);
            assert_eq!(
                String::from_utf8(output.stdout).unwrap().trim(),
                format!("{version}:42")
            );
            assert!(!root.path().join("Cargo.lock").exists());
        }
        let affected = struo(
            root.path(),
            "never",
            &[
                "query",
                "affected-tests",
                "--changed-path",
                "dep/Cargo.toml",
            ],
        );
        success(&affected);
        let tests: serde_json::Value = serde_json::from_slice(&affected.stdout).unwrap();
        assert!(
            tests
                .as_array()
                .unwrap()
                .iter()
                .any(|test| test["id"] == format!("{target}_unit_tests")),
            "{package}: {tests}"
        );
    }
}

#[test]
fn cargo_local_custom_library_names_compile_and_replay() {
    let root = tempfile::tempdir().unwrap();
    write_files(root.path(), &[
        ("Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\nautolib=false\n[[bin]]\nname='renamed'\npath='./src/main.rs'\n[dependencies]\nhelper-pkg={path='dep'}\nother_alias={package='other',path='other'}\n"),
        ("src/lib.rs", "compile_error!(\"autolib=false must suppress this library\");"),
        ("src/main.rs", "fn main() { println!(\"{}\", helper_library::value() + other_alias::value()); }"),
        ("dep/Cargo.toml", "[package]\nname='helper-pkg'\nversion='1.0.0'\n[lib]\nname='helper_library'\n"),
        ("dep/src/lib.rs", "pub fn value() -> u32 { 17 }"),
        ("other/Cargo.toml", "[package]\nname='other'\nversion='1.0.0'\n[lib]\nname='other_library'\n"),
        ("other/src/lib.rs", "pub fn value() -> u32 { 25 }"),
    ]);
    for attempt in 0..2 {
        let output = struo(root.path(), "never", &["build", "cargo_app_bin_renamed"]);
        success(&output);
        if attempt == 1 {
            assert_eq!(cache_state(&output, "cargo_app_bin_renamed"), "hit");
        }
        let binary = Command::new(root.path().join(".struo/out/cargo_app_bin_renamed/renamed"))
            .output()
            .unwrap();
        success(&binary);
        assert_eq!(String::from_utf8(binary.stdout).unwrap().trim(), "42");
        assert!(!root.path().join("Cargo.lock").exists());
    }
}

#[test]
fn cargo_local_workspace_host_features_compile_and_replay() {
    let root = tempfile::tempdir().unwrap();
    write_files(root.path(), &[
        ("Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[workspace]\nmembers=['helper','leaf']\nresolver='2'\n[dependencies]\nhelper={path='helper',features=['target-api']}\n[build-dependencies]\nhelper={path='helper',features=['host-api']}\n"),
        ("src/main.rs", "fn main() { println!(\"{}\", helper::target_api()); }\n"),
        ("build.rs", "fn main() { helper::host_api(); }\n"),
        ("helper/Cargo.toml", "[package]\nname='helper'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nleaf={path='../leaf'}\n[features]\ntarget-api=['leaf/target-api']\nhost-api=['leaf/host-api']\n"),
        ("helper/src/lib.rs", "#[cfg(all(feature=\"host-api\",feature=\"target-api\"))] compile_error!(\"merged helper features\");\n#[cfg(feature=\"target-api\")] pub fn target_api() -> u32 { leaf::target_api() }\n#[cfg(feature=\"host-api\")] pub fn host_api() { leaf::host_api(); }\n"),
        ("leaf/Cargo.toml", "[package]\nname='leaf'\nversion='1.0.0'\nedition='2021'\n[features]\ntarget-api=[]\nhost-api=[]\n"),
        ("leaf/src/lib.rs", "#[cfg(all(feature=\"host-api\",feature=\"target-api\"))] compile_error!(\"merged leaf features\");\n#[cfg(feature=\"target-api\")] pub fn target_api() -> u32 { 42 }\n#[cfg(feature=\"host-api\")] pub fn host_api() {}\n"),
    ]);
    for attempt in 0..2 {
        let output = struo(root.path(), "never", &["build", "cargo_app_bin_app"]);
        success(&output);
        if attempt == 1 {
            assert_eq!(cache_state(&output, "cargo_app_bin_app"), "hit");
        }
        let output = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
            .output()
            .unwrap();
        success(&output);
        assert_eq!(output.stdout, b"42\n");
        assert!(!root.path().join("Cargo.lock").exists());
        std::fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
    }
}

#[test]
fn cargo_host_dependencies_share_types_across_workspace_boundaries() {
    let root = tempfile::tempdir().unwrap();
    write_files(root.path(), &[
        ("Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[workspace]\nmembers=['helper','shared']\nexclude=['bridge']\nresolver='2'\n[build-dependencies]\nhelper={path='helper'}\nbridge={path='bridge'}\n"),
        ("src/main.rs", "fn main() { println!(\"42\"); }\n"),
        ("build.rs", "fn main() { let _: bridge::Token = helper::token(); }\n"),
        ("helper/Cargo.toml", "[package]\nname='helper'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nshared={path='../shared'}\n"),
        ("helper/src/lib.rs", "pub fn token() -> shared::Token { shared::Token }\n"),
        ("bridge/Cargo.toml", "[package]\nname='bridge'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nshared={path='../shared'}\n"),
        ("bridge/src/lib.rs", "pub use shared::Token;\n"),
        ("shared/Cargo.toml", "[package]\nname='shared'\nversion='1.0.0'\nedition='2021'\n"),
        ("shared/src/lib.rs", "pub struct Token;\n"),
    ]);
    success(&struo(
        root.path(),
        "never",
        &["build", "cargo_app_bin_app"],
    ));
    let output = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(output.stdout, b"42\n");
    write_files(root.path(), &[
        ("Cargo.toml", "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[workspace]\nmembers=['helper','shared']\nexclude=['bridge']\nresolver='2'\n[dependencies]\nshared={path='shared',features=['target-api']}\n[build-dependencies]\nhelper={path='helper',features=['host-api']}\nbridge={path='bridge'}\n"),
        ("src/main.rs", "fn main() { println!(\"{}\", shared::target_api()); }\n"),
        ("build.rs", "fn main() { let _: bridge::Token = helper::token(); helper::host_api(); bridge::host_api(); }\n"),
        ("helper/Cargo.toml", "[package]\nname='helper'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nshared={path='../shared'}\n[features]\nhost-api=['shared/host-api']\n"),
        ("helper/src/lib.rs", "pub fn token() -> shared::Token { shared::Token }\n#[cfg(feature=\"host-api\")] pub fn host_api() { shared::host_api(); }\n"),
        ("bridge/src/lib.rs", "pub use shared::Token;\npub fn host_api() { shared::host_api(); }\n"),
        ("shared/Cargo.toml", "[package]\nname='shared'\nversion='1.0.0'\nedition='2021'\n[features]\ntarget-api=[]\nhost-api=[]\n"),
        ("shared/src/lib.rs", "pub struct Token;\n#[cfg(all(feature=\"target-api\",feature=\"host-api\"))] compile_error!(\"merged shared features\");\n#[cfg(feature=\"host-api\")] pub fn host_api() {}\n#[cfg(feature=\"target-api\")] pub fn target_api() -> u32 { 42 }\n"),
    ]);
    success(&struo(
        root.path(),
        "never",
        &["build", "cargo_app_bin_app"],
    ));
    let output = Command::new(root.path().join(".struo/out/cargo_app_bin_app/app"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(output.stdout, b"42\n");
}

fn cache_state(output: &Output, target: &str) -> String {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|record| record["target"] == target)
        .and_then(|record| record["cache"].as_str().map(str::to_string))
        .unwrap_or_else(|| {
            panic!(
                "no record for {target}: {}",
                String::from_utf8_lossy(&output.stdout)
            )
        })
}

#[test]
fn root_package_rebuilds_for_what_it_reads_not_for_its_whole_tree() {
    let root = tempfile::tempdir().unwrap();
    write_files(
        root.path(),
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            (".git/HEAD", "ref: refs/heads/main\n"),
            // A crate that no manifest refers to, such as a test fixture.
            ("fixtures/sample/Cargo.toml", "[package]\nname = \"sample\"\n"),
            ("fixtures/sample/value.txt", "one\n"),
            ("dev/example.toml", "port = 1\n"),
            ("docs/guide.md", "# Guide\n"),
            (
                "build.rs",
                r#"use std::path::Path;
fn main() {
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("value.rs");
    let value = std::fs::read_to_string("fixtures/sample/value.txt").unwrap();
    let head = std::fs::read_to_string(".git/HEAD").unwrap();
    std::fs::write(&out, format!("pub const VALUE: &str = {:?};", format!("{} {}", value.trim(), head.trim()))).unwrap();
    println!("cargo:rerun-if-changed=fixtures/sample/value.txt");
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed={}", out.display());
}
"#,
            ),
            (
                "src/main.rs",
                "include!(concat!(env!(\"OUT_DIR\"), \"/value.rs\"));\nfn main() { println!(\"{VALUE} {}\", include_str!(\"../dev/example.toml\").trim()); }\n",
            ),
        ],
    );
    let build = || {
        let output = struo(root.path(), "never", &["build", "cargo_app_bin_app"]);
        success(&output);
        let binary = root.path().join(".struo/out/cargo_app_bin_app/app");
        let printed = String::from_utf8(Command::new(binary).output().unwrap().stdout).unwrap();
        (cache_state(&output, "cargo_app_bin_app"), printed)
    };
    assert_eq!(build().1, "one ref: refs/heads/main port = 1\n");

    // A file in the package that neither the compiler nor the build script
    // read leaves every cached result in place.
    std::fs::write(root.path().join("docs/guide.md"), "# Guide\n\nMore.\n").unwrap();
    std::fs::write(root.path().join("docs/new.md"), "new\n").unwrap();
    assert_eq!(
        build(),
        (
            "hit".to_string(),
            "one ref: refs/heads/main port = 1\n".to_string()
        )
    );

    // A file the compiler embeds rebuilds the crate.
    std::fs::write(root.path().join("dev/example.toml"), "port = 2\n").unwrap();
    assert_eq!(
        build(),
        (
            "miss".to_string(),
            "one ref: refs/heads/main port = 2\n".to_string()
        )
    );
    // Files the build script names rerun it, including `.git/HEAD`, which is
    // not a package input. Its own `OUT_DIR` needs no declaration.
    std::fs::write(root.path().join("fixtures/sample/value.txt"), "two\n").unwrap();
    assert_eq!(build().1, "two ref: refs/heads/main port = 2\n");
    std::fs::write(root.path().join(".git/HEAD"), "ref: refs/heads/next\n").unwrap();
    assert_eq!(build().1, "two ref: refs/heads/next port = 2\n");

    // Reverting an edit reuses the build from before it.
    std::fs::write(root.path().join("dev/example.toml"), "port = 3\n").unwrap();
    assert_eq!(build().0, "miss");
    std::fs::write(root.path().join("dev/example.toml"), "port = 2\n").unwrap();
    assert_eq!(
        build(),
        (
            "hit".to_string(),
            "two ref: refs/heads/next port = 2\n".to_string()
        )
    );
}

#[test]
fn reused_build_stays_recent_and_settled_graph_sees_new_binaries() {
    let root = tempfile::tempdir().unwrap();
    write_files(
        root.path(),
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("port.txt", "1\n"),
            (
                "src/main.rs",
                "fn main() { println!(\"port {}\", include_str!(\"../port.txt\").trim()); }\n",
            ),
        ],
    );
    let build = |port: u32| {
        std::fs::write(root.path().join("port.txt"), format!("{port}\n")).unwrap();
        let output = struo(root.path(), "never", &["build", "cargo_app_bin_app"]);
        success(&output);
        let binary = root.path().join(".struo/out/cargo_app_bin_app/app");
        let printed = Command::new(binary).output().unwrap().stdout;
        assert_eq!(printed, format!("port {port}\n").into_bytes());
        cache_state(&output, "cargo_app_bin_app")
    };
    build(1);
    assert_eq!(build(2), "miss");
    assert_eq!(build(1), "hit");
    // Reusing the first build made it recent again, so it outlives as many
    // later edits as a build that had just run would.
    for port in 3..=9 {
        assert_eq!(build(port), "miss");
    }
    assert_eq!(build(1), "hit");

    // A binary added after the graph settled is found, and is gone again once
    // its source is removed.
    write_files(
        root.path(),
        &[("src/bin/extra.rs", "fn main() { println!(\"extra\"); }\n")],
    );
    success(&struo(
        root.path(),
        "never",
        &["build", "cargo_app_bin_extra"],
    ));
    let extra = root.path().join(".struo/out/cargo_app_bin_extra/extra");
    assert_eq!(Command::new(extra).output().unwrap().stdout, b"extra\n");
    assert_eq!(build(1), "hit");
    std::fs::remove_file(root.path().join("src/bin/extra.rs")).unwrap();
    assert!(
        !struo(root.path(), "never", &["build", "cargo_app_bin_extra"])
            .status
            .success()
    );
    assert_eq!(build(1), "hit");
}

#[cfg(unix)]
#[test]
fn build_script_tools_run_the_binary_a_mise_shim_selects() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let root = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let real = tools.path().join("installs/protoc");
    let manager = tools.path().join("bin/mise");
    write_files(
        tools.path(),
        &[
            ("installs/protoc", "#!/bin/sh\necho real protoc\n"),
            (
                "bin/mise",
                &format!(
                    "#!/bin/sh\n[ \"$1\" = which ] && [ \"$2\" = protoc ] && echo {} && exit 0\nexit 1\n",
                    real.display()
                ),
            ),
        ],
    );
    for script in [&real, &manager] {
        std::fs::set_permissions(script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::create_dir(tools.path().join("shims")).unwrap();
    symlink(&manager, tools.path().join("shims/protoc")).unwrap();
    write_files(
        root.path(),
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            (
                "build.rs",
                r#"fn main() {
    let output = std::process::Command::new("protoc").output().unwrap();
    assert!(output.status.success(), "protoc failed");
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("tool.rs");
    let text = String::from_utf8(output.stdout).unwrap();
    std::fs::write(out, format!("const TOOL: &str = {:?};", text.trim())).unwrap();
}
"#,
            ),
            (
                "src/main.rs",
                "include!(concat!(env!(\"OUT_DIR\"), \"/tool.rs\"));\nfn main() { println!(\"{TOOL}\"); }\n",
            ),
        ],
    );
    let path = format!(
        "{}:{}",
        tools.path().join("shims").display(),
        std::env::var("PATH").unwrap()
    );
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root.path())
        .args([
            "--format",
            "json",
            "--cpu-limit",
            "1",
            "build",
            "cargo_app_bin_app",
        ])
        .env("PATH", path)
        .env("CARGO", env!("CARGO"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap();
    success(&output);
    let binary = root.path().join(".struo/out/cargo_app_bin_app/app");
    let printed = Command::new(binary).output().unwrap().stdout;
    assert_eq!(String::from_utf8(printed).unwrap(), "real protoc\n");
}

#[test]
fn member_build_script_reruns_for_files_it_reports_outside_its_package() {
    let root = tempfile::tempdir().unwrap();
    write_files(
        root.path(),
        &[
            ("Cargo.toml", "[workspace]\nresolver = \"2\"\nmembers = [\"crates/gen\"]\n"),
            ("proto/value.txt", "one\n"),
            (
                "crates/gen/Cargo.toml",
                "[package]\nname = \"gen\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            (
                "crates/gen/build.rs",
                r#"use std::path::PathBuf;
fn main() {
    // Built from pieces, so only the script's own report names it.
    let proto = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join(["..", "..", "proto"].join("/"));
    println!("cargo:rerun-if-changed={}", proto.display());
    let input = proto.join("value.txt");
    println!("cargo:rustc-env=GEN_JOBS={}", std::env::var("NUM_JOBS").unwrap());
    let value = std::fs::read_to_string(&input).unwrap();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("value.rs");
    std::fs::write(out, format!("pub const VALUE: &str = {:?};", value.trim())).unwrap();
}
"#,
            ),
            (
                "crates/gen/src/lib.rs",
                "include!(concat!(env!(\"OUT_DIR\"), \"/value.rs\"));\npub const JOBS: &str = env!(\"GEN_JOBS\");\n",
            ),
            (
                "crates/gen/src/main.rs",
                "fn main() { println!(\"{} {}\", gen::VALUE, gen::JOBS); }\n",
            ),
        ],
    );
    let printed = || {
        let output = struo(root.path(), "never", &["build", "cargo_gen_bin_gen"]);
        success(&output);
        let binary = root.path().join(".struo/out/cargo_gen_bin_gen/gen");
        String::from_utf8(Command::new(binary).output().unwrap().stdout).unwrap()
    };

    // The script reports its outside input with `rerun-if-changed`, so it
    // needs no `build_script_data` entry.
    // A script that does not build native code with `cc`, `cmake`, or
    // `autotools` runs with one job.
    assert_eq!(printed(), "one 1\n");
    std::fs::write(root.path().join("proto/value.txt"), "two\n").unwrap();
    assert_eq!(printed(), "two 1\n");
    assert_eq!(
        std::fs::read_to_string(root.path().join(".struo/.gitignore")).unwrap(),
        "*\n"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn worktrees_share_builds_and_keep_the_commit_a_build_script_reads() {
    let home = tempfile::tempdir().unwrap();
    let main = home.path().canonicalize().unwrap().join("main");
    write_files(
        &main,
        &[
            ("Cargo.toml", "[workspace]\nresolver = \"2\"\nmembers = [\"version\", \"app\"]\n"),
            (".gitignore", ".struo\n"),
            ("version/Cargo.toml", "[package]\nname = \"version\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
            (
                "version/build.rs",
                r#"fn git(arguments: &[&str]) -> String {
    let output = std::process::Command::new("git").args(arguments).output().unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}
fn main() {
    println!("cargo:rustc-env=COMMIT={}", git(&["rev-parse", "HEAD"]));
    for name in ["HEAD".to_string(), git(&["rev-parse", "--symbolic-full-name", "HEAD"])] {
        println!("cargo:rerun-if-changed={}", git(&["rev-parse", "--path-format=absolute", "--git-path", &name]));
    }
}
"#,
            ),
            ("version/src/lib.rs", "pub const COMMIT: &str = env!(\"COMMIT\");\n"),
            ("app/Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nversion = { path = \"../version\" }\n"),
            ("app/src/main.rs", "fn main() { println!(\"{}\", version::COMMIT); }\n"),
        ],
    );
    let git = |checkout: &std::path::Path, arguments: &[&str]| {
        let output = Command::new("git")
            .current_dir(checkout)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(arguments)
            .output()
            .unwrap();
        success(&output);
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    };
    let build = |checkout: &std::path::Path| {
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(checkout)
            .args(["--format", "json", "build", "cargo_app_bin_app"])
            .env("CARGO", env!("CARGO"))
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "1")
            .output()
            .unwrap();
        success(&output);
        let binary = checkout.join(".struo/out/cargo_app_bin_app/app");
        let printed = String::from_utf8(Command::new(binary).output().unwrap().stdout).unwrap();
        (
            cache_state(&output, "cargo_app_bin_app"),
            printed.trim().to_string(),
        )
    };
    let head = |checkout: &std::path::Path| git(checkout, &["rev-parse", "HEAD"]);
    let commit = |checkout: &std::path::Path, message: &str| {
        git(checkout, &["commit", "-q", "--allow-empty", "-m", message]);
    };
    git(&main, &["init", "-q", "-b", "main"]);
    git(&main, &["add", "."]);
    commit(&main, "first");
    assert_eq!(build(&main).1, head(&main));

    // The same commit in a worktree reruns the build script, whose answer is
    // the same, so nothing that depends on it compiles again.
    let same = home.path().canonicalize().unwrap().join("same");
    git(
        &main,
        &["worktree", "add", "-q", "--detach", same.to_str().unwrap()],
    );
    assert_eq!(build(&same), ("hit".to_string(), head(&main)));

    let other = home.path().canonicalize().unwrap().join("other");
    git(
        &main,
        &["worktree", "add", "-q", "--detach", other.to_str().unwrap()],
    );
    commit(&other, "second");
    assert_eq!(build(&other).1, head(&other));

    // A commit changes no file outside Git's own directory, and creates the
    // file of a packed branch.
    git(&main, &["pack-refs", "--all"]);
    assert_eq!(build(&main).1, head(&main));
    for (checkout, message) in [(&same, "third"), (&main, "fourth")] {
        commit(checkout, message);
        assert_eq!(build(checkout).1, head(checkout));
    }
}

#[test]
fn a_build_script_reruns_for_a_file_it_reports_outside_the_workspace() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let input = outside.path().join("value.txt");
    std::fs::write(&input, "one\n").unwrap();
    let build = format!(
        "fn main() {{\n    let input = {input:?};\n    println!(\"cargo:rerun-if-changed={{input}}\");\n    let value = std::fs::read_to_string(input).unwrap_or(\"gone\".into());\n    println!(\"cargo:rustc-env=VALUE={{}}\", value.trim());\n}}\n"
    );
    write_files(
        root.path(),
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("build.rs", &build),
            (
                "src/main.rs",
                "fn main() { println!(\"{}\", env!(\"VALUE\")); }\n",
            ),
        ],
    );
    let printed = || {
        success(&struo(
            root.path(),
            "never",
            &["build", "cargo_app_bin_app"],
        ));
        let binary = root.path().join(".struo/out/cargo_app_bin_app/app");
        String::from_utf8(Command::new(binary).output().unwrap().stdout).unwrap()
    };

    assert_eq!(printed(), "one\n");
    std::fs::write(&input, "two\n").unwrap();
    assert_eq!(printed(), "two\n");
    std::fs::remove_file(&input).unwrap();
    assert_eq!(printed(), "gone\n");
    std::fs::write(&input, "one\n").unwrap();
    assert_eq!(printed(), "one\n");
}

#[test]
fn cargo_dev_profile_settings_reach_the_compiler_and_build_script() {
    let root = tempfile::tempdir().unwrap();
    // What a build script sees, in the form Cargo produces: `OPT_LEVEL`,
    // `DEBUG`, `CARGO_CFG_DEBUG_ASSERTIONS`, and `CARGO_ENCODED_RUSTFLAGS`,
    // which carries RUSTFLAGS only, never profile settings.
    let build = r#"fn main() {
    let var = |key: &str| std::env::var(key).unwrap_or_else(|_| "unset".to_string());
    println!("cargo:rustc-env=PROFILE_ENV={} {} {} [{}]", var("OPT_LEVEL"), var("DEBUG"), var("CARGO_CFG_DEBUG_ASSERTIONS"), var("CARGO_ENCODED_RUSTFLAGS"));
}
"#;
    let library = "pub const ENV: &str = env!(\"PROFILE_ENV\");\npub const ASSERTIONS: bool = cfg!(debug_assertions);\n";
    write_files(
        root.path(),
        &[
            (
                "Cargo.toml",
                "[workspace]\nresolver = \"2\"\nmembers = [\"hot\", \"cold\"]\n\n[profile.dev.package.hot]\nopt-level = 3\n\n[profile.dev.package.cold]\ndebug = false\ndebug-assertions = false\n",
            ),
            (
                "hot/Cargo.toml",
                "[package]\nname = \"hot\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("hot/build.rs", build),
            ("hot/src/lib.rs", library),
            (
                "hot/tests/profile.rs",
                "#[test]\nfn optimized_package_keeps_debug_assertions() {\n    assert_eq!(hot::ENV, \"3 true  []\");\n    assert!(hot::ASSERTIONS);\n}\n",
            ),
            (
                "cold/Cargo.toml",
                "[package]\nname = \"cold\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("cold/build.rs", build),
            ("cold/src/lib.rs", library),
            (
                "cold/tests/profile.rs",
                "#[test]\nfn disabled_debug_settings_reach_the_build_script() {\n    assert_eq!(cold::ENV, \"0 false unset []\");\n    assert!(!cold::ASSERTIONS);\n}\n",
            ),
        ],
    );
    for target in ["cargo_hot_test_profile", "cargo_cold_test_profile"] {
        success(&struo(root.path(), "never", &["test", target]));
    }
}

#[test]
fn root_package_ignores_cargo_output_and_member_sources() {
    let root = workspace();
    success(&struo(
        root.path(),
        "never",
        &["build", "cargo_derive_demo"],
    ));
    // What `cargo build` and Git leave in the tree is not a root input.
    write_files(
        root.path(),
        &[
            ("target/debug/build-output", "x"),
            (".git/HEAD", "ref: refs/heads/main\n"),
        ],
    );
    let output = struo(root.path(), "never", &["build", "cargo_derive_demo"]);
    success(&output);
    assert_eq!(cache_state(&output, "cargo_derive_demo"), "hit");

    let output = struo(
        root.path(),
        "never",
        &["query", "affected-tests", "--changed-path", "src/lib.rs"],
    );
    success(&output);
    let selected: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let ids = selected
        .as_array()
        .unwrap()
        .iter()
        .map(|test| test["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        [
            "cargo_derive_demo_unit_tests",
            "cargo_derive_demo_doc_tests"
        ]
    );

    // Control: a root source change still rebuilds the root crate.
    let source = root.path().join("src/lib.rs");
    let original = std::fs::read_to_string(&source).unwrap();
    std::fs::write(&source, format!("{original}\nfn added() {{}}\n")).unwrap();
    let output = struo(root.path(), "never", &["build", "cargo_derive_demo"]);
    success(&output);
    assert_eq!(cache_state(&output, "cargo_derive_demo"), "miss");
}

#[test]
fn cached_tests_do_not_read_cargo_output() {
    let root = tempfile::tempdir().unwrap();
    write_files(
        root.path(),
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", "#[test]\nfn passes() {}\n"),
            ("fixtures/value.txt", "one\n"),
            ("target/debug/deps/output", "one\n"),
        ],
    );
    let test = || {
        let output = struo(root.path(), "never", &["test", "cargo_app_unit_tests"]);
        success(&output);
        let manifest = std::fs::read_to_string(
            root.path()
                .join(".struo/test-manifests/cargo_app_unit_tests/manifest.json"),
        )
        .unwrap();
        let manifest: serde_json::Value = serde_json::from_str(&manifest).unwrap();
        let fingerprint = manifest["discovery_fingerprint"]
            .as_str()
            .unwrap_or_else(|| panic!("no discovery fingerprint: {manifest}"))
            .to_string();
        (cache_state(&output, "cargo_app_unit_tests"), fingerprint)
    };
    let (_, before) = test();

    write_files(
        root.path(),
        &[
            ("target/debug/deps/output", "two\n"),
            ("target/debug/deps/added", "x"),
        ],
    );
    // A file that cannot be opened makes any read of it fail the binding.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            root.path().join("target/debug/deps/added"),
            std::fs::Permissions::from_mode(0o000),
        )
        .unwrap();
    }
    assert_eq!(test(), ("hit".to_string(), before.clone()));

    // Control: a package file the test may read still changes the binding.
    write_files(root.path(), &[("fixtures/value.txt", "two\n")]);
    assert_ne!(test().1, before);
}

#[cfg(unix)]
#[test]
fn integration_tests_share_one_copy_of_each_package_binary() {
    let root = tempfile::tempdir().unwrap();
    let test = r#"#[test]
fn runs_the_package_binary() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_tool")).output().unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "tool\n");
    // Cargo's layout: the test binary in `deps/`, package binaries beside it.
    let sibling = std::env::current_exe().unwrap().parent().unwrap().join("../tool");
    let out = std::process::Command::new(sibling).output().unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "tool\n");
}
"#;
    write_files(
        root.path(),
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", ""),
            ("src/bin/tool.rs", "fn main() { println!(\"tool\"); }\n"),
            ("tests/a.rs", test),
            ("tests/b.rs", test),
        ],
    );
    for target in ["cargo_pkg_test_a", "cargo_pkg_test_b"] {
        success(&struo(root.path(), "never", &["test", target]));
        let out = root.path().join(".struo/out").join(target);
        let staged = std::fs::symlink_metadata(out.join("tool")).unwrap();
        assert!(staged.file_type().is_symlink(), "{target}/tool is a copy");
        let tests = std::fs::read_dir(&out)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        assert!(
            !tests.contains(&target[target.len() - 1..].to_string()),
            "{target} stores its test binary twice: {tests:?}"
        );
        assert!(out.join("deps").join(&target[target.len() - 1..]).is_file());
    }
}

/// The tests one `affected-tests` query selects for each changed path, read
/// from the reasons that name it.
fn affected_tests_by_path(
    root: &std::path::Path,
    paths: &[&str],
) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut args = vec!["query", "affected-tests"];
    for path in paths {
        args.extend(["--changed-path", path]);
    }
    let output = struo(root, "never", &args);
    success(&output);
    let tests: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    paths
        .iter()
        .map(|path| {
            let mut ids = tests
                .as_array()
                .unwrap()
                .iter()
                .filter(|test| {
                    test["reasons"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|reason| reason.as_str().unwrap().contains(&format!("`{path}`")))
                })
                .map(|test| test["id"].as_str().unwrap().to_string())
                .collect::<Vec<_>>();
            ids.sort();
            (path.to_string(), ids)
        })
        .collect()
}

#[test]
fn root_package_files_its_crates_never_name_select_no_tests() {
    let root = tempfile::tempdir().unwrap();
    write_files(
        root.path(),
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\nmembers = [\"crates/core\"]\n",
            ),
            ("README.md", "# App\n"),
            ("docs/guide.md", "# Guide\n"),
            ("docs/reference/cli.md", "app --help\n"),
            ("dev/run.sh", "echo run\n"),
            ("dev/example.toml", "port = 1\n"),
            ("dev/shared.toml", "name = \"core\"\n"),
            ("skills/use/SKILL.md", "# Skill\n"),
            (
                "src/lib.rs",
                "mod config;\n#[test]\nfn example() { assert!(config::EXAMPLE.contains(\"port\")); }\n",
            ),
            (
                "src/config.rs",
                "pub const QUOTE: char = '\"';\npub const EXAMPLE: &str = include_str!(\"../dev/example.toml\");\n",
            ),
            ("tests/fixtures/input.txt", "input\n"),
            (
                "tests/cli.rs",
                "mod common;\n#[test]\nfn reference() { let _ = std::fs::read_to_string(\"docs/reference/cli.md\"); let _ = std::fs::read_to_string(\"crates/core/fixtures/x.json\"); let _ = std::fs::read_dir(\"docs/examples\"); }\n",
            ),
            (
                "tests/common/mod.rs",
                "pub fn data() -> String { std::fs::read_to_string(\"data/y.json\").unwrap() }\n",
            ),
            ("data/y.json", "{}\n"),
            ("docs/examples/a.md", "a\n"),
            ("crates/testdata/z.json", "{}\n"),
            ("crates/core/fixtures/x.json", "{}\n"),
            (
                "crates/core/Cargo.toml",
                "[package]\nname = \"core\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            (
                "crates/core/src/lib.rs",
                "pub const SHARED: &str = include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../dev/shared.toml\"));\npub const Z: &str = include_str!(\"../../testdata/z.json\");\n",
            ),
        ],
    );
    // A compile-fail fixture need not be UTF-8.
    std::fs::create_dir_all(root.path().join("tests/ui")).unwrap();
    std::fs::write(root.path().join("tests/ui/invalid.rs"), b"\xff\n").unwrap();
    let root_tests: &[&str] = &[
        "cargo_app_doc_tests",
        "cargo_app_test_cli",
        "cargo_app_unit_tests",
    ];
    let cases: &[(&str, &[&str])] = &[
        // Nothing in the root package compiles, includes, or names these.
        ("README.md", &[]),
        ("docs/guide.md", &[]),
        ("docs/new.md", &[]),
        ("dev/run.sh", &[]),
        ("skills/use/SKILL.md", &[]),
        // Workspace configuration reaches members even without an edge to the root crate.
        (
            "Cargo.toml",
            &[
                "cargo_app_doc_tests",
                "cargo_app_test_cli",
                "cargo_app_unit_tests",
                "cargo_core_doc_tests",
                "cargo_core_unit_tests",
            ],
        ),
        // Its sources, a fixture beside its tests, and the file its library
        // includes select every test of the package.
        ("src/lib.rs", root_tests),
        ("tests/fixtures/input.txt", root_tests),
        ("dev/example.toml", root_tests),
        // A file only one integration test names, even inside a member's
        // tree or under a directory it names, selects that test alone.
        ("docs/reference/cli.md", &["cargo_app_test_cli"]),
        ("crates/core/fixtures/x.json", &["cargo_app_test_cli"]),
        ("docs/examples/a.md", &["cargo_app_test_cli"]),
        // A shared test helper is no target's root, so every target sees it.
        ("data/y.json", root_tests),
        // A file in the root package's tree that only a member includes
        // selects that member's tests, not the root package's.
        (
            "dev/shared.toml",
            &["cargo_core_doc_tests", "cargo_core_unit_tests"],
        ),
        (
            "crates/testdata/z.json",
            &["cargo_core_doc_tests", "cargo_core_unit_tests"],
        ),
    ];
    let paths = cases.iter().map(|(path, _)| *path).collect::<Vec<_>>();
    let expected = cases
        .iter()
        .map(|(path, tests)| {
            let tests = tests.iter().map(ToString::to_string).collect();
            (path.to_string(), tests)
        })
        .collect();
    assert_eq!(affected_tests_by_path(root.path(), &paths), expected);
}

#[test]
fn shared_files_a_build_script_joins_select_its_dependents_tests() {
    let root = tempfile::tempdir().unwrap();
    write_files(
        root.path(),
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\napi = { path = \"crates/api/types\" }\n[workspace]\nmembers = [\"crates/api/types\", \"crates/consumer\"]\n",
            ),
            ("src/lib.rs", ""),
            ("proto/api/ref.proto", "syntax = \"proto3\";\n"),
            (
                "crates/api/types/Cargo.toml",
                "[package]\nname = \"api\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("crates/api/types/src/lib.rs", ""),
            (
                "crates/api/types/build.rs",
                r#"fn main() {
    let root = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../..");
    println!("cargo:rerun-if-changed={}", root.join("proto").display());
}
"#,
            ),
            (
                "crates/consumer/Cargo.toml",
                "[package]\nname = \"consumer\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\napi = { path = \"../api/types\" }\n",
            ),
            ("crates/consumer/src/lib.rs", ""),
        ],
    );
    let selected = |path: &str| {
        let output = struo(
            root.path(),
            "never",
            &["query", "affected-tests", "--changed-path", path],
        );
        success(&output);
        let tests: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let mut ids = tests
            .as_array()
            .unwrap()
            .iter()
            .map(|test| test["id"].as_str().unwrap().to_string())
            .collect::<Vec<_>>();
        ids.sort();
        ids
    };
    // `proto` lies in the root package's tree, but the API's build script
    // reads it, so the API's dependents are selected too.
    assert_eq!(
        selected("proto/api/ref.proto"),
        [
            "cargo_api_doc_tests",
            "cargo_api_unit_tests",
            "cargo_app_doc_tests",
            "cargo_app_unit_tests",
            "cargo_consumer_doc_tests",
            "cargo_consumer_unit_tests"
        ]
    );
    assert!(selected("target/debug/app").is_empty());
}

/// Library and test action digests from a fresh checkout, with its own
/// cache, after checking that a second build reuses both actions.
fn action_digests(
    root: &std::path::Path,
    files: &[(&str, &str)],
) -> std::collections::BTreeMap<String, String> {
    write_files(root, files);
    let build = || {
        let mut records = String::new();
        for target in ["cargo_app", "cargo_app_unit_tests"] {
            let output = Command::new(env!("CARGO_BIN_EXE_struo"))
                .current_dir(root)
                .args(["--format", "json", "--cpu-limit", "1", "build", target])
                .env("CARGO", env!("CARGO"))
                .env("STRUO_CACHE_PROVIDER", "local")
                .env("STRUO_CHANGE_TRACKER", "0")
                .env("XDG_CACHE_HOME", root.join("../cache"))
                .env("XDG_STATE_HOME", root.join("../state"))
                .output()
                .unwrap();
            success(&output);
            records.push_str(&String::from_utf8(output.stdout).unwrap());
        }
        records
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .map(|record| {
                (
                    record["target"].as_str().unwrap().to_string(),
                    (
                        record["action_digest"].as_str().unwrap().to_string(),
                        record["cache"].as_str().unwrap_or_default().to_string(),
                    ),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let first = build();
    let second = build();
    for (target, (digest, cache)) in &second {
        assert_eq!(cache, "hit", "{target} was not reused");
        assert_eq!(digest, &first[target].0, "{target}");
    }
    // Cargo's output and Git state differ in every checkout, and no target
    // reads them.
    let root_text = root.display().to_string();
    write_files(
        root,
        &[
            ("target/debug/.fingerprint/app", &root_text),
            (".git/index", &root_text),
        ],
    );
    let fingerprint = struo(root, "never", &["query", "graph-fingerprint"]);
    success(&fingerprint);
    let fingerprint: serde_json::Value = serde_json::from_slice(&fingerprint.stdout).unwrap();
    first
        .into_iter()
        .map(|(target, (digest, _))| (target, digest))
        .chain([(
            "graph-fingerprint".to_string(),
            fingerprint["digest"].as_str().unwrap().to_string(),
        )])
        .collect()
}

// Windows stores build-script output with the checkout path as printed.
#[cfg(unix)]
#[test]
fn action_keys_do_not_depend_on_the_checkout_path() {
    // `ext` sits outside the workspace, so it builds from a copy of its
    // sources under `.struo/out`, like a registry crate. Its build script
    // prints absolute paths into every directive Struo reads back, as
    // `-sys` crates do.
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\next = { path = \"ext\" }\n[workspace]\nexclude = [\"ext\"]\n",
        ),
        (
            "build.rs",
            r#"fn main() {
    let include = std::env::var("DEP_EXT_INCLUDE").unwrap();
    assert!(std::path::Path::new(&include).join("gen.txt").is_file(), "{include}");
}
"#,
        ),
        ("src/lib.rs", "pub fn value() -> u8 { ext::value() }\n"),
        (
            ".cargo/config.toml",
            "[env]\nAPP_DATA = { value = \"data\", relative = true }\n",
        ),
        (
            "ext/Cargo.toml",
            "[package]\nname = \"ext\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlinks = \"ext\"\n",
        ),
        (
            "ext/build.rs",
            r#"fn main() {
    let out = std::env::var("OUT_DIR").unwrap();
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    std::fs::write(format!("{out}/gen.txt"), "42").unwrap();
    // Like a parallel `make`, whose log differs on every run.
    println!("built at {:?}", std::time::SystemTime::now());
    println!("cargo:rustc-link-search=native={out}");
    println!("cargo:rustc-env=EXT_GEN={out}/gen.txt");
    println!("cargo:rerun-if-changed={manifest}/build.rs");
    println!("cargo:include={out}");
    // cc and other native build helpers remap paths under these prefixes.
    let remap = std::env::var("CARGO_TRIM_PATHS_REMAP").unwrap();
    let (from, _) = remap.split_once('=').unwrap();
    assert!(out.starts_with(from) && manifest.starts_with(from), "{remap}");
}
"#,
        ),
        (
            "ext/src/lib.rs",
            "pub fn value() -> u8 { if file!().is_empty() { 0 } else { include_str!(env!(\"EXT_GEN\")).parse().unwrap() } }\n",
        ),
    ];
    let parent = tempfile::tempdir().unwrap();
    let first = action_digests(&parent.path().join("a/ws"), &files);
    let second = action_digests(&parent.path().join("b/nested/checkout/ws"), &files);
    assert!(first.contains_key("cargo_app"), "{first:?}");
    assert!(first.contains_key("cargo_app_unit_tests"), "{first:?}");
    assert_eq!(first, second);
}

#[test]
fn default_build_materializes_runnable_cargo_products_and_restores_them() {
    let root = tempfile::tempdir().unwrap();
    write_files(
        root.path(),
        &[
            (
                "Cargo.toml",
                "[package]\nname='app'\nversion='1.0.0'\nedition='2021'\n[workspace]\n",
            ),
            ("src/lib.rs", "pub fn value() -> u8 { 42 }\n"),
            (
                "src/main.rs",
                "fn main() { println!(\"{}\", app::value()); }\n",
            ),
        ],
    );
    for restore in [false, true] {
        if restore {
            std::fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
        }
        success(&struo(root.path(), "never", &["build"]));
        let binary = root.path().join(format!(
            ".struo/out/cargo_app_bin_app/app{}",
            std::env::consts::EXE_SUFFIX
        ));
        let output = Command::new(binary).output().unwrap();
        success(&output);
        assert_eq!(output.stdout, b"42\n");
        assert!(root
            .path()
            .join(".struo/out/cargo_app")
            .read_dir()
            .unwrap()
            .any(|entry| {
                entry
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "rlib")
            }));
    }
}

#[cfg(unix)]
#[test]
fn artifacts_that_only_include_generated_code_are_reused_after_the_checkout_moves() {
    // `env!("OUT_DIR")` names a path below the build output tree. The
    // library reads generated code through it and keeps none of the path,
    // so a clone at another path has nothing to compile.
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n",
        ),
        (
            "build.rs",
            r#"fn main() {
    let out = std::env::var("OUT_DIR").unwrap();
    std::fs::write(format!("{out}/generated.rs"), "pub fn value() -> u8 { 42 }\n").unwrap();
    println!("cargo:rerun-if-changed=build.rs");
}
"#,
        ),
        (
            "src/lib.rs",
            "include!(concat!(env!(\"OUT_DIR\"), \"/generated.rs\"));\n",
        ),
    ];
    let parent = tempfile::tempdir().unwrap();
    let caches = [
        ("XDG_CACHE_HOME", parent.path().join("cache")),
        ("XDG_STATE_HOME", parent.path().join("state")),
    ];
    let build = |root: &std::path::Path| {
        write_files(root, &files);
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(root)
            .args(["--format", "json", "--cpu-limit", "1", "build", "cargo_app"])
            .env("CARGO", env!("CARGO"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .envs(caches.iter().map(|(name, path)| (name, path)))
            .output()
            .unwrap();
        success(&output);
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|record| record["target"] == "cargo_app")
            .map(|record| record["cache"].as_str().unwrap_or_default().to_string())
            .collect::<Vec<_>>()
    };
    let first = parent.path().join("a/ws");
    assert_eq!(build(&first), ["miss"]);
    std::fs::remove_dir_all(&first).unwrap();
    assert_eq!(build(&parent.path().join("b/ws")), ["hit"]);
}

#[cfg(unix)]
#[test]
fn artifacts_that_embed_the_checkout_path_run_after_the_checkout_moves() {
    // `env!` writes absolute paths into the test, the library, and the crate
    // outside the workspace, so a copy built in another checkout names files
    // that need not exist here.
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"tool\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\next = { path = \"ext\" }\n[workspace]\nexclude = [\"ext\"]\n",
        ),
        ("src/main.rs", "fn main() {}\n"),
        (
            "src/lib.rs",
            "pub fn manifest() -> &'static str { concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/Cargo.toml\") }\n",
        ),
        (
            "tests/cli.rs",
            r#"#[test]
fn runs() {
    assert!(std::path::Path::new(tool::manifest()).is_file());
    assert!(std::path::Path::new(ext::MANIFEST).is_file());
    assert!(std::process::Command::new(env!("CARGO_BIN_EXE_tool")).status().unwrap().success());
}
"#,
        ),
        (
            "ext/Cargo.toml",
            "[package]\nname = \"ext\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        (
            "ext/src/lib.rs",
            "pub const MANIFEST: &str = concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/Cargo.toml\");\n",
        ),
    ];
    // Both checkouts share one cache, as clones on CI share a remote one.
    let parent = tempfile::tempdir().unwrap();
    let first = parent.path().join("a/ws");
    write_files(&first, &files);
    success(&struo(&first, "never", &["build", "cargo_tool_test_cli"]));
    std::fs::remove_dir_all(&first).unwrap();

    let second = parent.path().join("b/ws");
    write_files(&second, &files);
    success(&struo(&second, "never", &["build", "cargo_tool_test_cli"]));
    success(
        &Command::new(second.join(".struo/out/cargo_tool_test_cli/deps/cli"))
            .current_dir(&second)
            .output()
            .unwrap(),
    );
}

#[test]
fn cargo_test_runs_library_doctests_like_cargo() {
    let root = tempfile::tempdir().unwrap();
    let doc = "/// ```\n/// assert_eq!(docs::answer(), 42);\n/// ```\n///\n/// ```ignore\n/// not rust\n/// ```\n///\n/// ```compile_fail\n/// let x: u8 = \"no\";\n/// ```\n///\n/// ```no_run\n/// loop {}\n/// ```\n";
    let source = format!(
        "include!(concat!(env!(\"OUT_DIR\"), \"/generated.rs\"));\n/// ```\n/// assert_eq!(docs::NAME, \"docs\");\n/// assert_eq!(macros::answer!(), 42);\n/// ```\npub const NAME: &str = env!(\"GENERATED_NAME\");\n{doc}#[cfg(generated)]\npub fn answer() -> u8 {{ helper::value() + GENERATED }}\n"
    );
    write_files(root.path(), &[
        ("Cargo.toml", "[package]\nname = \"docs\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nhelper = { path = \"helper\" }\n[dev-dependencies]\nmacros = { path = \"macros\" }\n[workspace]\nmembers = [\"helper\", \"macros\", \"plugin\"]\n"),
        ("build.rs", "fn main() {\n    let out = std::env::var(\"OUT_DIR\").unwrap();\n    std::fs::write(format!(\"{out}/generated.rs\"), \"pub const GENERATED: u8 = 2;\").unwrap();\n    println!(\"cargo::rustc-check-cfg=cfg(generated)\");\n    println!(\"cargo::rustc-cfg=generated\");\n    println!(\"cargo::rustc-env=GENERATED_NAME=docs\");\n}\n"),
        ("src/lib.rs", &source),
        ("helper/Cargo.toml", "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        ("helper/src/lib.rs", "pub fn value() -> u8 { 40 }\n"),
        ("macros/Cargo.toml", "[package]\nname = \"macros\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[lib]\nproc-macro = true\n"),
        ("macros/fixture.txt", "fixture"),
        ("macros/src/lib.rs", "/// ```\n/// assert_eq!(macros::answer!(), 42);\n/// assert_eq!(std::fs::read_to_string(\"fixture.txt\").unwrap(), \"fixture\");\n/// ```\n#[proc_macro]\npub fn answer(_: proc_macro::TokenStream) -> proc_macro::TokenStream { \"42\".parse().unwrap() }\n"),
        ("plugin/Cargo.toml", "[package]\nname = \"plugin\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[lib]\ncrate-type = [\"cdylib\"]\n"),
        ("plugin/src/lib.rs", "/// ```\n/// panic!(\"cargo skips cdylib doctests\");\n/// ```\npub fn exported() {}\n"),
    ]);

    let targets = struo(root.path(), "never", &["query", "targets"]);
    success(&targets);
    let targets = String::from_utf8(targets.stdout).unwrap();
    assert!(targets.contains("cargo_docs_doc_tests"), "{targets}");
    assert!(targets.contains("cargo_macros_doc_tests"), "{targets}");
    assert!(!targets.contains("cargo_plugin_doc_tests"), "{targets}");

    let summary = |target: &str| {
        let output = struo(root.path(), "never", &["query", "test-results", target]);
        success(&output);
        let results: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        results["summary"].clone()
    };
    success(&struo(root.path(), "never", &["test"]));
    let docs = summary("cargo_docs_doc_tests");
    assert_eq!(
        (&docs["passed"], &docs["skipped"]),
        (&4.into(), &1.into()),
        "{docs}"
    );
    assert_eq!(summary("cargo_macros_doc_tests")["passed"], 1);
    // Test plans analyze each target without its dependencies' providers.
    let plan = struo(root.path(), "never", &["query", "test-plan"]);
    success(&plan);
    assert!(
        String::from_utf8_lossy(&plan.stdout).contains("cargo_docs_doc_tests"),
        "{}",
        String::from_utf8_lossy(&plan.stdout)
    );
    let replay = struo(root.path(), "never", &["test", "cargo_docs_doc_tests"]);
    success(&replay);
    assert!(
        String::from_utf8_lossy(&replay.stdout).contains("\"cache\":\"hit\""),
        "{}",
        String::from_utf8_lossy(&replay.stdout)
    );

    write_files(
        root.path(),
        &[(
            "src/lib.rs",
            &source.replace("docs::answer(), 42)", "docs::answer(), 41)"),
        )],
    );
    assert!(
        !struo(root.path(), "never", &["test", "cargo_docs_doc_tests"])
            .status
            .success()
    );
    assert_eq!(summary("cargo_docs_doc_tests")["failed"], 1);
}
