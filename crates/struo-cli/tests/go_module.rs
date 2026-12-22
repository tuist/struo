use std::path::Path;
use std::process::{Command, Output};

fn workspace() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for (path, contents) in [
        ("go.mod", "module example.com/native\n\ngo 1.26.0\n"),
        ("README.md", "Native Go module.\n"),
        (
            "greeting/greeting.go",
            "package greeting\n\nfunc Message() string { return \"hello\" }\n",
        ),
        (
            "greeting/greeting_test.go",
            r#"package greeting

import (
	"os"
	"strings"
	"testing"
)

func TestGolden(t *testing.T) {
	for _, path := range []string{"testdata/golden.txt", "expected.txt", "fixtures/value.txt"} {
		want, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		if Message() != strings.TrimSpace(string(want)) {
			t.Fatal("mismatch")
		}
	}
}
"#,
        ),
        ("greeting/testdata/golden.txt", "hello\n"),
        ("greeting/expected.txt", "hello\n"),
        ("greeting/fixtures/value.txt", "hello\n"),
        (
            "other/other.go",
            "package other\n\nimport _ \"embed\"\n\n//go:embed value.txt\nvar value string\n\nfunc Value() int { return len(value) }\n",
        ),
        ("other/value.txt", "1"),
        (
            "other/other_test.go",
            r#"package other

import (
	"os"
	"path"
	"runtime"
	"testing"
)

// The fixtures directory is reached from this file's own path, as tests do
// with runtime.Caller.
func fixtures() string {
	_, file, _, _ := runtime.Caller(0)
	return path.Join(path.Dir(file), "/../fixtures")
}

func TestValue(t *testing.T) {
	data, err := os.ReadFile("../fixtures/data.txt")
	if Value() != 1 || fixtures() == "" || err != nil || string(data) != "data\n" {
		t.Fatal("value")
	}
}
"#,
        ),
        ("fixtures/data.txt", "data\n"),
        (
            "nested/go.mod",
            "module example.com/nested\n\ngo 1.26.0\n\nrequire example.com/native v0.0.0\n\nreplace example.com/native => ../\n",
        ),
        (
            "nested/nested_test.go",
            "package nested\n\nimport (\n\t\"testing\"\n\n\t\"example.com/native/other\"\n)\n\nfunc TestUsesRoot(t *testing.T) {\n\tif other.Value() != 1 {\n\t\tt.Fatal(\"value\")\n\t}\n}\n",
        ),
    ] {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    root
}

fn struo(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root)
        .args(["--format", "json"])
        .args(args)
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("XDG_CACHE_HOME", root.join(".xdg-cache"))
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

fn affected(root: &Path, path: &str) -> Vec<String> {
    let output = struo(root, &["query", "affected-tests", "--changed-path", path]);
    success(&output);
    let tests: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    tests
        .as_array()
        .unwrap()
        .iter()
        .map(|test| test["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn go_module_without_struo_toml_tests_in_package_directory_and_selects_by_package() {
    let root = workspace();
    let output = struo(root.path(), &["test", "--sandbox", "copied-inputs"]);
    success(&output);

    assert_eq!(affected(root.path(), "README.md"), Vec::<String>::new());
    assert_eq!(
        affected(root.path(), "greeting/testdata/golden.txt"),
        ["go_greeting_test"]
    );
    assert_eq!(
        affected(root.path(), "other/other.go"),
        ["go_other_test", "nested/go_nested_test"]
    );
    assert_eq!(
        affected(root.path(), "fixtures/data.txt"),
        ["go_other_test"]
    );
    assert_eq!(
        affected(root.path(), "other/value.txt"),
        ["go_other_test", "nested/go_nested_test"]
    );
    assert_eq!(
        affected(root.path(), "greeting/expected.txt"),
        ["go_greeting_test"]
    );
    assert_eq!(
        affected(root.path(), "go.mod"),
        ["go_greeting_test", "go_other_test", "nested/go_nested_test"]
    );

    std::fs::write(root.path().join("greeting/fixtures/value.txt"), "bye\n").unwrap();
    assert!(!struo(
        root.path(),
        &["test", "go_greeting_test", "--sandbox", "copied-inputs"]
    )
    .status
    .success());
    std::fs::write(root.path().join("greeting/fixtures/value.txt"), "hello\n").unwrap();

    // A file the test reads from its package directory is an input of the
    // test run, so a cached pass does not outlive a change to it.
    std::fs::write(root.path().join("greeting/expected.txt"), "bye\n").unwrap();
    assert!(!struo(root.path(), &["test", "go_greeting_test"])
        .status
        .success());

    // So is a file the test reaches above its package directory.
    std::fs::write(root.path().join("fixtures/data.txt"), "changed\n").unwrap();
    assert!(!struo(root.path(), &["test", "go_other_test"])
        .status
        .success());
}

#[test]
fn go_vendored_module_builds_and_tests() {
    let root = tempfile::tempdir().unwrap();
    for (path, contents) in [
        (
            "go.mod",
            "module example.com/app\n\ngo 1.26.0\n\nrequire (\n\texample.com/a/b_c v0.0.0\n\texample.com/a_b/c v0.0.0\n)\n\nreplace example.com/a/b_c => ./x\n\nreplace example.com/a_b/c => ./y\n",
        ),
        // Both module paths flatten to the same target name.
        ("x/go.mod", "module example.com/a/b_c\n\ngo 1.26.0\n"),
        ("x/x.go", "package b_c\n\nfunc Two() int { return 2 }\n"),
        ("y/go.mod", "module example.com/a_b/c\n\ngo 1.26.0\n"),
        ("y/y.go", "package c\n\nfunc Two() int { return 2 }\n"),
        (
            "app.go",
            "package app\n\nimport (\n\t\"example.com/a/b_c\"\n\t\"example.com/a_b/c\"\n)\n\nfunc Four() int { return b_c.Two() + c.Two() }\n",
        ),
        (
            "app_test.go",
            "package app\n\nimport \"testing\"\n\nfunc TestFour(t *testing.T) {\n\tif Four() != 4 {\n\t\tt.Fatal(\"four\")\n\t}\n}\n",
        ),
    ] {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    let vendor = Command::new("go")
        .args(["mod", "vendor"])
        .current_dir(root.path())
        .env("GOWORK", "off")
        .env("GOFLAGS", "-mod=mod")
        .env("GOTOOLCHAIN", "local")
        .output()
        .unwrap();
    success(&vendor);
    success(&struo(root.path(), &["test"]));
}

fn cgo_workspace(parent: &Path, name: &str) -> std::path::PathBuf {
    let root = parent.join(name);
    for (path, contents) in [
        ("go.mod", "module example.com/cgo\n\ngo 1.26.0\n"),
        (
            "add.go",
            "package cgo\n\n// #cgo CFLAGS: -I${SRCDIR}/include\n// #include \"offset.h\"\n// int add(int a, int b) { return a + b + OFFSET; }\nimport \"C\"\n\nfunc Add(a, b int) int { return int(C.add(C.int(a), C.int(b))) }\n",
        ),
        ("include/offset.h", "#define OFFSET 0\n"),
        (
            "sub/sub.go",
            "package sub\n\n// #include \"../include/offset.h\"\n// int offset(void) { return OFFSET; }\nimport \"C\"\n\nfunc Offset() int { return int(C.offset()) }\n",
        ),
        (
            "sub/sub_test.go",
            "package sub\n\nimport \"testing\"\n\nfunc TestOffset(t *testing.T) {\n\tif Offset() != 0 {\n\t\tt.Fatal(\"offset\")\n\t}\n}\n",
        ),
        (
            "add_test.go",
            "package cgo\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {\n\tif Add(1, 2) != 3 {\n\t\tt.Fatal(\"add\")\n\t}\n}\n",
        ),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    root
}

#[test]
fn go_cgo_test_binary_is_identical_across_checkout_paths() {
    let parent = tempfile::tempdir().unwrap();
    let binaries = ["first", "second-checkout"].map(|name| {
        let root = cgo_workspace(parent.path(), name);
        success(&struo(&root, &["build", "go_cgo_test"]));
        std::fs::read(root.join(".struo/out/go_cgo_test/go_cgo_test.test")).unwrap()
    });
    assert!(
        binaries[0] == binaries[1],
        "cgo test binaries differ between checkouts"
    );

    // A header the cgo flags include from outside the package directory is a
    // compile input, so changing it selects and rebuilds the test.
    let root = parent.path().join("first");
    success(&struo(&root, &["build", "go"]));
    success(&struo(&root, &["test"]));
    // A header a preamble includes by a relative path above the package is too.
    assert_eq!(
        affected(&root, "include/offset.h"),
        ["go_cgo_test", "go_sub_test"]
    );
    success(&struo(&root, &["test", "go_sub_test"]));
    std::fs::write(root.join("include/offset.h"), "#define OFFSET 1\n").unwrap();
    assert!(!struo(&root, &["test", "go_cgo_test"]).status.success());
    assert!(!struo(&root, &["test", "go_sub_test"]).status.success());
}

#[test]
fn go_module_tracks_test_only_packages_without_discovering_their_tests() {
    let root = tempfile::tempdir().unwrap();
    for (path, contents) in [
        ("go.mod", "module example.com/app\n\ngo 1.26.0\n"),
        ("lib/lib.go", "package lib\n"),
        ("lib/export_test.go", "package lib\nconst TestValueInput = 17\n"),
        ("testdata/helper/value.go", "package helper\nconst Value = 42\n"),
        ("testdata/helper/helper_test.go", "package helper\nimport \"testing\"\nfunc TestNotDiscovered(t *testing.T) { t.Fatal(\"not a test root\") }\n"),
        ("testdata_helper/lib.go", "package testdata_helper\n"),
        ("testdata/variant/value.go", "package variant\nimport (\n _ \"embed\"\n \"example.com/app/lib\"\n)\n//go:embed value.txt\nvar Text string\nconst Value = lib.TestValueInput\n"),
        ("testdata/variant/value.txt", "embedded\n"),
        ("lib/lib_test.go", "package lib_test\nimport (\n \"testing\"\n \"example.com/app/testdata/helper\"\n \"example.com/app/testdata/variant\"\n)\nfunc TestValue(t *testing.T) {\n if helper.Value != 42 || variant.Value != 17 || variant.Text != \"embedded\\n\" { t.Fatal(\"unexpected value\") }\n}\n"),
    ] {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    success(&struo(root.path(), &["test", "--sandbox", "copied-inputs"]));
    success(&struo(
        root.path(),
        &["build", "go", "--sandbox", "copied-inputs"],
    ));
    for path in ["testdata/helper/value.go", "testdata/variant/value.txt"] {
        assert_eq!(affected(root.path(), path), ["go_lib_test"]);
    }
    let targets = struo(root.path(), &["query", "targets"]);
    success(&targets);
    let targets: serde_json::Value = serde_json::from_slice(&targets.stdout).unwrap();
    let tests = targets
        .as_array()
        .unwrap()
        .iter()
        .filter(|target| target["kind"] == "go_test")
        .map(|target| target["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(tests, ["go_lib_test"]);
    std::fs::write(
        root.path().join("testdata/helper/value.go"),
        "package helper\nconst Value = 19\n",
    )
    .unwrap();
    assert!(!struo(root.path(), &["test", "--sandbox", "copied-inputs"])
        .status
        .success());
}

#[cfg(unix)]
#[test]
fn go_module_uses_short_test_scratch_in_deep_workspaces() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("a".repeat(95));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("go.mod"),
        "module example.com/socket\n\ngo 1.26.0\n",
    )
    .unwrap();
    std::fs::write(root.join("socket_test.go"), "package socket\nimport (\"net\"; \"os\"; \"path/filepath\"; \"testing\")\nfunc TestUnixSocket(t *testing.T) {\n listener, err := net.Listen(\"unix\", filepath.Join(os.TempDir(), \"socket\"))\n if err != nil { t.Fatal(err) }; defer listener.Close()\n}\n").unwrap();
    let output = struo(&root, &["test", "--sandbox", "copied-inputs"]);
    success(&output);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["runs"][0]["results"]["summary"]["passed"], 1);
}

#[test]
fn go_module_tracks_cgo_headers_outside_the_module() {
    let root = tempfile::tempdir().unwrap();
    for (path, contents) in [
        ("struo.toml", "[workspace]\ninclude = ['app/struo.toml']\n"),
        ("app/struo.toml", "[[target]]\nname = 'go'\nkind = 'go_workspace'\nsrcs = ['go.mod', '**/*.go']\n"),
        ("app/go.mod", "module example.com/cgo\n\ngo 1.26.0\n"),
        ("app/add.go", "package cgo\n// #cgo CFLAGS: -I${SRCDIR}/../shared\n// #include \"offset.h\"\n// int value(void) { return OFFSET; }\nimport \"C\"\nfunc Value() int { return int(C.value()) }\n"),
        ("app/add_test.go", "package cgo\nimport \"testing\"\nfunc TestValue(t *testing.T) { if Value() != 17 { t.Fatal(\"value\") } }\n"),
        ("shared/offset.h", "#define OFFSET 17\n"),
    ] {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    success(&struo(root.path(), &["test", "--sandbox", "copied-inputs"]));
    success(&struo(
        root.path(),
        &["build", "app/go", "--sandbox", "copied-inputs"],
    ));
    assert_eq!(
        affected(root.path(), "shared/offset.h"),
        ["app/go_cgo_test"]
    );
    std::fs::write(root.path().join("shared/offset.h"), "#define OFFSET 19\n").unwrap();
    assert!(!struo(root.path(), &["test", "--sandbox", "copied-inputs"])
        .status
        .success());
}

#[test]
fn go_module_evaluates_packages_again_only_when_import_headers_change() {
    let root = workspace();
    let packages = root
        .path()
        .join(".struo/out/go-ready-packages/packages.json");
    // Evaluation records the private directory it ran in, so its output says
    // whether it ran again.
    let evaluated = || std::fs::read(&packages).unwrap();
    success(&struo(root.path(), &["build", "go"]));
    let first = evaluated();

    let greeting = root.path().join("greeting/greeting.go");
    let body = "package greeting\n\nfunc Message() string { return \"goodbye\" }\n";
    std::fs::write(&greeting, body).unwrap();
    success(&struo(root.path(), &["build", "go"]));
    assert!(!struo(root.path(), &["test", "go_greeting_test"])
        .status
        .success());
    assert_eq!(evaluated(), first);
    assert_eq!(std::fs::read_to_string(&greeting).unwrap(), body);

    let import = "package greeting\n\nimport \"example.com/native/other\"\n\nfunc Message() string { return map[bool]string{true: \"hello\"}[other.Value() == 1] }\n";
    std::fs::write(&greeting, import).unwrap();
    success(&struo(root.path(), &["test"]));
    assert_ne!(evaluated(), first);
    assert_eq!(
        affected(root.path(), "other/other.go"),
        ["go_greeting_test", "go_other_test", "nested/go_nested_test"]
    );

    // An embed directive follows the imports, and a constraint precedes them.
    std::fs::write(
        root.path().join("other/other.go"),
        "package other\n\nimport _ \"embed\"\n\n//go:embed renamed.txt\nvar value string\n\nfunc Value() int { return len(value) }\n",
    )
    .unwrap();
    std::fs::rename(
        root.path().join("other/value.txt"),
        root.path().join("other/renamed.txt"),
    )
    .unwrap();
    std::fs::write(
        &greeting,
        "//go:build ignore\n\npackage greeting\n\nfunc Message() string { return \"ignored\" }\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("greeting/other.go"),
        "package greeting; import /* cut\nhere */ \"strings\"; func Message() string { return strings.ToLower(\"HELLO\") }\n",
    )
    .unwrap();
    success(&struo(root.path(), &["test"]));
}

#[cfg(unix)]
#[test]
fn go_module_scans_linked_sources_and_read_only_directories() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let path = |name: &str| root.path().join(name);
    for (name, contents) in [
        ("go.mod", "module example.com/links\n\ngo 1.26.0\n"),
        ("shared/value.go", "package shared\n\nfunc Value() string { return \"one\" }\n"),
        ("shared/reads_test.go", "package shared\n\nimport (\n\t\"os\"\n\t\"testing\"\n)\n\nfunc TestReads(t *testing.T) {\n\tif _, err := os.ReadFile(\"../fixtures/data.txt\"); err != nil || Value() == \"\" {\n\t\tt.Fatal(err)\n\t}\n}\n"),
        ("fixtures/data.txt", "data\n"),
        ("locked/locked.go", "package locked\n"),
        ("locked/note.txt", "note\n"),
        ("locked/nested/nested.go", "package nested\n"),
    ] {
        std::fs::create_dir_all(path(name).parent().unwrap()).unwrap();
        std::fs::write(path(name), contents).unwrap();
    }
    std::fs::create_dir(path("linked")).unwrap();
    for name in ["value.go", "reads_test.go"] {
        std::os::unix::fs::symlink(Path::new("../shared").join(name), path("linked").join(name))
            .unwrap();
    }
    let lock = |mode| {
        for name in ["locked/nested", "locked"] {
            std::fs::set_permissions(path(name), std::fs::Permissions::from_mode(mode)).unwrap();
        }
    };
    lock(0o555);
    let output = struo(root.path(), &["test"]);
    lock(0o755);
    success(&output);
    assert_eq!(
        affected(root.path(), "fixtures/data.txt"),
        ["go_linked_test", "go_shared_test"]
    );

    // An import added to the shared file reaches the package that links to it.
    std::fs::write(
        path("shared/value.go"),
        "package shared\n\nimport \"strings\"\n\nfunc Value() string { return strings.ToUpper(\"one\") }\n",
    )
    .unwrap();
    success(&struo(root.path(), &["build", "go-ready-packages"]));
    let packages = std::fs::read(path(".struo/out/go-ready-packages/packages.json")).unwrap();
    let linked = serde_json::Deserializer::from_slice(&packages)
        .into_iter::<serde_json::Value>()
        .map(Result::unwrap)
        .find(|package| package["ImportPath"] == "example.com/links/linked")
        .unwrap();
    assert_eq!(linked["Imports"], serde_json::json!(["strings"]));
}

#[test]
fn go_module_with_many_directories_bounds_its_scans() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("go.mod"),
        "module example.com/many\n\ngo 1.26.0\n",
    )
    .unwrap();
    let source = |index: usize| root.path().join(format!("p{index}/p.go"));
    for index in 0..150 {
        std::fs::create_dir(source(index).parent().unwrap()).unwrap();
        std::fs::write(source(index), format!("package p{index}\n")).unwrap();
    }
    let build = || success(&struo(root.path(), &["build", "go-ready-packages"]));
    build();
    let output = root.path().join(".struo/out/go-ready-packages");
    assert!(std::fs::read_dir(output.join("sources")).unwrap().count() <= 64);
    let packages = || std::fs::read_to_string(output.join("packages.json")).unwrap();
    let first = packages();
    assert_eq!(
        first
            .matches("\"ImportPath\": \"example.com/many/p")
            .count(),
        150
    );

    std::fs::write(source(149), "package p149\n\nconst Added = 1\n").unwrap();
    build();
    assert_eq!(packages(), first);
    std::fs::write(source(149), "package p149\n\nimport _ \"strings\"\n").unwrap();
    build();
    assert_ne!(packages(), first);
}

#[test]
fn go_module_ignores_binary_go_fixtures_but_rejects_selected_invalid_sources() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("go.mod"),
        "module example.com/ignored\n\ngo 1.26.0\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("main.go"),
        "package main\nfunc main() {}\n",
    )
    .unwrap();
    std::fs::create_dir(root.path().join("testdata")).unwrap();
    let invalid = b"package main\nvar _ = \"../data\"\n\xff";
    std::fs::write(root.path().join("testdata/ignored.go"), invalid).unwrap();
    let native = || {
        Command::new("go")
            .args(["build", "-o", "native-check", "."])
            .current_dir(root.path())
            .env("GOENV", "off")
            .env("GOWORK", "off")
            .env("GOTOOLCHAIN", "local")
            .env("GOPROXY", "off")
            .output()
            .unwrap()
    };
    success(&native());
    success(&struo(
        root.path(),
        &["build", "go_ignored", "--sandbox", "copied-inputs"],
    ));
    std::fs::write(root.path().join("broken.go"), invalid).unwrap();
    assert!(!native().status.success());
    let output = struo(
        root.path(),
        &["build", "go_ignored", "--sandbox", "copied-inputs"],
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("UTF-8"));
}

#[cfg(unix)]
#[test]
fn go_graph_starters_build_and_discover_packages_through_a_symlink() {
    for (kind, slug) in [
        ("go_module_resolution", "go-module-resolution"),
        ("go_workspace", "go-module-native-project"),
    ] {
        let schema = struo_frontend::built_in_target_kind_schema(kind).unwrap();
        let bundle = struo_frontend::load_target_kind_example(&schema, slug).unwrap();
        let parent = tempfile::tempdir().unwrap();
        let real = parent.path().join("real");
        for file in bundle.files {
            let path = real.join(&file.path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file.decoded_contents().unwrap()).unwrap();
        }
        let link = parent.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        if kind == "go_module_resolution" {
            for target in ["metadata", "resolve", "packages", "dependencies"] {
                success(&struo(
                    &link,
                    &["build", target, "--sandbox", "copied-inputs"],
                ));
            }
            assert_eq!(
                std::fs::read(real.join(".struo/out/metadata/module.mod")).unwrap(),
                std::fs::read(real.join("go.mod")).unwrap()
            );
            let resolution: serde_json::Value = serde_json::from_slice(
                &std::fs::read(real.join(".struo/out/resolve-ready/resolution.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(resolution["settled"], true);
            let packages: serde_json::Value = serde_json::from_slice(
                &std::fs::read(real.join(".struo/out/packages/packages.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(packages["ImportPath"], "example.com/struo-go-resolution");
            assert_eq!(packages["GoFiles"], serde_json::json!(["hello.go"]));
        } else {
            std::fs::remove_file(real.join("struo.toml")).unwrap();
            success(&struo(
                &link,
                &["build", "go_greeting", "--sandbox", "copied-inputs"],
            ));
            assert!(real
                .join(".struo/out/go_greeting/libgo_greeting.a")
                .is_file());
            let output = struo(&link, &["test", "--sandbox", "copied-inputs"]);
            success(&output);
            let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(report["runs"][0]["results"]["summary"]["passed"], 1);
            assert_eq!(
                affected(&link, "greeting/greeting.go"),
                ["go_greeting_test"]
            );
        }
    }
}
