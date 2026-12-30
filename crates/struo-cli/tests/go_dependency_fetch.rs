#![cfg(unix)]

use std::fmt::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[allow(dead_code)]
#[path = "support/tuist_execution.rs"]
mod remote_cache;

const MKZIP: &str = r#"package main

import (
	"archive/zip"
	"os"
	"path/filepath"
)

func main() {
	src, prefix, out := os.Args[1], os.Args[2], os.Args[3]
	file, err := os.Create(out)
	if err != nil {
		panic(err)
	}
	writer := zip.NewWriter(file)
	err = filepath.Walk(src, func(path string, info os.FileInfo, err error) error {
		if err != nil || info.IsDir() {
			return err
		}
		rel, _ := filepath.Rel(src, path)
		entry, err := writer.Create(prefix + "/" + filepath.ToSlash(rel))
		if err != nil {
			return err
		}
		data, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		_, err = entry.Write(data)
		return err
	})
	if err == nil {
		err = writer.Close()
	}
	if err == nil {
		err = file.Close()
	}
	if err != nil {
		panic(err)
	}
}
"#;

fn go() -> Option<PathBuf> {
    let output = Command::new("go").args(["env", "GOROOT"]).output().ok()?;
    output
        .status
        .success()
        .then(|| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()).join("bin/go"))
}

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn go_env<'a>(command: &'a mut Command, scratch: &Path) -> &'a mut Command {
    command
        .env("GOENV", "off")
        .env("GOTOOLCHAIN", "local")
        .env("GOWORK", "off")
        .env("GOSUMDB", "off")
        .env("GOFLAGS", "-modcacherw")
        .env("GOCACHE", scratch.join("gocache"))
        .env("GOMODCACHE", scratch.join("gomodcache"))
}

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    success(&output);
}

fn download_sums(go: &Path, scratch: &Path, workspace: &Path, proxy: &Path, modules: &[&str]) {
    let downloaded = go_env(
        Command::new(go)
            .args(["mod", "download", "-json"])
            .args(modules),
        scratch,
    )
    .current_dir(workspace)
    .env("GOFLAGS", "-modcacherw -mod=mod")
    .env("GOPROXY", format!("file://{}", proxy.display()))
    .output()
    .unwrap();
    success(&downloaded);
    let mut checksums = String::new();
    for module in
        serde_json::Deserializer::from_slice(&downloaded.stdout).into_iter::<serde_json::Value>()
    {
        let module = module.unwrap();
        let path = module["Path"].as_str().unwrap();
        let version = module["Version"].as_str().unwrap();
        write!(
            checksums,
            "{path} {version} {}\n{path} {version}/go.mod {}\n",
            module["Sum"].as_str().unwrap(),
            module["GoModSum"].as_str().unwrap()
        )
        .unwrap();
    }
    write(&workspace.join("go.sum"), &checksums);
}

/// Serves `module@version` from a file-based module proxy, the layout
/// `GOPROXY=file://` reads.
fn publish(
    go: &Path,
    scratch: &Path,
    proxy: &Path,
    module: &str,
    package: &str,
    value: &str,
    requirements: &str,
) {
    let (module, version) = module.split_once('@').unwrap_or((module, "v1.0.0"));
    let source = scratch.join("sources").join(format!("{module}@{version}"));
    let manifest = format!("module {module}\n\ngo 1.16\n{requirements}\n");
    write(&source.join("go.mod"), &manifest);
    write(
        &source.join(format!("{package}.go")),
        &format!("package {package}\n\nfunc Value() string {{ return \"{value}\" }}\n"),
    );
    let versions = proxy.join(module).join("@v");
    std::fs::create_dir_all(&versions).unwrap();
    write(&versions.join("list"), &format!("{version}\n"));
    write(&versions.join(format!("{version}.mod")), &manifest);
    write(
        &versions.join(format!("{version}.info")),
        &format!("{{\"Version\":\"{version}\",\"Time\":\"2026-01-01T00:00:00Z\"}}\n"),
    );
    let tool = scratch.join("mkzip/main.go");
    write(&tool, MKZIP);
    run(go_env(Command::new(go).arg("run").arg(&tool), scratch)
        .arg(&source)
        .arg(format!("{module}@{version}"))
        .arg(versions.join(format!("{version}.zip"))));
}

struct Fixture {
    root: tempfile::TempDir,
    workspace: PathBuf,
    proxy: PathBuf,
}

fn fixture(go: &Path) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let scratch = root.path().join("scratch");
    let proxy = root.path().join("proxy");
    let workspace = root.path().join("workspace");
    publish(
        go,
        &scratch,
        &proxy,
        "example.com/alpha",
        "alpha",
        "alpha",
        "",
    );
    publish(go, &scratch, &proxy, "example.com/beta", "beta", "beta", "");
    write(
        &workspace.join("go.mod"),
        "module example.com/app\n\ngo 1.22\n\nrequire (\n\texample.com/alpha v1.0.0\n\texample.com/beta v1.0.0\n)\n",
    );
    write(
        &workspace.join("greet/greet.go"),
        "package greet\n\nimport \"example.com/alpha\"\n\nfunc Message() string { return \"hello \" + alpha.Value() }\n",
    );
    write(
        &workspace.join("cmd/hello/main.go"),
        "package main\n\nimport (\n\t\"fmt\"\n\n\t\"example.com/app/greet\"\n\t\"example.com/beta\"\n)\n\nfunc main() { fmt.Println(greet.Message() + \" \" + beta.Value()) }\n",
    );
    download_sums(
        go,
        &scratch,
        &workspace,
        &proxy,
        &["example.com/alpha@v1.0.0", "example.com/beta@v1.0.0"],
    );
    write(
        &workspace.join("struo.star"),
        r#"go_workspace(
    name = "go",
    srcs = ["go.mod", "go.sum", "**/*.go"],
)
"#,
    );
    Fixture {
        root,
        workspace,
        proxy,
    }
}

fn struo_command(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
    command
        .current_dir(root)
        .args(["--format", "json"])
        .args(args)
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("XDG_CACHE_HOME", root.join(".xdg-cache"))
        .env(
            "GOMODCACHE",
            root.parent().unwrap().join("scratch/gomodcache"),
        )
        .env(
            "GOPROXY",
            format!("file://{}", root.parent().unwrap().join("proxy").display()),
        )
        .env("GOSUMDB", "off");
    command
}

fn struo(root: &Path, args: &[&str]) -> Output {
    struo_command(root, args).output().unwrap()
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn combined(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn go_metadata_refresh_recovers_answers_whose_content_was_evicted() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let workspace = &fixture.workspace;
    let manifest = |extra: &str| {
        write(
            &workspace.join("struo.star"),
            &format!("go_workspace(name = 'go', srcs = ['go.mod'], resolver_inputs = ['go.mod', 'go.sum'], {extra})\n"),
        );
    };
    manifest("");
    success(&struo(workspace, &["build", "go_greet"]));
    std::fs::remove_dir_all(workspace.join(".xdg-cache/struo/cas/cas")).unwrap();
    std::fs::remove_dir_all(workspace.join(".struo")).unwrap();
    let evicted = struo(workspace, &["build", "go_greet"]);
    assert!(!evicted.status.success());
    assert!(
        combined(&evicted).contains("refresh_identity"),
        "{}",
        combined(&evicted)
    );
    manifest("metadata_refresh = 'second'\n");
    success(&struo(workspace, &["build", "go_greet"]));
    manifest("metadata_refresh = ' '\n");
    assert!(
        combined(&struo(workspace, &["build", "go_greet"])).contains("must not be blank"),
        "a blank identity must be refused"
    );
}

#[test]
fn go_modules_fetch_in_the_graph_and_builds_wait_only_on_their_modules() {
    let Some(go) = go() else {
        eprintln!("skipping: Go toolchain unavailable");
        return;
    };
    let fixture = fixture(&go);
    let workspace = &fixture.workspace;
    let go_sum = std::fs::read_to_string(workspace.join("go.sum")).unwrap();

    let host_source = workspace
        .parent()
        .unwrap()
        .join("scratch/gomodcache/example.com/alpha@v1.0.0/alpha.go");
    std::fs::set_permissions(&host_source, std::fs::Permissions::from_mode(0o644)).unwrap();
    write(
        &host_source,
        "package alpha\nfunc Value() string { return \"poisoned-host-cache\" }\n",
    );
    std::fs::rename(
        fixture.proxy.join("example.com/beta/@v/v1.0.0.zip"),
        fixture.proxy.join("beta-unpublished.zip"),
    )
    .unwrap();
    success(&struo(
        workspace,
        &["build", "--sandbox", "inputs", "go_greet"],
    ));
    assert!(
        !workspace
            .join(".struo/out/go/gomodcache/example.com/beta@v1.0.0")
            .exists(),
        "building Greet must not fetch modules it does not import"
    );
    std::fs::rename(
        fixture.proxy.join("beta-unpublished.zip"),
        fixture.proxy.join("example.com/beta/@v/v1.0.0.zip"),
    )
    .unwrap();

    success(&struo(
        workspace,
        &["build", "--sandbox", "inputs", "go_cmd_hello"],
    ));
    let hello = Command::new(workspace.join(".struo/out/go_cmd_hello/go_cmd_hello"))
        .output()
        .unwrap();
    success(&hello);
    assert_eq!(String::from_utf8_lossy(&hello.stdout), "hello alpha beta\n");
    assert_eq!(
        std::fs::read_to_string(workspace.join("go.sum")).unwrap(),
        go_sum,
        "fetching must not rewrite go.sum"
    );

    std::fs::remove_dir_all(&fixture.proxy).unwrap();
    std::fs::remove_dir_all(workspace.join(".struo/out")).unwrap();
    success(&struo(
        workspace,
        &["build", "--sandbox", "inputs", "go_cmd_hello"],
    ));
    let hello = Command::new(workspace.join(".struo/out/go_cmd_hello/go_cmd_hello"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&hello.stdout), "hello alpha beta\n");
}

#[test]
fn go_module_fetch_rejects_bytes_that_do_not_match_go_sum() {
    let Some(go) = go() else {
        eprintln!("skipping: Go toolchain unavailable");
        return;
    };
    let fixture = fixture(&go);
    let workspace = &fixture.workspace;
    let go_sum = std::fs::read_to_string(workspace.join("go.sum")).unwrap();
    let tampered = go_sum
        .lines()
        .map(|line| {
            if line.starts_with("example.com/alpha v1.0.0 h1:") {
                "example.com/alpha v1.0.0 h1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
                    .to_string()
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(workspace.join("go.sum"), tampered + "\n").unwrap();

    let output = struo(workspace, &["build", "--sandbox", "inputs", "go_greet"]);

    assert!(!output.status.success(), "{}", combined(&output));
    assert!(
        combined(&output).contains("checksum mismatch"),
        "{}",
        combined(&output)
    );
}

#[test]
fn go_dependencies_report_a_module_missing_from_go_sum_with_a_repair() {
    let Some(go) = go() else {
        eprintln!("skipping: Go toolchain unavailable");
        return;
    };
    let fixture = fixture(&go);
    let workspace = &fixture.workspace;
    let go_sum = std::fs::read_to_string(workspace.join("go.sum")).unwrap();
    let without_beta = go_sum
        .lines()
        .filter(|line| !line.starts_with("example.com/beta v1.0.0 h1:"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(workspace.join("go.sum"), without_beta + "\n").unwrap();

    let output = struo(workspace, &["build", "go_cmd_hello"]);

    assert!(!output.status.success(), "{}", combined(&output));
    let text = combined(&output);
    assert!(text.contains("example.com/beta"), "{text}");
    assert!(
        text.contains("go mod download") || text.contains("go mod tidy"),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn go_module_fetch_restores_from_remote_cache_in_another_checkout() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let server = remote_cache::start().await;
    let first = &fixture.workspace;
    let url = &server.url;
    let config = std::fs::read_to_string(first.join("struo.star")).unwrap()
        + &format!("\nuse_infrastructure(cache = {{'provider': 'tuist'}})\ninfrastructure(name = 'tuist', kind = 'tuist', url = '{url}', account = 'acme', project = 'app')\n");
    write(&first.join("struo.star"), &config);
    let second = tempfile::tempdir().unwrap();
    let files = [
        "struo.star",
        "go.mod",
        "go.sum",
        "greet/greet.go",
        "cmd/hello/main.go",
    ];
    for path in files {
        write(
            &second.path().join(path),
            &std::fs::read_to_string(first.join(path)).unwrap(),
        );
    }
    let fetch = |root: &Path, target: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .current_dir(root)
            .args(["--format", "json", "build", "--sandbox", "inputs", target])
            .env("STRUO_CACHE_PROVIDER", "tuist")
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("XDG_CACHE_HOME", root.join(".xdg-cache"))
            .env(
                "GOMODCACHE",
                first.parent().unwrap().join("scratch/gomodcache"),
            )
            .env("GOPROXY", format!("file://{}", fixture.proxy.display()))
            .env("GOSUMDB", "off")
            .env("TUIST_TOKEN", "test-token")
            .env("TUIST_CACHE_ENDPOINT", &server.grpc);
        command.output().unwrap()
    };
    success(&fetch(first, "go_cmd_hello"));
    assert!(!server.service.state.lock().await.uploads.is_empty());
    std::fs::remove_dir_all(&fixture.proxy).unwrap();
    let main = std::fs::read_to_string(second.path().join("cmd/hello/main.go")).unwrap();
    write(
        &second.path().join("cmd/hello/main.go"),
        &main.replace("fmt.Println(", "fmt.Println(\"restored\", "),
    );
    success(&fetch(second.path(), "go_cmd_hello"));
    let output = Command::new(second.path().join(".struo/out/go_cmd_hello/go_cmd_hello"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "restored hello alpha beta\n"
    );
    // The edited build read no module sources, so they are restored only for
    // the target that asks for them.
    let source = second
        .path()
        .join(".struo/out/go/gomodcache/example.com/alpha@v1.0.0/alpha.go");
    assert!(!source.exists());
    success(&fetch(second.path(), "go_module_example.com_alpha-v1.0.0"));
    assert_eq!(
        std::fs::read_to_string(source).unwrap(),
        "package alpha\n\nfunc Value() string { return \"alpha\" }\n"
    );
    assert!(
        !server.service.state.lock().await.batch_reads.is_empty(),
        "second checkout must read the remote CAS"
    );
    assert!(
        server.service.state.lock().await.executed.is_empty(),
        "this tests remote caching, not remote execution"
    );
    let control = tempfile::tempdir().unwrap();
    for path in files {
        write(
            &control.path().join(path),
            &std::fs::read_to_string(second.path().join(path)).unwrap(),
        );
    }
    let output = struo_command(
        control.path(),
        &["build", "--sandbox", "inputs", "go_cmd_hello"],
    )
    .env("GOPROXY", format!("file://{}", fixture.proxy.display()))
    .output()
    .unwrap();
    assert!(
        !output.status.success(),
        "a cold local-only control must fail with the origin absent"
    );
}

#[test]
fn go_fetch_authenticates_supported_hashes_instead_of_trusting_unknown_algorithms() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let sums = std::fs::read_to_string(root.join("go.sum")).unwrap();
    let unknown = sums
        .lines()
        .map(|line| {
            if line.starts_with("example.com/alpha v1.0.0 h1:") {
                "example.com/alpha v1.0.0 h2:anything".to_string()
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    write(&root.join("go.sum"), &unknown);
    let target = "go_greet";
    let output = struo(root, &["build", target]);
    assert!(
        !output.status.success(),
        "unknown hash must not authenticate fetched bytes: {}",
        combined(&output)
    );
    write(
        &root.join("go.sum"),
        &(sums + "example.com/alpha v1.0.0 h2:anything\n"),
    );
    success(&struo(root, &["build", target]));
}

#[test]
fn go_generated_module_targets_remain_directly_selectable() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    success(&struo(
        &fixture.workspace,
        &["build", "go_module_example.com_alpha-v1.0.0"],
    ));
    assert!(fixture
        .workspace
        .join(".struo/out/go/gomodcache/example.com/alpha@v1.0.0/alpha.go")
        .exists());
}

#[test]
fn nested_go_module_tracks_local_replacement_sources_outside_its_package() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let nested = root.join("apps/app");
    std::fs::create_dir_all(&nested).unwrap();
    for path in ["go.mod", "go.sum", "greet", "cmd"] {
        std::fs::rename(root.join(path), nested.join(path)).unwrap();
    }
    write(
        &root.join("struo.star"),
        r#"def app():
    go_workspace(
        name = "go",
        srcs = ["go.mod", "go.sum", "**/*.go"],
    )

directory("apps/app", app)
"#,
    );
    let manifest = std::fs::read_to_string(nested.join("go.mod")).unwrap()
        + "\nreplace example.com/alpha => ../../libs/alpha\n";
    write(&nested.join("go.mod"), &manifest);
    write(
        &root.join("libs/alpha/go.mod"),
        "module example.com/alpha\n\ngo 1.22\n",
    );
    for value in ["local-one", "local-two"] {
        write(
            &root.join("libs/alpha/alpha.go"),
            &format!("package alpha\nfunc Value() string {{ return \"{value}\" }}\n"),
        );
        success(&struo(
            root,
            &["build", "--sandbox", "inputs", "apps/app/go_cmd_hello"],
        ));
        let output = Command::new(root.join(".struo/out/apps/app/go_cmd_hello/go_cmd_hello"))
            .output()
            .unwrap();
        success(&output);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            format!("hello {value} beta\n")
        );
    }
}

#[test]
fn go_graph_absolute_replacements_are_sandboxed_and_track_local_sources() {
    let Some(go) = go() else { return };
    for workspace_mode in [false, true] {
        let fixture = if workspace_mode {
            workspace_fixture(&go)
        } else {
            fixture(&go)
        };
        let root = &fixture.workspace;
        let local = root.join("libs/alpha");
        write(
            &local.join("go.mod"),
            "module example.com/alpha\n\ngo 1.22\n",
        );
        let path = root.join(if workspace_mode { "go.work" } else { "go.mod" });
        let original = std::fs::read_to_string(&path).unwrap();
        let manifest = format!(
            "{original}\nreplace example.com/alpha => {}\n",
            local.display()
        );
        let manifest = if workspace_mode {
            manifest.replace(" ./peer\n", &format!(" {}\n", root.join("peer").display()))
        } else {
            manifest
        };
        write(&path, &manifest);
        for value in ["absolute-one", "absolute-two"] {
            write(
                &local.join("alpha.go"),
                &format!("package alpha\nfunc Value() string {{ return \"{value}\" }}\n"),
            );
            success(&struo(
                root,
                &["build", "--sandbox", "inputs", "go_cmd_hello"],
            ));
            let output = Command::new(root.join(".struo/out/go_cmd_hello/go_cmd_hello"))
                .output()
                .unwrap();
            success(&output);
            let peer = if workspace_mode { " peer-one" } else { "" };
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                format!("hello {value}{peer} beta\n")
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), manifest);
        }
        let outside = fixture.root.path().join("outside");
        write(
            &outside.join("go.mod"),
            "module example.com/alpha\n\ngo 1.22\n",
        );
        write(
            &outside.join("alpha.go"),
            "package alpha\nfunc Value() string { return \"escaped\" }\n",
        );
        write(
            &path,
            &manifest.replace(&local.display().to_string(), &outside.display().to_string()),
        );
        let output = struo(root, &["build", "--sandbox", "inputs", "go_cmd_hello"]);
        assert!(!output.status.success(), "{}", combined(&output));
        assert!(
            combined(&output).contains("escapes the workspace"),
            "{}",
            combined(&output)
        );
        let alias = root.join("alias");
        std::os::unix::fs::symlink(&outside, &alias).unwrap();
        write(
            &path,
            &manifest.replace(&local.display().to_string(), &alias.display().to_string()),
        );
        let output = struo(root, &["build", "--sandbox", "inputs", "go_cmd_hello"]);
        assert!(!output.status.success(), "{}", combined(&output));
        assert!(
            combined(&output).contains("outside the Struo workspace"),
            "{}",
            combined(&output)
        );
        write(&path, &manifest);
        std::fs::remove_file(local.join("go.mod")).unwrap();
        std::os::unix::fs::symlink(outside.join("go.mod"), local.join("go.mod")).unwrap();
        let output = struo(
            root,
            &[
                "build",
                "--sandbox",
                "inputs",
                "go-ready-go_metadata_local_x58_libs_x47_alpha-proxy-0",
            ],
        );
        assert!(!output.status.success(), "{}", combined(&output));
        assert!(
            combined(&output).contains("Go local replacement manifest"),
            "{}",
            combined(&output)
        );
    }
}

#[test]
fn go_build_has_metadata_for_nonselected_versions_without_fetching_their_sources() {
    let Some(go) = go() else { return };
    let root = tempfile::tempdir().unwrap();
    let scratch = root.path().join("scratch");
    let proxy = root.path().join("proxy");
    let workspace = root.path().join("workspace");
    publish(
        &go,
        &scratch,
        &proxy,
        "example.com/metalpha",
        "metalpha",
        "alpha",
        "require example.com/metbeta v1.0.0",
    );
    publish(
        &go,
        &scratch,
        &proxy,
        "example.com/metbeta",
        "metbeta",
        "old",
        "",
    );
    publish(
        &go,
        &scratch,
        &proxy,
        "example.com/metbeta@v1.1.0",
        "metbeta",
        "selected",
        "",
    );
    write(
        &workspace.join("go.mod"),
        "module example.com/metapp\n\ngo 1.16\nrequire (\n example.com/metalpha v1.0.0\n example.com/metbeta v1.1.0\n)\n",
    );
    write(
        &workspace.join("main.go"),
        "package main\nimport (\"fmt\"; \"example.com/metalpha\"; \"example.com/metbeta\")\nfunc main() { fmt.Println(metalpha.Value(), metbeta.Value()) }\n",
    );
    run(go_env(Command::new(&go).args(["mod", "tidy"]), &scratch)
        .current_dir(&workspace)
        .env("GOPROXY", format!("file://{}", proxy.display())));
    write(
        &workspace.join("struo.star"),
        r#"go_workspace(
    name = "go",
    srcs = ["go.mod", "go.sum", "**/*.go"],
)
"#,
    );
    std::fs::remove_file(proxy.join("example.com/metbeta/@v/v1.0.0.zip")).unwrap();
    success(&struo(
        &workspace,
        &["build", "--sandbox", "inputs", "go_metapp"],
    ));
    let output = Command::new(workspace.join(".struo/out/go_metapp/go_metapp"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "alpha selected\n");
}

#[test]
fn go_fetch_honors_download_policy_saved_in_goenv() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let config = fixture.root.path().join("goenv");
    write(
        &config,
        &format!("GOPROXY=file://{}\nGOSUMDB=off\n", fixture.proxy.display()),
    );
    let output = struo_command(
        &fixture.workspace,
        &["build", "--sandbox", "inputs", "go_greet"],
    )
    .env_remove("GOPROXY")
    .env_remove("GOSUMDB")
    .env("GOENV", config)
    .env("HTTPS_PROXY", "http://127.0.0.1:9")
    .output()
    .unwrap();
    success(&output);
    assert!(fixture
        .workspace
        .join(".struo/out/go/gomodcache/example.com/alpha@v1.0.0/alpha.go")
        .exists());
}

#[test]
fn go_fetch_refuses_version_control_transport_with_warm_discovery_cache() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let scratch = fixture.root.path().join("scratch");
    let module = "github.com/struo-policy/alpha";
    publish(
        &go,
        &scratch,
        &fixture.proxy,
        module,
        "alpha",
        "replacement",
        "",
    );
    run(go_env(
        Command::new(&go).args(["mod", "download", &format!("{module}@v1.0.0")]),
        &scratch,
    )
    .current_dir(&fixture.workspace)
    .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
    let manifest = std::fs::read_to_string(fixture.workspace.join("go.mod")).unwrap()
        + &format!("\nreplace example.com/alpha => {module} v1.0.0\n");
    write(&fixture.workspace.join("go.mod"), &manifest);
    run(go_env(Command::new(&go).args(["mod", "tidy"]), &scratch)
        .current_dir(&fixture.workspace)
        .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
    let output = struo_command(
        &fixture.workspace,
        &["build", "--sandbox", "inputs", "go_greet"],
    )
    .env("GONOPROXY", "github.com/struo-policy/*")
    .env("GOVCS", "*:off")
    .env("HTTPS_PROXY", "http://127.0.0.1:9")
    .output()
    .unwrap();
    assert!(
        !output.status.success(),
        "a module GONOPROXY sends to version control must not come from a warm cache"
    );
    assert!(
        combined(&output).contains("go_metadata_transport_unsupported"),
        "{}",
        combined(&output)
    );
    success(&struo(
        &fixture.workspace,
        &["build", "--sandbox", "inputs", "go_cmd_hello"],
    ));
    let output = Command::new(
        fixture
            .workspace
            .join(".struo/out/go_cmd_hello/go_cmd_hello"),
    )
    .output()
    .unwrap();
    success(&output);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "hello replacement beta\n"
    );
}

#[test]
fn go_fetch_rejects_proxy_credentials_without_echoing_them() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    for (variable, value) in [
        (
            "GOPROXY",
            "https://private-user:sentinel-secret@proxy.invalid",
        ),
        (
            "HTTPS_PROXY",
            "https://private-user:sentinel-secret@proxy.invalid",
        ),
        ("HTTPS_PROXY", "private-user:sentinel-secret@proxy.invalid"),
    ] {
        let output = struo_command(
            &fixture.workspace,
            &["build", "--sandbox", "inputs", "go_greet"],
        )
        .env(variable, value)
        .output()
        .unwrap();
        assert!(
            !output.status.success(),
            "credential-bearing URLs must not enter action declarations"
        );
        let text = combined(&output);
        assert!(text.contains("credential-bearing proxy URL"), "{text}");
        assert!(!text.contains("sentinel-secret"), "{text}");
        assert!(!text.contains("private-user"), "{text}");
        for entry in walkdir::WalkDir::new(fixture.workspace.join(".struo")) {
            let entry = entry.unwrap();
            if entry.file_type().is_file() {
                let bytes = std::fs::read(entry.path()).unwrap();
                assert!(
                    !bytes
                        .windows(b"sentinel-secret".len())
                        .any(|part| part == b"sentinel-secret"),
                    "persisted credentials at {}",
                    entry.path().display()
                );
            }
        }
    }
}

fn workspace_fixture(go: &Path) -> Fixture {
    let fixture = fixture(go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    publish(
        go,
        &scratch,
        &fixture.proxy,
        "example.com/alpha@v1.1.0",
        "alpha",
        "upgraded",
        "",
    );
    publish(
        go,
        &scratch,
        &fixture.proxy,
        "example.com/requirements@v1.1.0",
        "requirements",
        "unused",
        "",
    );
    let manifest = std::fs::read_to_string(root.join("go.mod")).unwrap()
        + "\nrequire example.com/requirements v1.0.0\n";
    write(&root.join("go.mod"), &manifest);
    write(
        &root.join("peer/go.mod"),
        "module example.com/peer\n\ngo 1.22\nrequire example.com/requirements v1.1.0\n",
    );
    write(
        &root.join("testdata/requirements/go.mod"),
        "module example.com/requirements\n\ngo 1.22\nrequire example.com/alpha v1.1.0\n",
    );
    write(
        &root.join("go.work"),
        "go 1.22\n\nuse (\n .\n ./peer\n)\nreplace example.com/requirements v1.0.0 => ./testdata/requirements\n",
    );
    write(
        &root.join("peer/peer.go"),
        "package peer\nfunc Value() string { return \"peer-one\" }\n",
    );
    write(
        &root.join("greet/greet.go"),
        "package greet\nimport (\"example.com/alpha\"; \"example.com/peer\")\nfunc Message() string { return \"hello \" + alpha.Value() + \" \" + peer.Value() }\n",
    );
    write(
        &root.join("greet/greet_test.go"),
        "package greet\nimport \"testing\"\nfunc TestMessage(t *testing.T) { if Message() == \"\" { t.Fatal(\"empty\") } }\n",
    );
    run(go_env(
        Command::new(go).args(["mod", "download", "example.com/alpha@v1.1.0"]),
        &scratch,
    )
    .current_dir(root.join("peer"))
    .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
    run(
        go_env(Command::new(go).args(["list", "-deps", "./..."]), &scratch)
            .current_dir(root)
            .env("GOWORK", root.join("go.work"))
            .env("GOPROXY", format!("file://{}", fixture.proxy.display())),
    );
    fixture
}

#[test]
fn go_workspace_uses_native_mvs_and_tracks_other_use_module_sources() {
    let Some(go) = go() else { return };
    let fixture = workspace_fixture(&go);
    let root = &fixture.workspace;
    let manifests = [
        "go.mod",
        "go.sum",
        "go.work",
        "go.work.sum",
        "peer/go.mod",
        "peer/go.sum",
        "testdata/requirements/go.mod",
    ]
    .map(|path| (path, std::fs::read(root.join(path)).ok()));
    for value in ["peer-one", "peer-two"] {
        write(
            &root.join("peer/peer.go"),
            &format!("package peer\nfunc Value() string {{ return \"{value}\" }}\n"),
        );
        success(&struo(
            root,
            &["build", "--sandbox", "inputs", "go_cmd_hello"],
        ));
        let output = Command::new(root.join(".struo/out/go_cmd_hello/go_cmd_hello"))
            .output()
            .unwrap();
        success(&output);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            format!("hello upgraded {value} beta\n")
        );
    }
    let output = struo(
        root,
        &["query", "affected-tests", "--changed-path", "peer/peer.go"],
    );
    assert!(!output.status.success(), "{}", combined(&output));
    assert!(
        combined(&output).contains("deferred_graph_incomplete"),
        "{}",
        combined(&output)
    );
    success(&struo(root, &["test", "--sandbox", "inputs"]));
    let output = struo(
        root,
        &["query", "affected-tests", "--changed-path", "peer/peer.go"],
    );
    success(&output);
    let tests: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        tests
            .as_array()
            .unwrap()
            .iter()
            .any(|test| test["id"] == "go_greet_test"),
        "{tests}"
    );
    let output = struo(
        root,
        &[
            "query",
            "affected-tests",
            "--changed-path",
            "testdata/requirements/go.mod",
        ],
    );
    success(&output);
    let tests: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        tests
            .as_array()
            .unwrap()
            .iter()
            .any(|test| test["id"] == "go_greet_test"),
        "{tests}"
    );
    for (path, bytes) in manifests {
        let output = struo(root, &["query", "affected-tests", "--changed-path", path]);
        success(&output);
        let tests: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(
            tests
                .as_array()
                .unwrap()
                .iter()
                .any(|test| test["id"] == "go_greet_test"),
            "{path}: {tests}"
        );
        assert_eq!(
            std::fs::read(root.join(path)).ok(),
            bytes,
            "build must preserve {path}"
        );
    }
}

#[test]
fn go_test_normalizes_its_declared_runtime_directory() {
    let Some(_go) = go() else { return };
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    write(
        &root.join("go.mod"),
        "module example.com/runtime\n\ngo 1.22\n",
    );
    write(
        &root.join("fixtures/position_test.go"),
        "package fixtures\nimport (\"os\"; \"path/filepath\"; \"testing\")\nfunc TestDirectory(t *testing.T) { cwd, err := os.Getwd(); if err != nil || filepath.Base(cwd) != \"fixtures\" { t.Fatalf(\"unexpected working directory %q: %v\", cwd, err) } }\n",
    );
    std::fs::create_dir(root.join("sub")).unwrap();
    write(
        &root.join("struo.star"),
        r#"go_test(
    name = "check",
    srcs = ["fixtures/*_test.go"],
    mod_mode = "readonly",
    package = "./fixtures",
    rundir = "sub/../fixtures",
)
"#,
    );
    success(&struo(root, &["test", "--sandbox", "inputs", "check"]));
}

#[test]
fn go_workspace_reloads_graph_manifests_and_honors_workspace_vendor_and_replacements() {
    let Some(go) = go() else { return };
    let fixture = workspace_fixture(&go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    success(&struo(
        root,
        &["build", "--sandbox", "inputs", "go_cmd_hello"],
    ));
    publish(
        &go,
        &scratch,
        &fixture.proxy,
        "example.com/alpha@v1.2.0",
        "alpha",
        "graph-updated",
        "",
    );
    write(
        &root.join("testdata/requirements/go.mod"),
        "module example.com/requirements\n\ngo 1.22\nrequire example.com/alpha v1.2.0\n",
    );
    download_sums(
        &go,
        &scratch,
        &root.join("peer"),
        &fixture.proxy,
        &["example.com/alpha@v1.1.0", "example.com/alpha@v1.2.0"],
    );
    let sums = std::fs::read(root.join("peer/go.sum")).unwrap();
    success(&struo(
        root,
        &["build", "--sandbox", "inputs", "go_cmd_hello"],
    ));
    assert_eq!(std::fs::read(root.join("peer/go.sum")).unwrap(), sums);
    let output = Command::new(root.join(".struo/out/go_cmd_hello/go_cmd_hello"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "hello graph-updated peer-one beta\n"
    );
    write(
        &root.join("leaf/leaf.go"),
        "package leaf\nfunc Value() string { return \"leaf\" }\n",
    );
    write(
        &root.join("peer/peer.go"),
        "package peer\nimport \"example.com/app/leaf\"\nfunc Value() string { return \"peer-two-\" + leaf.Value() }\n",
    );
    let manifest = std::fs::read_to_string(root.join("go.mod")).unwrap()
        + "\nreplace example.com/alpha => ./testdata/not-selected\n";
    write(&root.join("go.mod"), &manifest);
    write(
        &root.join("testdata/override/go.mod"),
        "module example.com/alpha\n\ngo 1.22\n",
    );
    write(
        &root.join("testdata/override/alpha.go"),
        "package alpha\nfunc Value() string { return \"workspace-replaced\" }\n",
    );
    let work = std::fs::read_to_string(root.join("go.work")).unwrap()
        + "\nreplace example.com/alpha => ./testdata/override\n";
    write(&root.join("go.work"), &work);
    success(&struo(
        root,
        &["build", "--sandbox", "inputs", "go_cmd_hello"],
    ));
    let output = Command::new(root.join(".struo/out/go_cmd_hello/go_cmd_hello"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "hello workspace-replaced peer-two-leaf beta\n"
    );

    run(go_env(Command::new(&go).args(["work", "vendor"]), &scratch)
        .current_dir(root)
        .env("GOWORK", root.join("go.work"))
        .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
    for path in ["go.sum", "peer/go.sum", "go.work.sum"] {
        let path = root.join(path);
        if path.exists() {
            std::fs::remove_file(path).unwrap();
        }
    }
    std::fs::remove_dir_all(&fixture.proxy).unwrap();
    std::fs::remove_dir_all(scratch.join("gomodcache")).unwrap();
    success(&struo(
        root,
        &["build", "--sandbox", "inputs", "go_cmd_hello"],
    ));
    let output = Command::new(root.join(".struo/out/go_cmd_hello/go_cmd_hello"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "hello workspace-replaced peer-two-leaf beta\n"
    );
}

#[test]
fn go_pruned_local_replacements_do_not_require_unused_directories() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    write(
        &root.join("testdata/alpha/go.mod"),
        "module example.com/alpha\n\ngo 1.22\nrequire example.com/unused v1.0.0\n",
    );
    write(
        &root.join("testdata/alpha/alpha.go"),
        "package alpha\nfunc Value() string { return \"local\" }\n",
    );
    let manifest = std::fs::read_to_string(root.join("go.mod")).unwrap()
        + "\nreplace example.com/alpha => ./testdata/alpha\nreplace example.com/unused v1.0.0 => ./testdata/not-present\n";
    write(&root.join("go.mod"), &manifest);
    write(
        &fixture.root.path().join("unused-outside/go.mod"),
        "module example.com/unused\n\ngo 1.22\n",
    );
    let binary_manifest = root.join("testdata/binary/go.mod");
    std::fs::create_dir_all(binary_manifest.parent().unwrap()).unwrap();
    std::fs::write(&binary_manifest, [0xff, 0xfe]).unwrap();
    for workspace in [false, true] {
        if workspace {
            write(&root.join("go.work"), "go 1.22\nuse .\n");
        }
        let work = if workspace {
            root.join("go.work")
        } else {
            PathBuf::from("off")
        };
        for replacement in [
            "./testdata/not-present",
            "../unused-outside",
            "./testdata/binary",
        ] {
            write(
                &root.join("go.mod"),
                &manifest.replace("./testdata/not-present", replacement),
            );
            run(
                go_env(Command::new(&go).args(["list", "-deps", "./..."]), &scratch)
                    .current_dir(root)
                    .env("GOWORK", &work),
            );
            run(go_env(Command::new(&go).args(["mod", "graph"]), &scratch)
                .current_dir(root)
                .env("GOWORK", &work));
            success(&struo(
                root,
                &["build", "--sandbox", "inputs", "go_cmd_hello"],
            ));
            let output = Command::new(root.join(".struo/out/go_cmd_hello/go_cmd_hello"))
                .output()
                .unwrap();
            success(&output);
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                "hello local beta\n"
            );
        }
    }
}

#[test]
fn go_workspace_rejects_external_manifests_through_traversal_or_symlinks() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let outside = fixture.root.path().join("outside");
    write(&outside.join("go.work"), "go 1.22\nuse ../workspace\n");
    write(
        &outside.join("go.mod"),
        "module example.com/outside\n\ngo 1.22\n",
    );
    std::os::unix::fs::symlink(outside.join("go.work"), root.join("linked.work")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("linked-member")).unwrap();
    write(
        &root.join("go.work"),
        "go 1.22\nuse (\n .\n ./linked-member\n)\n",
    );
    for work in [
        root.join("../outside/go.work"),
        root.join("linked.work"),
        root.join("go.work"),
    ] {
        let output = struo_command(root, &["build", "go_greet"])
            .env("GOWORK", work)
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "external manifests must fail discovery"
        );
        assert!(
            combined(&output).contains("go_path_outside_workspace"),
            "{}",
            combined(&output)
        );
    }
}

#[test]
fn go_graph_vendor_discovery_is_offline_and_tracks_native_consistency_and_sources() {
    let Some(go) = go() else { return };
    for workspace_mode in [false, true] {
        let fixture = if workspace_mode {
            workspace_fixture(&go)
        } else {
            fixture(&go)
        };
        let root = &fixture.workspace;
        let scratch = fixture.root.path().join("scratch");
        run(go_env(
            Command::new(&go).args(if workspace_mode {
                ["work", "vendor"]
            } else {
                ["mod", "vendor"]
            }),
            &scratch,
        )
        .current_dir(root)
        .env(
            "GOWORK",
            if workspace_mode {
                root.join("go.work").display().to_string()
            } else {
                "off".to_string()
            },
        )
        .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
        for file in ["go.sum", "peer/go.sum", "go.work.sum"] {
            let file = root.join(file);
            if file.exists() {
                std::fs::remove_file(file).unwrap();
            }
        }
        std::fs::remove_dir_all(&fixture.proxy).unwrap();
        std::fs::remove_dir_all(scratch.join("gomodcache")).unwrap();
        let wrapper = fixture.root.path().join("go");
        write(
            &wrapper,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = mod ]; then exit 91; fi\nif [ \"$1\" = list ]; then\n case \" $* \" in *' -deps '*' ./... '*) exit 92 ;; esac\nfi\nexec '{}' \"$@\"\n",
                go.display()
            ),
        );
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let manifest = std::fs::read_to_string(root.join("struo.star"))
            .unwrap()
            .replace(
                "name = \"go\",",
                &format!("name = \"go\",\n    go = \"{}\",", wrapper.display()),
            );
        write(
            &root.join("struo.star"),
            &manifest.replace("\"go.sum\", ", ""),
        );
        let go_mod = std::fs::read(root.join("go.mod")).unwrap();
        for value in ["vendor-one", "vendor-two"] {
            write(
                &root.join("vendor/example.com/alpha/alpha.go"),
                &format!("package alpha\nfunc Value() string {{ return \"{value}\" }}\n"),
            );
            success(&struo(
                root,
                &["build", "--sandbox", "inputs", "go_cmd_hello"],
            ));
            let output = Command::new(root.join(".struo/out/go_cmd_hello/go_cmd_hello"))
                .output()
                .unwrap();
            success(&output);
            let peer = if workspace_mode { " peer-one" } else { "" };
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                format!("hello {value}{peer} beta\n")
            );
        }
        assert_eq!(std::fs::read(root.join("go.mod")).unwrap(), go_mod);
        success(&struo(root, &["build", "--sandbox", "inputs", "go"]));
        let resolution: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.join(".struo/out/go-ready/resolution.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(resolution["selected"]["example.com/beta"], "v1.0.0");
        if workspace_mode {
            assert_eq!(resolution["selected"]["example.com/requirements"], "v1.1.0");
        }
        let modules = std::fs::read_to_string(root.join("vendor/modules.txt")).unwrap();
        write(
            &root.join("vendor/modules.txt"),
            &modules.replace("example.com/alpha v1.", "example.com/alpha v9."),
        );
        let output = struo(root, &["build", "--sandbox", "inputs", "go_cmd_hello"]);
        assert!(!output.status.success(), "{}", combined(&output));
        assert!(
            combined(&output).contains("go_vendor_inconsistent"),
            "{}",
            combined(&output)
        );
    }
}

#[test]
fn go_graph_vendor_mode_matches_native_go_and_requires_a_vendor_manifest() {
    let Some(go) = go() else { return };
    for (language, marker, recorded) in [
        ("1.13", "", true),
        ("1.22", "## workspace\n", true),
        ("1.22", "", false),
    ] {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().join("workspace");
        let manifest = if recorded {
            format!(
                "module example.com/app\n\ngo {language}\nrequire example.com/dep v1.0.0\nreplace example.com/dep => ./local\n"
            )
        } else {
            format!("module example.com/app\n\ngo {language}\n")
        };
        write(&root.join("go.mod"), &manifest);
        write(
            &root.join("main.go"),
            "package main\nimport (\"fmt\"; \"example.com/dep\")\nfunc main() { fmt.Println(dep.Value()) }\n",
        );
        write(
            &root.join("local/go.mod"),
            &format!("module example.com/dep\n\ngo {language}\n"),
        );
        write(
            &root.join("local/dep.go"),
            "package dep\nfunc Value() string { return \"local\" }\n",
        );
        if recorded {
            write(
                &root.join("vendor/modules.txt"),
                &format!(
                    "{marker}# example.com/dep v1.0.0 => ./local\n## explicit\nexample.com/dep\n# example.com/dep => ./local\n"
                ),
            );
        }
        write(
            &root.join("struo.star"),
            r#"go_workspace(
    name = "go",
    srcs = ["go.mod", "**/*.go"],
)
"#,
        );
        for value in ["vendor-one", "vendor-two"] {
            write(
                &root.join("vendor/example.com/dep/dep.go"),
                &format!("package dep\nfunc Value() string {{ return \"{value}\" }}\n"),
            );
            let native = go_env(
                Command::new(&go).args(["run", "."]),
                &fixture.path().join("scratch"),
            )
            .current_dir(&root)
            .env("GOFLAGS", "")
            .env("GOPROXY", "off")
            .output()
            .unwrap();
            success(&native);
            let expected = if recorded { "local" } else { value };
            assert_eq!(
                String::from_utf8_lossy(&native.stdout),
                format!("{expected}\n")
            );
            let build = struo(&root, &["build", "--sandbox", "inputs", "go_app"]);
            if !recorded {
                assert!(!build.status.success(), "{}", combined(&build));
                assert!(
                    combined(&build).contains("Go vendor/modules.txt is missing"),
                    "{}",
                    combined(&build)
                );
                continue;
            }
            success(&build);
            let output = Command::new(root.join(".struo/out/go_app/go_app"))
                .output()
                .unwrap();
            success(&output);
            assert_eq!(output.stdout, native.stdout);
        }
    }
}

#[cfg(target_os = "linux")]
fn configuration_fixture(go: &Path) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("workspace");
    let installation = fixture.path().join("sdk");
    std::fs::create_dir_all(installation.join("bin")).unwrap();
    let installation = installation.canonicalize().unwrap();
    // A concurrent test could fork while this process has the copy open for
    // writing, and running it would then fail as busy, so another one copies it.
    run(Command::new("cp").arg(go).arg(installation.join("bin/go")));
    for entry in std::fs::read_dir(go.parent().unwrap().parent().unwrap()).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() != "bin" && entry.file_name() != "go.env" {
            std::os::unix::fs::symlink(entry.path(), installation.join(entry.file_name())).unwrap();
        }
    }
    write(&root.join("go.mod"), "module example.com/app\n\ngo 1.22\n");
    write(
        &root.join("pure.go"),
        "//go:build !cgo\n\npackage main\nimport \"fmt\"\nfunc main() { fmt.Println(\"pure\") }\n",
    );
    write(
        &root.join("cgo.go"),
        "//go:build cgo\n\npackage main\nimport \"fmt\"\nfunc main() { fmt.Println(\"cgo\") }\n",
    );
    write(
        &root.join("struo.star"),
        r#"go_workspace(
    name = "go",
    srcs = ["go.mod", "*.go"],
)
"#,
    );
    (fixture, root, installation)
}

#[cfg(target_os = "linux")]
#[test]
fn go_sdk_source_changes_invalidate_cached_builds_without_driver_changes() {
    let Some(go) = go() else { return };
    let (fixture, root, installation) = configuration_fixture(&go);
    std::fs::remove_file(installation.join("src")).unwrap();
    run(Command::new("cp")
        .arg("-R")
        .arg(go.parent().unwrap().parent().unwrap().join("src"))
        .arg(installation.join("src")));
    std::fs::remove_file(root.join("pure.go")).unwrap();
    std::fs::remove_file(root.join("cgo.go")).unwrap();
    write(
        &root.join("main.go"),
        "package main\nimport (\"fmt\"; \"struosdk\")\nfunc main() { fmt.Println(struosdk.Value) }\n",
    );
    let scratch = fixture.path().join("scratch");
    for (iteration, value) in ["first-sdk", "second-sdk", "second-sdk"]
        .into_iter()
        .enumerate()
    {
        write(
            &installation.join("src/struosdk/value.go"),
            &format!("package struosdk\nconst Value = {value:?}\n"),
        );
        let native = go_env(
            Command::new(installation.join("bin/go")).args(["run", "."]),
            &scratch,
        )
        .current_dir(&root)
        .env("GOROOT", &installation)
        .env("CGO_ENABLED", "0")
        .output()
        .unwrap();
        success(&native);
        let build = struo_command(&root, &["build", "--sandbox", "inputs", "go_app"])
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    installation.join("bin").display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            )
            .env("GOROOT", &installation)
            .env("GOENV", "off")
            .env("CGO_ENABLED", "0")
            .output()
            .unwrap();
        success(&build);
        let executed = Command::new(root.join(".struo/out/go_app/go_app"))
            .output()
            .unwrap();
        success(&executed);
        assert_eq!(
            String::from_utf8_lossy(&native.stdout),
            format!("{value}\n")
        );
        assert_eq!(
            executed.stdout, native.stdout,
            "SDK source edits must invalidate cached builds"
        );
        if iteration == 2 {
            let record = String::from_utf8_lossy(&build.stdout)
                .lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .find(|record| record["target"] == "go_app")
                .unwrap();
            assert_eq!(
                record["cache"], "hit",
                "unchanged SDK builds remain cacheable"
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn go_configuration_preserves_native_installation_and_user_duplicate_precedence() {
    let Some(go) = go() else { return };
    let (fixture, root, installation) = configuration_fixture(&go);
    write(
        &installation.join("go.env"),
        "CGO_ENABLED=0\nCGO_ENABLED=1\n",
    );
    let telemetry = fixture.path().join("telemetry");
    write(&telemetry.join("mode"), "off\n");
    let user = fixture.path().join("user.env");
    write(&user, "CGO_ENABLED=0\nCGO_ENABLED=1\n");
    for (config, explicit_root, expected_cgo, expected_output) in [
        (Path::new("off"), true, "0\n", "pure\n"),
        (user.as_path(), true, "1\n", "cgo\n"),
        (Path::new("off"), false, "0\n", "pure\n"),
    ] {
        let configure = |command: &mut Command| {
            command
                .env(
                    "PATH",
                    format!(
                        "{}:{}",
                        installation.join("bin").display(),
                        std::env::var("PATH").unwrap_or_default()
                    ),
                )
                .env(
                    "GOROOT",
                    if explicit_root {
                        installation.as_path()
                    } else {
                        Path::new("")
                    },
                )
                .env("GOENV", config)
                .env("GOTOOLCHAIN", "local")
                .env("GOWORK", "off")
                .env("GOOS", "")
                .env("GOARCH", "")
                .env("GO_TELEMETRY_CHILD", "2")
                .env("GOFLAGS", " ")
                .env("GOFIPS140", "off")
                .env("GODEBUG", "")
                .env("TEST_TELEMETRY_DIR", &telemetry)
                .env_remove("CGO_ENABLED");
        };
        let mut native = Command::new(installation.join("bin/go"));
        native.args(["env", "CGO_ENABLED"]);
        configure(&mut native);
        let native = native.output().unwrap();
        success(&native);
        assert_eq!(String::from_utf8_lossy(&native.stdout), expected_cgo);
        let mut build = struo_command(&root, &["build", "--sandbox", "inputs", "go_app"]);
        configure(&mut build);
        success(&build.output().unwrap());
        let output = Command::new(root.join(".struo/out/go_app/go_app"))
            .output()
            .unwrap();
        success(&output);
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected_output);
        let mut query = struo_command(
            &root,
            &["query", "affected-tests", "--changed-path", "pure.go"],
        );
        configure(&mut query);
        success(&query.output().unwrap());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn go_configuration_rejects_stale_default_compiler_availability() {
    let Some(go) = go() else { return };
    let (fixture, root, installation) = configuration_fixture(&go);
    let telemetry = fixture.path().join("telemetry");
    write(&telemetry.join("mode"), "off\n");
    let user = fixture.path().join("user.env");
    write(&installation.join("go.env"), "GOOS=darwin\n");
    write(&user, "GOOS=linux\n");
    let compilers = fixture.path().join("compilers");
    for name in ["clang", "gcc"] {
        write(&compilers.join(name), "#!/bin/sh\nexit 99\n");
        std::fs::set_permissions(compilers.join(name), std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }
    for name in ["cc", "c++"] {
        let compiler = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|directory| directory.join(name))
            .find(|path| path.is_file())
            .unwrap()
            .canonicalize()
            .unwrap();
        std::os::unix::fs::symlink(compiler, compilers.join(name)).unwrap();
    }
    let configure = |command: &mut Command| {
        command
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    compilers.display(),
                    installation.join("bin").display()
                ),
            )
            .env("GOROOT", &installation)
            .env("GOENV", &user)
            .env("GOTOOLCHAIN", "local")
            .env("GOFLAGS", " ")
            .env("GOFIPS140", "off")
            .env("GOWORK", "off")
            .env("GOOS", "")
            .env("GOARCH", "")
            .env("GO_TELEMETRY_CHILD", "2")
            .env("TEST_TELEMETRY_DIR", &telemetry)
            .env("GODEBUG", "")
            .env_remove("CGO_ENABLED")
            .env_remove("CC");
    };
    let native_cgo = || {
        let mut command = Command::new(installation.join("bin/go"));
        command.args(["env", "CGO_ENABLED"]);
        configure(&mut command);
        let output = command.output().unwrap();
        success(&output);
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(native_cgo(), "1\n");
    let mut build = struo_command(&root, &["build", "--sandbox", "inputs", "go_app"]);
    configure(&mut build);
    success(&build.output().unwrap());
    let query = || {
        let mut command = struo_command(
            &root,
            &["query", "affected-tests", "--changed-path", "cgo.go"],
        );
        configure(&mut command);
        command.output().unwrap()
    };
    success(&query());
    std::fs::remove_file(compilers.join("gcc")).unwrap();
    assert_eq!(native_cgo(), "0\n");
    let stale = query();
    assert!(!stale.status.success());
    assert!(combined(&stale).contains("deferred_graph_incomplete"));
}

#[test]
fn go_import_free_legacy_module_resolves_unused_requirements_from_an_empty_cache() {
    let Some(go) = go() else { return };
    let installation = go.parent().unwrap().parent().unwrap();
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    std::fs::remove_dir_all(root.join("cmd")).unwrap();
    std::fs::remove_dir_all(root.join("greet")).unwrap();
    write(
        &root.join("go.mod"),
        "module example.com/app\n\ngo 1.13\n\nrequire example.com/alpha v1.0.0\n",
    );
    write(&root.join("main.go"), "package main\nfunc main() {}\n");
    std::fs::remove_dir_all(fixture.root.path().join("scratch/gomodcache")).unwrap();
    std::fs::remove_file(fixture.proxy.join("example.com/alpha/@v/v1.0.0.zip")).unwrap();
    let config = fixture.root.path().join("bootstrap.env");
    write(&config, "GOTOOLCHAIN=go1.999.0\n");
    let telemetry = fixture.root.path().join("telemetry");
    write(&telemetry.join("mode"), "on\n");
    let before = std::fs::read(root.join("go.mod")).unwrap();
    success(
        &struo_command(root, &["build", "--sandbox", "inputs", "go_app"])
            .env("CGO_ENABLED", "0")
            .env("CC", "struo-absent-c-compiler")
            .env("GOENV", &config)
            .env("GOROOT", installation)
            .env("GOFLAGS", "")
            .env("GO_TELEMETRY_CHILD", "2")
            .env("TEST_TELEMETRY_DIR", &telemetry)
            .output()
            .unwrap(),
    );
    assert!(root.join(".struo/out/go_app/go_app").is_file());
    assert_eq!(std::fs::read(root.join("go.mod")).unwrap(), before);
    let query = || {
        struo_command(
            root,
            &["query", "affected-tests", "--changed-path", "main.go"],
        )
        .env("CGO_ENABLED", "0")
        .env("CC", "struo-absent-c-compiler")
        .env("GOENV", &config)
        .env("GOROOT", installation)
        .env("GOFLAGS", "")
        .env("GO_TELEMETRY_CHILD", "2")
        .env("TEST_TELEMETRY_DIR", &telemetry)
        .output()
        .unwrap()
    };
    success(&query());
    assert_eq!(
        std::fs::read_to_string(telemetry.join("mode")).unwrap(),
        "on\n"
    );
    write(&config, "GOFLAGS=-changed-bootstrap-policy\n");
    let stale = query();
    assert!(!stale.status.success());
    assert!(
        combined(&stale).contains("go_setting_unsupported"),
        "{}",
        combined(&stale)
    );
}

#[test]
fn go_workspace_resolves_from_cold_metadata_without_native_graph_selection() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let workspace = &fixture.workspace;
    let wrapper = fixture.root.path().join("go");
    write(
        &wrapper,
        &format!(
            r#"#!/bin/sh
case "$1:$2" in
  mod:download)
    [ "$#" = 3 ] || exit 92
    case "$3" in
      example.com/alpha@v1.0.0|example.com/beta@v1.0.0) ;;
      *) exit 92 ;;
    esac ;;
  list:-mod=mod)
    [ "$#" = 5 ] && [ "$3" = -m ] && [ "$4" = -json ] || exit 92
    case "$5" in
      example.com/alpha@v1.0.0|example.com/beta@v1.0.0) ;;
      *) exit 92 ;;
    esac ;;
  list:*)
    for arg do
      case "$arg" in
        list|-mod=readonly|-e|-deps|-test|-json=*|./...|./greet|example.com/app/greet) ;;
        *) printf 'unexpected Go package list argument: %s\n' "$arg" >&2; exit 92 ;;
      esac
    done ;;
  build:-trimpath)
    [ "$#" = 7 ] && [ "$3" = -buildvcs=false ] && [ "$4" = -ldflags=-buildid= ] && [ "$5" = -o ] || exit 92
    case "$6:$7" in
      .struo/out/*/scan:.struo/tmp/analysis/*/packages/main.go) ;;
      *) exit 92 ;;
    esac ;;
  build:-mod=readonly)
    for arg do
      case "$arg" in
        -mod=readonly) ;;
        -mod|--mod|-mod=*|--mod=*) exit 92 ;;
      esac
    done ;;
  env:*|version:) ;;
  *) printf 'unexpected Go command: %s\n' "$1" >&2; exit 91 ;;
esac
exec '{}' "$@"
"#,
            go.display()
        ),
    );
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::remove_dir_all(fixture.root.path().join("scratch/gomodcache")).unwrap();
    std::fs::remove_file(fixture.proxy.join("example.com/beta/@v/v1.0.0.zip")).unwrap();
    let before = std::fs::read(workspace.join("go.mod")).unwrap();
    success(
        &struo_command(workspace, &["build", "--sandbox", "inputs", "go_greet"])
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    fixture.root.path().display(),
                    std::env::var("PATH").unwrap()
                ),
            )
            .output()
            .unwrap(),
    );
    assert!(workspace
        .join(".struo/out/go_greet/libgo_greet.a")
        .is_file());
    assert_eq!(std::fs::read(workspace.join("go.mod")).unwrap(), before);
}

#[test]
fn go_module_metadata_accepts_only_canonical_exact_versions() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = fixture.root.path().join("metadata");
    let pseudoversion = "v0.0.0-20250101000000-abcdef123456";
    let proxy = fixture.proxy.join("example.com/alpha/@v");
    write(
        &proxy.join(format!("{pseudoversion}.mod")),
        "module example.com/alpha\n\ngo 1.17\n",
    );
    write(
        &proxy.join(format!("{pseudoversion}.info")),
        &format!(r#"{{"Version":"{pseudoversion}","Time":"2025-01-01T00:00:00Z"}}"#),
    );
    let incompatible = "v2.0.0+incompatible";
    write(
        &proxy.join(format!("{incompatible}.mod")),
        "module example.com/alpha\n",
    );
    write(
        &proxy.join(format!("{incompatible}.info")),
        &format!(r#"{{"Version":"{incompatible}","Time":"2025-01-01T00:00:00Z"}}"#),
    );
    let path = "example.com/alpha";
    let version_error = "Go module metadata requires a canonical exact version";
    let path_error = "Go module metadata requires a module path without a selector";
    for (path, version, expected_error) in [
        (path, "latest", Some(version_error)),
        (path, "main", Some(version_error)),
        (path, ">=v1.0.0", Some(version_error)),
        (path, "v1.0", Some(version_error)),
        (path, "v2.0.0", Some(version_error)),
        ("example.com/alpha@main", "v1.0.0", Some(path_error)),
        ("-x", "v1.0.0", Some(path_error)),
        (path, "v1.0.0", None),
        (path, pseudoversion, None),
        (path, incompatible, None),
    ] {
        let tool = if expected_error.is_some() {
            "nonexistent-go-for-metadata-test"
        } else {
            go.to_str().unwrap()
        };
        write(
            &root.join("struo.star"),
            &format!("go_module_metadata(name = 'meta', module_path = '{path}', version = '{version}', checksums = [], source_checksum = False, go = '{tool}')\n"),
        );
        let output = struo_command(&root, &["build", "--sandbox", "inputs", "meta"])
            .env("GOPROXY", format!("file://{}", fixture.proxy.display()))
            .output()
            .unwrap();
        if let Some(error) = expected_error {
            assert!(
                !output.status.success(),
                "unexpected success for {path}@{version}"
            );
            assert!(
                combined(&output).contains(error),
                "{path}@{version}: {}",
                combined(&output)
            );
        } else {
            success(&output);
        }
    }
    assert!(!root.join("go.mod").exists());
    assert!(!root.join("go.sum").exists());
}

#[test]
fn go_graph_package_tests_do_not_fetch_dependency_test_imports() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let scratch = fixture.root.path().join("scratch");
    let source = scratch.join("sources/example.com/alpha@v1.0.0");
    write(
        &source.join("alpha_test.go"),
        "package alpha\nimport (\"testing\"; \"example.com/beta\")\nfunc TestOnlyDependencyTests(t *testing.T) { _ = beta.Value() }\n",
    );
    run(go_env(
        Command::new(&go)
            .arg("run")
            .arg(scratch.join("mkzip/main.go")),
        &scratch,
    )
    .arg(&source)
    .arg("example.com/alpha@v1.0.0")
    .arg(fixture.proxy.join("example.com/alpha/@v/v1.0.0.zip")));
    std::fs::remove_dir_all(scratch.join("gomodcache")).unwrap();
    std::fs::remove_file(fixture.workspace.join("go.sum")).unwrap();
    download_sums(
        &go,
        &scratch,
        &fixture.workspace,
        &fixture.proxy,
        &["example.com/alpha@v1.0.0", "example.com/beta@v1.0.0"],
    );
    write(
        &fixture.workspace.join("greet/greet_test.go"),
        "package greet\nimport \"testing\"\nfunc TestMessage(t *testing.T) { if Message() != \"hello alpha\" { t.Fatal(Message()) } }\n",
    );
    std::fs::remove_dir_all(scratch.join("gomodcache")).unwrap();
    std::fs::remove_file(fixture.proxy.join("example.com/beta/@v/v1.0.0.zip")).unwrap();
    success(&struo(
        &fixture.workspace,
        &["build", "--sandbox", "inputs", "go_greet_test"],
    ));
    assert!(!fixture
        .workspace
        .join(".struo/out/go/gomodcache/example.com/beta@v1.0.0")
        .exists());
}

#[test]
fn go_graph_package_rejects_imports_native_go_finds_ambiguous() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let scratch = fixture.root.path().join("scratch");
    let source = scratch.join("sources/example.com/alpha@v1.0.0");
    write(
        &source.join("sub/sub.go"),
        "package sub\nfunc Value() string { return \"parent-module\" }\n",
    );
    publish(
        &go,
        &scratch,
        &fixture.proxy,
        "example.com/alpha",
        "alpha",
        "alpha",
        "",
    );
    publish(
        &go,
        &scratch,
        &fixture.proxy,
        "example.com/alpha/sub",
        "sub",
        "nested-module",
        "",
    );
    let root = &fixture.workspace;
    let manifest = std::fs::read_to_string(root.join("go.mod")).unwrap()
        + "\nrequire example.com/alpha/sub v1.0.0\n";
    write(&root.join("go.mod"), &manifest);
    write(
        &root.join("greet/greet.go"),
        "package greet\nimport \"example.com/alpha/sub\"\nfunc Message() string { return sub.Value() }\n",
    );
    std::fs::remove_dir_all(scratch.join("gomodcache")).unwrap();
    std::fs::remove_file(root.join("go.sum")).unwrap();
    download_sums(
        &go,
        &scratch,
        root,
        &fixture.proxy,
        &[
            "example.com/alpha@v1.0.0",
            "example.com/alpha/sub@v1.0.0",
            "example.com/beta@v1.0.0",
        ],
    );
    let native = go_env(
        Command::new(&go).args(["list", "-deps", "./greet"]),
        &scratch,
    )
    .current_dir(root)
    .env("GOPROXY", "off")
    .output()
    .unwrap();
    assert!(!native.status.success(), "{}", combined(&native));
    assert!(
        combined(&native).contains("ambiguous import"),
        "{}",
        combined(&native)
    );
    std::fs::remove_dir_all(scratch.join("gomodcache")).unwrap();
    let output = struo(root, &["build", "--sandbox", "inputs", "go_greet"]);
    assert!(!output.status.success(), "{}", combined(&output));
    assert!(
        combined(&output).contains("go_import_ambiguous: example.com/alpha/sub"),
        "{}",
        combined(&output)
    );
    for module in ["alpha", "alpha/sub"] {
        assert!(root
            .join(format!(
                ".struo/out/go/gomodcache/example.com/{module}@v1.0.0"
            ))
            .is_dir());
    }
}

#[test]
fn go_graph_package_loads_selected_but_pruned_module_metadata() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    publish(
        &go,
        &scratch,
        &fixture.proxy,
        "example.com/pruned",
        "pruned",
        "pruned",
        "",
    );
    let source = scratch.join("sources/example.com/alpha@v1.0.0");
    let manifest = "module example.com/alpha\n\ngo 1.22\nrequire example.com/pruned v1.0.0\n";
    write(&source.join("go.mod"), manifest);
    write(
        &fixture.proxy.join("example.com/alpha/@v/v1.0.0.mod"),
        manifest,
    );
    write(
        &source.join("alpha.go"),
        "package alpha\nimport \"example.com/pruned\"\nfunc Value() string { return pruned.Value() }\n",
    );
    run(go_env(
        Command::new(&go)
            .arg("run")
            .arg(scratch.join("mkzip/main.go")),
        &scratch,
    )
    .arg(&source)
    .arg("example.com/alpha@v1.0.0")
    .arg(fixture.proxy.join("example.com/alpha/@v/v1.0.0.zip")));
    write(&root.join("go.work"), "go 1.22\nuse (\n .\n ./peer\n)\n");
    write(
        &root.join("peer/go.mod"),
        "module example.com/peer\n\ngo 1.22\n",
    );
    std::fs::remove_dir_all(scratch.join("gomodcache")).unwrap();
    std::fs::remove_file(root.join("go.sum")).unwrap();
    download_sums(
        &go,
        &scratch,
        root,
        &fixture.proxy,
        &[
            "example.com/alpha@v1.0.0",
            "example.com/beta@v1.0.0",
            "example.com/pruned@v1.0.0",
        ],
    );
    run(go_env(
        Command::new(&go)
            .args(["build", "-o"])
            .arg(scratch.join("native-hello"))
            .arg("./cmd/hello"),
        &scratch,
    )
    .current_dir(root)
    .env("GOWORK", root.join("go.work"))
    .env("GOPROXY", "off"));
    std::fs::remove_dir_all(scratch.join("gomodcache")).unwrap();
    success(&struo(
        root,
        &["build", "--sandbox", "inputs", "go_cmd_hello"],
    ));
    let output = Command::new(root.join(".struo/out/go_cmd_hello/go_cmd_hello"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "hello pruned beta\n"
    );
}

#[test]
fn go_graph_package_tracks_test_recompiled_first_party_dependencies() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    write(
        &root.join("unit/unit.go"),
        "package unit\nfunc Value() int { return 1 }\n",
    );
    write(
        &root.join("unit/unit_test.go"),
        "package unit\nimport \"testing\"\nfunc TestInternal(t *testing.T) {}\n",
    );
    write(
        &root.join("unit/external_test.go"),
        "package unit_test\nimport (\"testing\"; \"example.com/app/bridge\")\nfunc TestExternal(t *testing.T) { if bridge.Value() != 1 { t.Fatal(bridge.Value()) } }\n",
    );
    for directory in ["unit_test", "unit.test"] {
        write(
            &root.join(directory).join("unrelated.go"),
            "package unrelated\nimport \"example.com/beta\"\nfunc Value() string { return beta.Value() }\n",
        );
    }
    std::fs::remove_file(fixture.proxy.join("example.com/beta/@v/v1.0.0.zip")).unwrap();
    for value in [1, 2] {
        write(
            &root.join("bridge/bridge.go"),
            &format!(
                "package bridge\nimport \"example.com/app/unit\"\nfunc Value() int {{ return unit.Value() * {value} }}\n"
            ),
        );
        success(&struo(
            root,
            &["build", "--sandbox", "inputs", "go_unit_test"],
        ));
        let output = Command::new(root.join(".struo/out/go_unit_test/go_unit_test.test"))
            .arg("-test.run=TestExternal")
            .output()
            .unwrap();
        assert_eq!(output.status.success(), value == 1, "{}", combined(&output));
    }
}

#[test]
fn go_graph_package_distinguishes_module_names_with_colliding_path_spellings() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    for (module, value) in [
        ("example.com/name_path", "left"),
        ("example.com/name/path", "right"),
    ] {
        publish(&go, &scratch, &fixture.proxy, module, "pkg", value, "");
    }
    let manifest = std::fs::read_to_string(root.join("go.mod")).unwrap()
        + "\nrequire (\n example.com/name_path v1.0.0\n example.com/name/path v1.0.0\n)\n";
    write(&root.join("go.mod"), &manifest);
    write(
        &root.join("greet/greet.go"),
        "package greet\nimport (left \"example.com/name_path\"; right \"example.com/name/path\")\nfunc Message() string { return left.Value() + \" \" + right.Value() }\n",
    );
    download_sums(
        &go,
        &scratch,
        root,
        &fixture.proxy,
        &[
            "example.com/alpha@v1.0.0",
            "example.com/beta@v1.0.0",
            "example.com/name_path@v1.0.0",
            "example.com/name/path@v1.0.0",
        ],
    );
    success(&struo(
        root,
        &["build", "--sandbox", "inputs", "go_cmd_hello"],
    ));
    let output = Command::new(root.join(".struo/out/go_cmd_hello/go_cmd_hello"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "left right beta\n");
}

#[test]
fn go_graph_package_names_do_not_collide_with_internal_targets() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    for directory in ["a", "a-imports-1", "a-dependencies"] {
        write(
            &fixture.workspace.join(directory).join("a.go"),
            "package a\nfunc Value() int { return 1 }\n",
        );
    }
    success(&struo(
        &fixture.workspace,
        &["build", "--sandbox", "inputs", "go"],
    ));
    for directory in ["a", "a-imports-1", "a-dependencies"] {
        assert!(fixture
            .workspace
            .join(format!(".struo/out/go_{directory}/libgo_{directory}.a"))
            .is_file());
    }
}

#[test]
fn go_graph_package_cgo_headers_remain_inputs_after_discovery() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    write(
        &fixture.workspace.join("cgo/main.go"),
        "package main\n/*\n#cgo CFLAGS: -I${SRCDIR}/include\n#include \"value.h\"\n*/\nimport \"C\"\nimport \"fmt\"\nfunc main() { fmt.Println(C.VALUE) }\n",
    );
    for value in [21, 77] {
        write(
            &fixture.workspace.join("cgo/include/value.h"),
            &format!("#define VALUE {value}\n"),
        );
        success(&struo(
            &fixture.workspace,
            &["build", "--sandbox", "inputs", "go_cgo"],
        ));
        let output = Command::new(fixture.workspace.join(".struo/out/go_cgo/go_cgo"))
            .output()
            .unwrap();
        success(&output);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            format!("{value}\n")
        );
    }
}

#[test]
fn go_graph_package_compiles_before_an_unrelated_source_acquisition_finishes() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let wrapper = fixture.root.path().join("go");
    write(
        &wrapper,
        &format!(
            r#"#!/bin/sh
if [ "$1" = mod ] && [ "$2" = download ] && [ "$3" = example.com/beta@v1.0.0 ]; then
  touch '{root}/beta-holding'
  i=0
  until test -f '{root}/.struo/out/go_greet/libgo_greet.a'; do
    i=$((i+1)); test "$i" -lt 1000 || exit 93
    sleep 0.02
  done
  printf 'archive observed' > '{root}/beta-released'
fi
if [ "$1" = build ]; then
  case "$*" in *./greet)
    i=0
    until test -f '{root}/beta-holding'; do
      i=$((i+1)); test "$i" -lt 1000 || exit 94
      sleep 0.02
    done
  ;; esac
fi
exec '{go}' "$@"
"#,
            root = root.display(),
            go = go.display()
        ),
    );
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::remove_dir_all(fixture.root.path().join("scratch/gomodcache")).unwrap();
    success(
        &struo_command(root, &["build", "go"])
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    fixture.root.path().display(),
                    std::env::var("PATH").unwrap()
                ),
            )
            .output()
            .unwrap(),
    );
    assert_eq!(
        std::fs::read_to_string(root.join("beta-released")).unwrap(),
        "archive observed"
    );
    let output = Command::new(root.join(".struo/out/go_cmd_hello/go_cmd_hello"))
        .output()
        .unwrap();
    success(&output);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "hello alpha beta\n"
    );
}

#[test]
fn go_graph_resolution_acquires_only_manifests_and_replays_without_the_proxy() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let workspace = &fixture.workspace;
    write(
        &workspace.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "go.sum"],
)
"#,
    );
    let original = std::fs::read(workspace.join("go.sum")).unwrap();
    for module in ["alpha", "beta"] {
        std::fs::remove_file(
            fixture
                .proxy
                .join(format!("example.com/{module}/@v/v1.0.0.zip")),
        )
        .unwrap();
    }
    std::fs::remove_dir_all(fixture.root.path().join("scratch/gomodcache")).unwrap();
    success(&struo(
        workspace,
        &["build", "--sandbox", "inputs", "resolve"],
    ));
    let result = workspace.join(".struo/out/resolve-ready/resolution.json");
    let resolution: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&result).unwrap()).unwrap();
    assert_eq!(
        resolution["selected"],
        serde_json::json!({"example.com/app":"", "example.com/alpha":"v1.0.0", "example.com/beta":"v1.0.0"})
    );
    assert_eq!(resolution["settled"], true);
    assert_eq!(std::fs::read(workspace.join("go.sum")).unwrap(), original);
    std::fs::remove_dir_all(&fixture.proxy).unwrap();
    std::fs::remove_dir_all(workspace.join(".struo/out")).unwrap();
    success(&struo(
        workspace,
        &["build", "--sandbox", "inputs", "resolve"],
    ));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(&result).unwrap()).unwrap(),
        resolution
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn go_graph_resolution_proposes_native_requirements_without_mutating_sources() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    publish(
        &go,
        &scratch,
        &fixture.proxy,
        "example.com/alpha@v1.1.0",
        "alpha",
        "upgraded",
        "require example.com/transitive v1.2.0",
    );
    publish(
        &go,
        &scratch,
        &fixture.proxy,
        "example.com/transitive@v1.2.0",
        "transitive",
        "transitive",
        "",
    );
    publish(
        &go,
        &scratch,
        &fixture.proxy,
        "example.com/bridge",
        "bridge",
        "bridge",
        "require example.com/alpha v1.1.0",
    );
    let original_sums = std::fs::read_to_string(root.join("go.sum")).unwrap();
    download_sums(
        &go,
        &scratch,
        root,
        &fixture.proxy,
        &[
            "example.com/alpha@v1.1.0",
            "example.com/bridge@v1.0.0",
            "example.com/transitive@v1.2.0",
        ],
    );
    let sums = original_sums + &std::fs::read_to_string(root.join("go.sum")).unwrap();
    write(&root.join("go.sum"), &sums);
    let manifest = std::fs::read_to_string(root.join("go.mod")).unwrap()
        + "\n// keep this root and comment\nrequire example.com/bridge v1.0.0 // indirect\n";
    write(&root.join("go.mod"), &manifest);
    let wrapper = fixture.root.path().join("go");
    write(
        &wrapper,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = mod ]; then exit 91; fi\ncase \" $* \" in *' all '*|*' graph '*) exit 92 ;; esac\nexec '{}' \"$@\"\n",
            go.display()
        ),
    );
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    write(
        &root.join("struo.star"),
        &format!(
            "go_module_resolution(name = 'resolve', srcs = ['go.mod', 'go.sum'], propose_updates = True, go = '{}')\n",
            wrapper.display()
        ),
    );
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    let proposed = root.join(".struo/out/resolve-ready/proposed/go.mod");
    let text = std::fs::read_to_string(&proposed).unwrap();
    assert_eq!(
        text,
        manifest.replace("example.com/alpha v1.0.0", "example.com/alpha v1.1.0")
            + "require example.com/transitive v1.2.0 // indirect\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join(".struo/out/resolve-ready/proposed/go.sum")).unwrap(),
        sums
    );
    assert_eq!(
        std::fs::read_to_string(root.join("go.mod")).unwrap(),
        manifest
    );
    assert_eq!(std::fs::read_to_string(root.join("go.sum")).unwrap(), sums);
    assert!(root
        .join(".struo/out/resolve-ready/transaction.json")
        .exists());
    let oracle = fixture.root.path().join("oracle");
    write(&oracle.join("go.mod"), &text);
    write(&oracle.join("go.sum"), &sums);
    let native = go_env(
        Command::new(&go).args(["list", "-mod=readonly", "-m", "-json", "all"]),
        &scratch,
    )
    .current_dir(&oracle)
    .env("GOPROXY", format!("file://{}", fixture.proxy.display()))
    .output()
    .unwrap();
    success(&native);
    let selected: std::collections::BTreeMap<_, _> =
        serde_json::Deserializer::from_slice(&native.stdout)
            .into_iter::<serde_json::Value>()
            .map(|module| {
                let module = module.unwrap();
                (
                    module["Path"].as_str().unwrap().to_owned(),
                    module["Version"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
    assert_eq!(
        selected,
        std::collections::BTreeMap::from([
            ("example.com/app".to_owned(), String::new()),
            ("example.com/alpha".to_owned(), "v1.1.0".to_owned()),
            ("example.com/beta".to_owned(), "v1.0.0".to_owned()),
            ("example.com/bridge".to_owned(), "v1.0.0".to_owned()),
            ("example.com/transitive".to_owned(), "v1.2.0".to_owned()),
        ])
    );
    std::fs::remove_dir_all(&fixture.proxy).unwrap();
    std::fs::remove_dir_all(root.join(".struo/out")).unwrap();
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    assert_eq!(std::fs::read_to_string(proposed).unwrap(), text);
}

#[test]
fn go_graph_proposal_owns_its_tree_and_rejects_external_native_files() {
    let Some(_go) = go() else { return };
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("workspace");
    let manifest = "module example.com/app\n\ngo 1.22\n";
    write(&root.join("go.mod"), manifest);
    write(
        &root.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod"],
    propose_updates = True,
)
"#,
    );
    write(
        &root.join("go.sum"),
        "example.com/historical v1.0.0 h1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\n",
    );
    let proposed = root.join(".struo/out/resolve-ready/proposed");
    success(&struo(&root, &["build", "--sandbox", "inputs", "resolve"]));
    assert!(proposed.join("go.sum").exists());
    std::fs::remove_file(root.join("go.sum")).unwrap();
    success(&struo(&root, &["build", "--sandbox", "inputs", "resolve"]));
    assert!(!proposed.join("go.sum").exists());
    assert_eq!(
        std::fs::read_to_string(proposed.join("go.mod")).unwrap(),
        manifest
    );
    std::fs::remove_dir_all(root.join(".struo/out")).unwrap();
    success(&struo(&root, &["build", "--sandbox", "inputs", "resolve"]));
    assert!(!proposed.join("go.sum").exists());
    let outside = fixture.path().join("outside");
    write(&outside, "PRIVATE-SENTINEL-DO-NOT-EXPORT\n");
    std::os::unix::fs::symlink(&outside, root.join("go.sum")).unwrap();
    let output = struo(&root, &["build", "--sandbox", "inputs", "resolve"]);
    assert!(!output.status.success(), "{}", combined(&output));
    assert!(
        combined(&output).contains("Go checksum file"),
        "{}",
        combined(&output)
    );
    assert!(!combined(&output).contains("PRIVATE-SENTINEL"));
    std::fs::remove_file(root.join("go.sum")).unwrap();
    write(&outside, manifest);
    std::fs::remove_file(root.join("go.mod")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("go.mod")).unwrap();
    let output = struo(&root, &["build", "--sandbox", "inputs", "resolve"]);
    assert!(!output.status.success(), "{}", combined(&output));
    assert!(
        combined(&output).contains("Go module manifest"),
        "{}",
        combined(&output)
    );
}

#[test]
fn go_graph_proposal_acquires_missing_sums_without_native_selection_or_source_writes() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let expected = std::fs::read_to_string(root.join("go.sum")).unwrap();
    std::fs::remove_file(root.join("go.sum")).unwrap();
    let wrapper = fixture.root.path().join("go-exact-only");
    write(
        &wrapper,
        &format!(
            "#!/bin/sh\ncase \" $* \" in *' all '*|*' graph '*|*' tidy '*|*' get '*|*' sync '*) exit 92 ;; esac\nif [ \"$1 $2\" = 'mod download' ]; then\ncase \"$3 $4\" in '-json '*@v*) ;; *) exit 93 ;; esac\nfi\nexec '{}' \"$@\"\n",
            go.display()
        ),
    );
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    write(
        &root.join("struo.star"),
        &format!(
            "go_module_resolution(name = 'resolve', srcs = ['go.mod'], propose_updates = True, go = '{}')\n",
            wrapper.display()
        ),
    );
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    let proposed = root.join(".struo/out/resolve-ready/proposed/go.sum");
    let actual = std::fs::read_to_string(&proposed).unwrap();
    let records = |text: &str| {
        text.lines()
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(records(&actual), records(&expected));
    assert!(!root.join("go.sum").exists());
    std::fs::remove_dir_all(&fixture.proxy).unwrap();
    std::fs::remove_dir_all(root.join(".struo/out")).unwrap();
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    assert_eq!(std::fs::read_to_string(proposed).unwrap(), actual);
}

#[test]
fn go_graph_proposal_authenticates_missing_sums_and_invalidates_changed_sumdb_trust() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    let sums = fixture.root.path().join("expected.sum");
    std::fs::copy(root.join("go.sum"), &sums).unwrap();
    let helper = scratch.join("sumdb.go");
    write(&helper, include_str!("support/go_sumdb.go"));
    let signed = go_env(Command::new(&go).arg("run").arg(&helper), &scratch)
        .args([
            fixture.proxy.as_os_str(),
            sums.as_os_str(),
            std::ffi::OsStr::new("first"),
        ])
        .output()
        .unwrap();
    success(&signed);
    let key = String::from_utf8(signed.stdout).unwrap();
    std::fs::remove_file(root.join("go.sum")).unwrap();
    write(
        &root.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod"],
    propose_updates = True,
)
"#,
    );
    let output = struo_command(root, &["build", "--sandbox", "inputs", "resolve"])
        .env("GOSUMDB", &key)
        .output()
        .unwrap();
    success(&output);
    assert!(root
        .join(".struo/out/resolve-ready/proposed/go.sum")
        .exists());
    assert!(!root.join("go.sum").exists());
    let other = fixture.root.path().join("other-sumdb");
    let signed = go_env(Command::new(&go).arg("run").arg(&helper), &scratch)
        .args([
            other.as_os_str(),
            sums.as_os_str(),
            std::ffi::OsStr::new("second"),
        ])
        .output()
        .unwrap();
    success(&signed);
    let changed_key = String::from_utf8(signed.stdout).unwrap();
    let oracle = fixture.root.path().join("trust-oracle");
    write(
        &oracle.join("go.mod"),
        "module trust.invalid/oracle\n\ngo 1.22\n",
    );
    let native = go_env(
        Command::new(&go).args(["mod", "download", "example.com/alpha@v1.0.0"]),
        &oracle,
    )
    .current_dir(&oracle)
    .env("GOPROXY", format!("file://{}", fixture.proxy.display()))
    .env("GOSUMDB", &changed_key)
    .output()
    .unwrap();
    assert!(!native.status.success(), "{}", combined(&native));
    assert!(
        combined(&native).contains("no verifiable signatures"),
        "{}",
        combined(&native)
    );
    let output = struo_command(root, &["build", "--sandbox", "inputs", "resolve"])
        .env("GOSUMDB", &changed_key)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", combined(&output));
    assert!(!root.join("go.sum").exists());
    let output = struo_command(root, &["build", "--sandbox", "inputs", "resolve"])
        .env("GOSUMDB", changed_key)
        .env("GONOSUMDB", "example.com/*")
        .output()
        .unwrap();
    success(&output);
    assert!(!root.join("go.sum").exists());
}

#[test]
fn go_graph_proposal_publishes_explicitly_and_rejects_stale_native_and_parsed_inputs() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let manifest = std::fs::read_to_string(root.join("go.mod")).unwrap();
    std::fs::remove_file(root.join("go.sum")).unwrap();
    let config =
        "go_module_resolution(name = 'resolve', srcs = ['go.mod'], propose_updates = True)\n";
    write(&root.join("struo.star"), config);
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    let args = [
        "edit",
        "sources",
        "--file",
        ".struo/out/resolve-ready/transaction.json",
        "--outputs",
        ".struo/out/resolve-ready",
    ];
    success(&struo(root, &[&args[..], &["--check"]].concat()));
    assert!(!root.join("go.sum").exists());
    for (path, original) in [("go.mod", manifest.as_str()), ("struo.star", config)] {
        write(&root.join(path), &(original.to_owned() + "\n"));
        let output = struo(root, &args);
        assert!(!output.status.success(), "{}", combined(&output));
        assert!(!root.join("go.sum").exists());
        write(&root.join(path), original);
    }
    write(&root.join("go.sum"), "concurrent creation\n");
    let output = struo(root, &args);
    assert!(!output.status.success(), "{}", combined(&output));
    assert_eq!(
        std::fs::read_to_string(root.join("go.sum")).unwrap(),
        "concurrent creation\n"
    );
    std::fs::remove_file(root.join("go.sum")).unwrap();
    success(&struo(root, &args));
    assert_eq!(
        std::fs::read(root.join("go.sum")).unwrap(),
        std::fs::read(root.join(".struo/out/resolve-ready/proposed/go.sum")).unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(root.join("go.mod")).unwrap(),
        manifest
    );
}

#[test]
fn go_graph_proposal_guards_local_replacement_manifests_consumed_by_metadata_actions() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let manifest = std::fs::read_to_string(root.join("go.mod")).unwrap()
        + "\nreplace example.com/alpha => ./local\n";
    write(&root.join("go.mod"), &manifest);
    let local = "module example.com/alpha\n\ngo 1.22\n";
    write(&root.join("local/go.mod"), local);
    std::fs::remove_file(root.join("go.sum")).unwrap();
    write(
        &root.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod"],
    propose_updates = True,
)
"#,
    );
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    write(
        &root.join("local/go.mod"),
        &(local.to_owned() + "// concurrent edit\n"),
    );
    let output = struo(
        root,
        &[
            "edit",
            "sources",
            "--file",
            ".struo/out/resolve-ready/transaction.json",
            "--outputs",
            ".struo/out/resolve-ready",
        ],
    );
    assert!(!output.status.success(), "{}", combined(&output));
    assert!(
        combined(&output).contains("local/go.mod"),
        "{}",
        combined(&output)
    );
    assert!(!root.join("go.sum").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("go.mod")).unwrap(),
        manifest
    );
}

#[test]
fn go_graph_proposal_rejects_a_native_preimage_changed_before_local_metadata_runs() {
    let Some(go) = go() else { return };
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("workspace");
    let manifest = "module example.com/main\n\ngo 1.22\nrequire example.com/alias v1.0.0\nreplace example.com/alias => .\n";
    write(&root.join("go.mod"), manifest);
    let wrapper = fixture.path().join("go");
    write(
        &wrapper,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = version ] && [ ! -e '{root}/edited' ]; then\nprintf '// concurrent edit\\n' >> '{root}/go.mod'\ntouch '{root}/edited'\nfi\nexec '{}' \"$@\"\n",
            go.display(),
            root = root.display()
        ),
    );
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    write(
        &root.join("struo.star"),
        &format!(
            "go_module_resolution(name = 'resolve', srcs = ['go.mod'], propose_updates = True, go = '{}')\n",
            wrapper.display()
        ),
    );
    let output = struo(&root, &["build", "--sandbox", "inputs", "resolve"]);
    assert!(!output.status.success(), "{}", combined(&output));
    let diagnostic = combined(&output)
        .lines()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .unwrap();
    assert_eq!(diagnostic["error"]["code"], "loading_snapshot_changed");
    assert!(diagnostic["error"]["message"]
        .as_str()
        .unwrap()
        .contains("go.mod"));
    assert_eq!(
        std::fs::read_to_string(root.join("go.mod")).unwrap(),
        manifest.to_owned() + "// concurrent edit\n"
    );
}

#[test]
fn go_workspace_proposal_retains_constraints_from_superseded_member_requirements() {
    let Some(_go) = go() else { return };
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("workspace");
    write(
        &root.join("go.work"),
        "go 1.22\nuse (\n ./first\n ./second\n)\nreplace (\n example.com/a v1.0.0 => ./a-old\n example.com/a v1.1.0 => ./a-new\n example.com/b v1.2.0 => ./b\n)\n",
    );
    write(
        &root.join("first/go.mod"),
        "module example.com/first\ngo 1.22\nrequire example.com/a v1.0.0\n",
    );
    write(
        &root.join("second/go.mod"),
        "module example.com/second\ngo 1.22\nrequire example.com/a v1.1.0\n",
    );
    write(
        &root.join("a-old/go.mod"),
        "module example.com/a\ngo 1.22\nrequire example.com/b v1.2.0\n",
    );
    write(
        &root.join("a-new/go.mod"),
        "module example.com/a\ngo 1.22\n",
    );
    write(&root.join("b/go.mod"), "module example.com/b\ngo 1.22\n");
    write(
        &root.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.work", "**/go.mod"],
    propose_updates = True,
    workspace_file = "go.work",
)
"#,
    );
    success(&struo(&root, &["build", "--sandbox", "inputs", "resolve"]));
    let proposed = root.join(".struo/out/resolve-ready/proposed");
    let first = std::fs::read_to_string(proposed.join("first/go.mod")).unwrap();
    assert!(first.contains("example.com/a v1.1.0"), "{first}");
    assert!(
        first.contains("example.com/b v1.2.0 // indirect"),
        "{first}"
    );
    assert!(!std::fs::read_to_string(proposed.join("second/go.mod"))
        .unwrap()
        .contains("example.com/b"));
    let resolution: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join(".struo/out/resolve-ready/resolution.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(resolution["selected"]["example.com/b"], "v1.2.0");
}

#[test]
#[allow(clippy::too_many_lines)]
fn go_workspace_proposal_updates_member_closures_without_copying_unrelated_roots() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    publish(
        &go,
        &scratch,
        &fixture.proxy,
        "example.com/alpha@v1.1.0",
        "alpha",
        "new",
        "",
    );
    let first = "module example.com/first\n\ngo 1.22\n\nrequire example.com/alpha v1.0.0 // keep\n";
    let second = "module example.com/second\n\ngo 1.22\n\nrequire (\n\texample.com/alpha v1.1.0\n\texample.com/beta v1.0.0\n)\n";
    download_sums(
        &go,
        &scratch,
        root,
        &fixture.proxy,
        &["example.com/alpha@v1.0.0", "example.com/alpha@v1.1.0"],
    );
    let manifest_sums = std::fs::read_to_string(root.join("go.sum"))
        .unwrap()
        .lines()
        .filter(|line| line.contains("/go.mod "))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    write(&root.join("first/go.mod"), first);
    write(&root.join("second/go.mod"), second);
    write(&root.join("first/go.sum"), &manifest_sums);
    write(
        &root.join("first/main.go"),
        "package first\nimport \"example.com/alpha\"\nvar Value = alpha.Value\n",
    );
    write(
        &root.join("second/main.go"),
        "package second\nimport (\"example.com/alpha\"; \"example.com/beta\")\nvar Values = []string{alpha.Value(), beta.Value()}\n",
    );
    let work = "go 1.22\n\nuse (\n\t./first\n\t./second\n)\n";
    write(&root.join("go.work"), work);
    let native_root = fixture.root.path().join("native");
    for path in [
        "go.work",
        "first/go.mod",
        "first/go.sum",
        "first/main.go",
        "second/go.mod",
        "second/main.go",
    ] {
        write(
            &native_root.join(path),
            &std::fs::read_to_string(root.join(path)).unwrap(),
        );
    }
    run(go_env(Command::new(&go).args(["work", "sync"]), &scratch)
        .current_dir(&native_root)
        .env("GOWORK", native_root.join("go.work"))
        .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
    run(go_env(
        Command::new(&go).args(["list", "-mod=readonly", "-deps", "./..."]),
        &scratch,
    )
    .current_dir(native_root.join("first"))
    .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
    std::fs::remove_file(root.join("go.mod")).unwrap();
    std::fs::remove_file(root.join("go.sum")).unwrap();
    write(
        &root.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.work", "**/go.mod"],
    manifest = "first/go.mod",
    propose_updates = True,
    workspace_file = "go.work",
)
"#,
    );
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    let proposed = root.join(".struo/out/resolve-ready/proposed");
    assert_eq!(
        std::fs::read_to_string(proposed.join("first/go.mod")).unwrap(),
        first.replace("v1.0.0", "v1.1.0")
    );
    assert_eq!(
        std::fs::read_to_string(proposed.join("second/go.mod")).unwrap(),
        second
    );
    assert_eq!(
        std::fs::read_to_string(proposed.join("go.work")).unwrap(),
        work
    );
    let sums = std::fs::read_to_string(proposed.join("go.work.sum")).unwrap();
    assert!(sums.contains("example.com/alpha v1.1.0 h1:"));
    assert!(sums.contains("example.com/beta v1.0.0 h1:"));
    let member_sums = std::fs::read_to_string(proposed.join("first/go.sum")).unwrap();
    assert!(
        member_sums.contains("example.com/alpha v1.1.0 h1:"),
        "{member_sums}"
    );
    assert!(manifest_sums.lines().all(|line| member_sums.contains(line)));
    assert!(!member_sums.contains("example.com/beta"));
    assert!(!root.join("go.work.sum").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("first/go.mod")).unwrap(),
        first
    );
    assert_eq!(
        std::fs::read_to_string(root.join("second/go.mod")).unwrap(),
        second
    );
    let args = [
        "edit",
        "sources",
        "--file",
        ".struo/out/resolve-ready/transaction.json",
        "--outputs",
        ".struo/out/resolve-ready",
    ];
    write(&root.join("second/go.mod"), &(second.to_owned() + "\n"));
    let rejected = struo(root, &args);
    assert!(!rejected.status.success(), "{}", combined(&rejected));
    assert_eq!(
        std::fs::read_to_string(root.join("first/go.mod")).unwrap(),
        first
    );
    assert!(!root.join("go.work.sum").exists());
    write(&root.join("second/go.mod"), second);
    success(&struo(root, &args));
    run(go_env(
        Command::new(&go).args(["list", "-mod=readonly", "-deps", "./..."]),
        &scratch,
    )
    .current_dir(root.join("first"))
    .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
    let native = go_env(
        Command::new(&go).args(["list", "-m", "-json", "all"]),
        &scratch,
    )
    .current_dir(root)
    .env("GOWORK", root.join("go.work"))
    .env("GOPROXY", format!("file://{}", fixture.proxy.display()))
    .output()
    .unwrap();
    success(&native);
    let modules: Vec<serde_json::Value> = serde_json::Deserializer::from_slice(&native.stdout)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert!(modules
        .iter()
        .any(|module| module["Path"] == "example.com/alpha" && module["Version"] == "v1.1.0"));
    assert!(modules
        .iter()
        .any(|module| module["Path"] == "example.com/beta" && module["Version"] == "v1.0.0"));
}

#[test]
fn go_workspace_proposal_copies_replacement_sums_from_a_guarded_member() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let sums = std::fs::read_to_string(root.join("go.sum")).unwrap();
    let first = "module example.com/first\n\ngo 1.22\nrequire example.com/alias v1.0.0\nreplace example.com/alias => example.com/alpha v1.0.0\n";
    let second = "module example.com/second\n\ngo 1.22\nrequire (\nexample.com/alias v1.1.0\nexample.com/beta v1.0.0\n)\nreplace example.com/alias => example.com/alpha v1.0.0\n";
    write(&root.join("first/go.mod"), first);
    write(&root.join("second/go.mod"), second);
    write(&root.join("second/go.sum"), &sums);
    write(
        &root.join("first/main.go"),
        "package first\nimport dep \"example.com/alias\"\nvar Value = dep.Value\n",
    );
    write(
        &root.join("go.work"),
        "go 1.22\nuse (\n./first\n./second\n)\n",
    );
    std::fs::remove_file(root.join("go.mod")).unwrap();
    std::fs::remove_file(root.join("go.sum")).unwrap();
    write(
        &root.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.work", "**/go.mod", "**/go.sum"],
    manifest = "first/go.mod",
    propose_updates = True,
    workspace_file = "go.work",
)
"#,
    );
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    let proposed = root.join(".struo/out/resolve-ready/proposed");
    let member_sums = std::fs::read_to_string(proposed.join("first/go.sum")).unwrap();
    let expected = sums
        .lines()
        .filter(|line| line.starts_with("example.com/alpha "))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    assert_eq!(member_sums, expected);
    let upgraded = first.replace(
        "require example.com/alias v1.0.0",
        "require example.com/alias v1.1.0",
    );
    assert_eq!(
        std::fs::read_to_string(proposed.join("first/go.mod")).unwrap(),
        upgraded
    );
    assert!(!root.join("first/go.sum").exists());
    let args = [
        "edit",
        "sources",
        "--file",
        ".struo/out/resolve-ready/transaction.json",
        "--outputs",
        ".struo/out/resolve-ready",
    ];
    for path in ["second/go.sum", "first/go.sum"] {
        let concurrent_sums = sums.clone() + "\n";
        write(&root.join(path), &concurrent_sums);
        let rejected = struo(root, &args);
        assert!(!rejected.status.success(), "{}", combined(&rejected));
        assert_eq!(
            std::fs::read_to_string(root.join("first/go.mod")).unwrap(),
            first
        );
        assert_eq!(
            std::fs::read_to_string(root.join(path)).unwrap(),
            concurrent_sums
        );
        if path == "first/go.sum" {
            std::fs::remove_file(root.join(path)).unwrap();
        } else {
            assert!(!root.join("first/go.sum").exists());
            write(&root.join(path), &sums);
        }
    }
    success(&struo(root, &args));
    assert_eq!(
        std::fs::read_to_string(root.join("first/go.mod")).unwrap(),
        upgraded
    );
    run(go_env(
        Command::new(&go).args(["list", "-mod=readonly", "-deps", "./..."]),
        &fixture.root.path().join("scratch"),
    )
    .current_dir(root.join("first"))
    .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
}

#[test]
fn go_graph_proposal_upgrades_declared_requirements_without_native_selection() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    publish(
        &go,
        &scratch,
        &fixture.proxy,
        "example.com/beta@v1.1.0",
        "beta",
        "new-beta",
        "",
    );
    publish(
        &go,
        &scratch,
        &fixture.proxy,
        "example.com/alpha@v1.1.0",
        "alpha",
        "new-alpha",
        "require example.com/beta v1.1.0",
    );
    let native = fixture.root.path().join("native-upgrade");
    for path in ["go.mod", "go.sum"] {
        write(
            &native.join(path),
            &std::fs::read_to_string(root.join(path)).unwrap(),
        );
    }
    run(go_env(
        Command::new(&go).args(["get", "example.com/alpha@v1.1.0"]),
        &scratch,
    )
    .current_dir(&native)
    .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
    let wrapper = fixture.root.path().join("go-no-selection");
    write(
        &wrapper,
        &format!(
            "#!/bin/sh\ncase \"$1:$2\" in get:*|work:*|mod:tidy|mod:graph) exit 91 ;; esac\ncase \" $* \" in *' all '*|*'@latest '*|*'@upgrade '*) exit 92 ;; esac\nexec '{}' \"$@\"\n",
            go.display()
        ),
    );
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let manifest = format!(
        r"go_module_resolution(name = 'resolve', srcs = ['go.mod', 'go.sum'], propose_updates = True, go = '{}', upgrade_versions = {{'example.com/alpha': 'v1.1.0'}})
",
        wrapper.display()
    );
    write(&root.join("struo.star"), &manifest);
    let original = std::fs::read_to_string(root.join("go.mod")).unwrap();
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    let proposed = root.join(".struo/out/resolve-ready/proposed");
    assert_eq!(
        std::fs::read_to_string(proposed.join("go.mod")).unwrap(),
        std::fs::read_to_string(native.join("go.mod")).unwrap()
    );
    let sums = std::fs::read_to_string(proposed.join("go.sum")).unwrap();
    assert!(sums.contains("example.com/alpha v1.1.0 h1:"));
    assert!(sums.contains("example.com/beta v1.1.0 h1:"));
    assert_eq!(
        std::fs::read_to_string(root.join("go.mod")).unwrap(),
        original
    );
    success(&struo(
        root,
        &[
            "edit",
            "sources",
            "--file",
            ".struo/out/resolve-ready/transaction.json",
            "--outputs",
            ".struo/out/resolve-ready",
        ],
    ));
    let built = go_env(
        Command::new(&go).args(["run", "-mod=readonly", "./cmd/hello"]),
        &scratch,
    )
    .current_dir(root)
    .env("GOPROXY", "off")
    .output()
    .unwrap();
    success(&built);
    assert_eq!(
        String::from_utf8_lossy(&built.stdout),
        "hello new-alpha new-beta\n"
    );
}

#[test]
fn go_graph_upgrade_rejects_invalid_requests_with_structured_repairs() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    write(
        &root.join("go.mod"),
        "module example.com/app\n\ngo 1.22\nrequire example.com/alpha v1.1.0\n",
    );
    let manifest = "go_module_resolution(name = 'resolve', srcs = ['go.mod', 'go.sum'], propose_updates = True, upgrade_versions = {'example.com/alpha': 'v1.1.0'})\n";
    for (version, code) in [
        ("v1.0.0", "go_upgrade_downgrade"),
        ("latest", "go_upgrade_version"),
        ("v1.2.x", "go_upgrade_version"),
        ("v1.2.3-", "go_upgrade_version"),
        ("v2.0.0", "go_upgrade_version"),
    ] {
        write(
            &root.join("struo.star"),
            &manifest.replace("v1.1.0'", &format!("{version}'")),
        );
        let rejected = struo(root, &["build", "--sandbox", "inputs", "resolve"]);
        assert!(!rejected.status.success(), "{}", combined(&rejected));
        let error: serde_json::Value = String::from_utf8_lossy(&rejected.stderr)
            .lines()
            .find_map(|line| serde_json::from_str(line).ok())
            .unwrap_or_else(|| panic!("{}", combined(&rejected)));
        let diagnostic = &error["error"]["diagnostics"][0];
        assert_eq!(diagnostic["code"], code, "{}", combined(&rejected));
        assert_eq!(diagnostic["attribute"], "upgrade_versions");
        assert!(!diagnostic["repairs"].as_array().unwrap().is_empty());
    }
}

fn legacy_upgrade_fixture(go: &Path) -> Fixture {
    let fixture = fixture(go);
    let scratch = fixture.root.path().join("scratch");
    publish(
        go,
        &scratch,
        &fixture.proxy,
        "example.com/beta@v1.1.0",
        "beta",
        "new-beta",
        "",
    );
    publish(
        go,
        &scratch,
        &fixture.proxy,
        "example.com/alpha@v1.2.0",
        "alpha",
        "old-alpha",
        "require example.com/beta v1.1.0",
    );
    publish(
        go,
        &scratch,
        &fixture.proxy,
        "example.com/alpha@v1.3.0",
        "alpha",
        "new-alpha",
        "require example.com/beta v1.0.0",
    );
    let original = "module example.com/app\n\ngo 1.16\n\nrequire example.com/alpha v1.2.0\n";
    write(&fixture.workspace.join("go.mod"), original);
    download_sums(
        go,
        &scratch,
        &fixture.workspace,
        &fixture.proxy,
        &["example.com/alpha@v1.2.0", "example.com/beta@v1.1.0"],
    );
    fixture
}

#[test]
fn go_graph_upgrade_matches_native_unpruned_requirement_changes() {
    let Some(go) = go() else { return };
    let fixture = legacy_upgrade_fixture(&go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    let original = std::fs::read_to_string(root.join("go.mod")).unwrap();
    let native = fixture.root.path().join("native-legacy-upgrade");
    for path in ["go.mod", "go.sum", "cmd/hello/main.go"] {
        write(
            &native.join(path),
            &std::fs::read_to_string(root.join(path)).unwrap(),
        );
    }
    let before = go_env(
        Command::new(&go).args(["list", "-mod=readonly", "-m", "example.com/beta"]),
        &scratch,
    )
    .current_dir(&native)
    .env("GOPROXY", "off")
    .output()
    .unwrap();
    success(&before);
    assert_eq!(
        String::from_utf8_lossy(&before.stdout).trim(),
        "example.com/beta v1.1.0"
    );
    run(go_env(
        Command::new(&go).args(["get", "example.com/alpha@v1.3.0"]),
        &scratch,
    )
    .current_dir(&native)
    .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
    let selected = go_env(
        Command::new(&go).args(["list", "-mod=readonly", "-m", "example.com/beta"]),
        &scratch,
    )
    .current_dir(&native)
    .env("GOPROXY", "off")
    .output()
    .unwrap();
    success(&selected);
    assert_eq!(
        String::from_utf8_lossy(&selected.stdout).trim(),
        "example.com/beta v1.1.0",
        "{}",
        std::fs::read_to_string(native.join("go.mod")).unwrap()
    );
    write(
        &root.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "go.sum"],
    propose_updates = True,
    upgrade_versions = {"example.com/alpha": "v1.3.0"},
)
"#,
    );
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    let resolution: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join(".struo/out/resolve-ready/resolution.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(resolution["selected"]["example.com/alpha"], "v1.3.0");
    assert_eq!(resolution["selected"]["example.com/beta"], "v1.1.0");
    let proposed =
        std::fs::read_to_string(root.join(".struo/out/resolve-ready/proposed/go.mod")).unwrap();
    assert!(proposed.contains("require example.com/alpha v1.3.0"));
    assert!(proposed.contains("require example.com/beta v1.1.0 // indirect"));
    assert_eq!(
        std::fs::read_to_string(root.join("go.mod")).unwrap(),
        original
    );
}

#[test]
fn go_graph_upgrade_does_not_retain_obsolete_requirement_edges() {
    let Some(go) = go() else { return };
    let fixture = legacy_upgrade_fixture(&go);
    let root = &fixture.workspace;
    let original = std::fs::read_to_string(root.join("go.mod")).unwrap();
    write(
        &root.join("go.mod"),
        &(original + "require example.com/beta v1.0.0\n"),
    );
    write(
        &root.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "go.sum"],
    propose_updates = True,
    upgrade_versions = {"example.com/alpha": "v1.3.0", "example.com/beta": "v1.0.0"},
)
"#,
    );
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    let resolution: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join(".struo/out/resolve-ready/resolution.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(resolution["selected"]["example.com/alpha"], "v1.3.0");
    assert_eq!(resolution["selected"]["example.com/beta"], "v1.0.0");
}

#[test]
fn go_graph_upgrade_rejects_inexact_mvs_results() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    for (module, package, requirements) in [
        ("example.com/alpha@v1.1.0", "alpha", ""),
        ("example.com/alpha@v1.2.0", "alpha", ""),
        (
            "example.com/beta@v1.1.0",
            "beta",
            "require example.com/alpha v1.2.0",
        ),
    ] {
        publish(
            &go,
            &scratch,
            &fixture.proxy,
            module,
            package,
            "value",
            requirements,
        );
    }
    write(
        &root.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "go.sum"],
    propose_updates = True,
    upgrade_versions = {"example.com/alpha": "v1.1.0", "example.com/beta": "v1.1.0"},
)
"#,
    );
    let original = std::fs::read_to_string(root.join("go.mod")).unwrap();
    let rejected = struo(root, &["build", "--sandbox", "inputs", "resolve"]);
    assert!(!rejected.status.success(), "{}", combined(&rejected));
    assert!(
        combined(&rejected).contains("go_upgrade_conflict"),
        "{}",
        combined(&rejected)
    );
    assert_eq!(
        std::fs::read_to_string(root.join("go.mod")).unwrap(),
        original
    );
    assert!(!root
        .join(".struo/out/resolve-ready/transaction.json")
        .exists());
}

#[test]
fn go_graph_resolution_rejects_missing_and_corrupt_manifest_checksums() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let workspace = &fixture.workspace;
    write(
        &workspace.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "go.sum"],
)
"#,
    );
    let original = std::fs::read_to_string(workspace.join("go.sum")).unwrap();
    let missing = original
        .lines()
        .filter(|line| !line.starts_with("example.com/alpha v1.0.0/go.mod "))
        .collect::<Vec<_>>()
        .join("\n");
    write(&workspace.join("go.sum"), &missing);
    let output = struo(workspace, &["build", "--sandbox", "inputs", "resolve"]);
    assert!(!output.status.success());
    assert!(
        combined(&output).contains("Missing supported Go checksum"),
        "{}",
        combined(&output)
    );
    let corrupted = original
        .lines()
        .map(|line| {
            if line.starts_with("example.com/alpha v1.0.0/go.mod ") {
                "example.com/alpha v1.0.0/go.mod h1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    write(&workspace.join("go.sum"), &corrupted);
    let output = struo(workspace, &["build", "--sandbox", "inputs", "resolve"]);
    assert!(!output.status.success());
    assert!(
        combined(&output).contains("checksum mismatch"),
        "{}",
        combined(&output)
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn go_graph_resolution_converges_legacy_superseded_metadata_like_native_go() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let workspace = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    let manifest = std::fs::read_to_string(workspace.join("go.mod")).unwrap();
    write(
        &workspace.join("go.mod"),
        &manifest.replace("go 1.22", "go 1.16"),
    );
    for (module, requirements) in [
        (
            "example.com/alpha@v1.0.0",
            "require example.com/leaf v1.9.0",
        ),
        ("example.com/alpha@v1.1.0", ""),
        (
            "example.com/beta@v1.0.0",
            "require example.com/alpha v1.1.0",
        ),
        ("example.com/leaf@v1.9.0", ""),
    ] {
        publish(
            &go,
            &scratch,
            &fixture.proxy,
            module,
            "dependency",
            "unused",
            requirements,
        );
    }
    std::fs::remove_dir_all(scratch.join("gomodcache")).unwrap();
    std::fs::remove_file(workspace.join("go.sum")).unwrap();
    download_sums(
        &go,
        &scratch,
        workspace,
        &fixture.proxy,
        &[
            "example.com/alpha@v1.0.0",
            "example.com/alpha@v1.1.0",
            "example.com/beta@v1.0.0",
            "example.com/leaf@v1.9.0",
        ],
    );
    let original_manifest = std::fs::read(workspace.join("go.mod")).unwrap();
    let native = go_env(
        Command::new(&go).args(["list", "-m", "-json", "all"]),
        &scratch,
    )
    .current_dir(workspace)
    .env("GOFLAGS", "-modcacherw -mod=mod")
    .env("GOPROXY", format!("file://{}", fixture.proxy.display()))
    .output()
    .unwrap();
    success(&native);
    std::fs::write(workspace.join("go.mod"), original_manifest).unwrap();
    let mut expected = serde_json::Map::new();
    for module in
        serde_json::Deserializer::from_slice(&native.stdout).into_iter::<serde_json::Value>()
    {
        let module = module.unwrap();
        expected.insert(
            module["Path"].as_str().unwrap().to_owned(),
            module
                .get("Version")
                .cloned()
                .unwrap_or(serde_json::json!("")),
        );
    }
    write(
        &workspace.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "go.sum"],
)
"#,
    );
    std::fs::remove_dir_all(scratch.join("gomodcache")).unwrap();
    success(&struo(
        workspace,
        &["build", "--sandbox", "inputs", "resolve"],
    ));
    let resolution: serde_json::Value = serde_json::from_slice(
        &std::fs::read(workspace.join(".struo/out/resolve-ready/resolution.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(resolution["selected"], serde_json::Value::Object(expected));
    assert!(resolution["loaded"]
        .as_array()
        .unwrap()
        .contains(&serde_json::json!("example.com/alpha@v1.0.0")));
    assert_eq!(resolution["selected"]["example.com/leaf"], "v1.9.0");
    write(&workspace.join("go.mod"), &manifest);
    let native = go_env(Command::new(&go).args(["list", "-m", "all"]), &scratch)
        .current_dir(workspace)
        .output()
        .unwrap();
    assert!(
        !native.status.success(),
        "the pruned roots require a native update"
    );
    let output = struo(workspace, &["build", "--sandbox", "inputs", "resolve"]);
    assert!(
        !output.status.success(),
        "inconsistent pruned roots must not publish a settled graph"
    );
    assert!(
        combined(&output).contains("Go requirements need updating"),
        "{}",
        combined(&output)
    );
}

#[test]
fn go_graph_resolution_tracks_workspace_overrides_and_local_metadata_edits() {
    let root = tempfile::tempdir().unwrap();
    write(
        &root.path().join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.work", "**/go.mod"],
    workspace_file = "go.work",
)
"#,
    );
    write(
        &root.path().join("go.work"),
        "go 1.22\nuse (\n ./left\n ./right\n)\nreplace example.com/shared => ./shared\n",
    );
    write(
        &root.path().join("left/go.mod"),
        "module example.com/left\ngo 1.22\nrequire example.com/shared v1.0.0\nreplace example.com/shared => ../wrong-left\n",
    );
    write(
        &root.path().join("right/go.mod"),
        "module example.com/right\ngo 1.22\nrequire example.com/shared v1.2.0\nreplace example.com/shared => ../wrong-right\n",
    );
    write(
        &root.path().join("shared/go.mod"),
        "module example.com/shared\ngo 1.22\n",
    );
    success(&struo(
        root.path(),
        &["build", "--sandbox", "inputs", "resolve"],
    ));
    let result = root.path().join(".struo/out/resolve-ready/resolution.json");
    let resolution: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&result).unwrap()).unwrap();
    assert_eq!(resolution["selected"]["example.com/shared"], "v1.2.0");
    assert_eq!(
        resolution["sources"]["example.com/shared@v1.2.0"]["local"],
        "shared"
    );
    write(
        &root.path().join("shared/go.mod"),
        "module example.com/shared\ngo 1.99.0\n",
    );
    let output = struo(root.path(), &["build", "--sandbox", "inputs", "resolve"]);
    assert!(!output.status.success());
    assert!(
        combined(&output).contains("Go language version 1.99.0"),
        "{}",
        combined(&output)
    );
}

#[test]
fn go_graph_tidy_uses_all_tags_and_test_imports_without_native_selection() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    for name in ["unused", "testdep"] {
        publish(
            &go,
            &scratch,
            &fixture.proxy,
            &format!("example.com/{name}@v1.0.0"),
            name,
            name,
            "",
        );
    }
    write(&root.join("go.mod"), "module example.com/app\n\ngo 1.22\n\nrequire (\n example.com/alpha v1.0.0 // indirect\n example.com/beta v1.0.0 // indirect\n example.com/testdep v1.0.0 // indirect\n example.com/unused v1.0.0\n)\n");
    write(&root.join("cmd/hello/main.go"), "package main\nimport (\"fmt\"; \"example.com/alpha\")\nfunc main() { fmt.Println(alpha.Value()) }\n");
    write(
        &root.join("cmd/hello/optional_windows.go"),
        "//go:build windows && special\n\npackage main\nimport _ \"example.com/beta\"\n",
    );
    write(
        &root.join("cmd/hello/main_test.go"),
        "package main\nimport _ \"example.com/testdep\"\n",
    );
    write(
        &root.join("cmd/hello/ignored.go"),
        "//go:build ignore\n\npackage main\nimport _ \"example.com/unused\"\n",
    );
    write(
        &root.join("testdata/unreachable/broken.go"),
        "not Go source\n",
    );
    std::fs::create_dir_all(root.join("empty")).unwrap();
    download_sums(
        &go,
        &scratch,
        root,
        &fixture.proxy,
        &[
            "example.com/alpha@v1.0.0",
            "example.com/beta@v1.0.0",
            "example.com/testdep@v1.0.0",
            "example.com/unused@v1.0.0",
        ],
    );
    let native = fixture.root.path().join("native-tidy");
    for path in [
        "go.mod",
        "go.sum",
        "cmd/hello/main.go",
        "cmd/hello/optional_windows.go",
        "cmd/hello/main_test.go",
        "cmd/hello/ignored.go",
        "testdata/unreachable/broken.go",
    ] {
        write(
            &native.join(path),
            &std::fs::read_to_string(root.join(path)).unwrap(),
        );
    }
    run(go_env(Command::new(&go).args(["mod", "tidy"]), &scratch)
        .current_dir(&native)
        .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
    let wrapper = fixture.root.path().join("go-no-tidy-selection");
    write(&wrapper, &format!("#!/bin/sh\ncase \"$1:$2\" in get:*|work:*|mod:tidy|mod:graph) exit 91 ;; esac\ncase \" $* \" in *' all '*|*'@latest '*|*'@upgrade '*) exit 92 ;; esac\nexec '{}' \"$@\"\n", go.display()));
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    write(&root.join("struo.star"), &format!("go_module_resolution(name = 'resolve', srcs = ['go.mod', '**/*.go'], propose_updates = True, operation = 'tidy', go = '{}')\n", wrapper.display()));
    let original = std::fs::read_to_string(root.join("go.mod")).unwrap();
    std::fs::remove_file(root.join("go.sum")).unwrap();
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    let proposed = root.join(".struo/out/resolve-ready/proposed");
    assert_eq!(
        std::fs::read_to_string(proposed.join("go.sum")).unwrap(),
        std::fs::read_to_string(native.join("go.sum")).unwrap()
    );
    write(&proposed.join("main.go"), "package main\nfunc main() {}\n");
    let read_manifest = |path: &Path| {
        let output = go_env(Command::new(&go).args(["mod", "edit", "-json"]), &scratch)
            .current_dir(path)
            .output()
            .unwrap();
        success(&output);
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    assert_eq!(read_manifest(&proposed), read_manifest(&native));
    assert_eq!(
        std::fs::read_to_string(root.join("go.mod")).unwrap(),
        original
    );
    assert!(!root.join("go.sum").exists());
    let transaction = root.join(".struo/out/resolve-ready/transaction.json");
    let cold = std::fs::read(&transaction).unwrap();
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    assert_eq!(std::fs::read(&transaction).unwrap(), cold);
    let args = [
        "edit",
        "sources",
        "--file",
        ".struo/out/resolve-ready/transaction.json",
        "--outputs",
        ".struo/out/resolve-ready",
    ];
    write(
        &root.join("cmd/hello/new_import.go"),
        "package main\nimport _ \"example.com/unused\"\n",
    );
    let rejected = struo(root, &args);
    assert!(!rejected.status.success(), "{}", combined(&rejected));
    assert_eq!(
        std::fs::read_to_string(root.join("go.mod")).unwrap(),
        original
    );
    std::fs::remove_file(root.join("cmd/hello/new_import.go")).unwrap();
    write(
        &root.join("empty/new.go"),
        "package empty\nimport _ \"example.com/unused\"\n",
    );
    let rejected = struo(root, &args);
    assert!(!rejected.status.success(), "{}", combined(&rejected));
    assert_eq!(
        std::fs::read_to_string(root.join("go.mod")).unwrap(),
        original
    );
    std::fs::remove_file(root.join("empty/new.go")).unwrap();
    success(&struo(root, &args));
    let built = go_env(
        Command::new(&go).args(["run", "-mod=readonly", "./cmd/hello"]),
        &scratch,
    )
    .current_dir(root)
    .env("GOPROXY", "off")
    .output()
    .unwrap();
    success(&built);
    assert_eq!(String::from_utf8_lossy(&built.stdout), "alpha\n");
}

#[test]
fn go_graph_tidy_matches_native_import_reader_and_explicit_testdata_packages() {
    let Some(go) = go() else { return };
    let fixture = fixture(&go);
    let root = &fixture.workspace;
    let scratch = fixture.root.path().join("scratch");
    let mut manifest = std::fs::read_to_string(root.join("go.mod")).unwrap();
    for name in ["bomonly", "inline", "adjacent", "hidden"] {
        let path = format!("testdata/deps/{name}");
        write(
            &root.join(&path).join("go.mod"),
            &format!("module example.com/{name}\ngo 1.22\n"),
        );
        write(
            &root.join(&path).join("source.go"),
            &format!("package {name}\n"),
        );
        writeln!(
            manifest,
            "require example.com/{name} v1.0.0 // indirect\nreplace example.com/{name} => ./{path}"
        )
        .unwrap();
    }
    write(&root.join("go.mod"), &manifest);
    for (path, text) in [
        ("cmd/hello/bom.go", "\u{feff}// +build ignore\n\npackage main\nimport _ \"example.com/bomonly\"\n"),
        ("cmd/hello/inline.go", "/* license */ //go:build ignore\n\npackage main\nimport _ \"example.com/inline\"\n"),
        ("cmd/hello/adjacent_windows.go", "//go:build windows\n\npackage main\nimport (\"example.com/adjacent\" \"example.com/alpha\")\n"),
        ("cmd/hello/reached_test.go", "package main\nimport _ \"example.com/app/testdata/reached\"\n"),
        ("testdata/reached/source.go", "package reached\nimport _ \"example.com/hidden\"\n"),
    ] {
        write(&root.join(path), text);
    }
    write(
        &root.join("testdata/unreachable/broken.go"),
        "not Go source\n",
    );
    let original_sums = std::fs::read_to_string(root.join("go.sum")).unwrap();
    run(go_env(Command::new(&go).args(["mod", "tidy"]), &scratch)
        .current_dir(root)
        .env("GOPROXY", format!("file://{}", fixture.proxy.display())));
    let read_manifest = |directory: &Path| {
        let output = go_env(Command::new(&go).args(["mod", "edit", "-json"]), &scratch)
            .current_dir(directory)
            .output()
            .unwrap();
        success(&output);
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let expected = read_manifest(root);
    let expected_sums = std::fs::read_to_string(root.join("go.sum")).unwrap();
    write(&root.join("go.mod"), &manifest);
    write(&root.join("go.sum"), &original_sums);
    write(
        &root.join("struo.star"),
        r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "go.sum", "**/*.go"],
    operation = "tidy",
    propose_updates = True,
)
"#,
    );
    success(&struo(root, &["build", "--sandbox", "inputs", "resolve"]));
    let proposed = root.join(".struo/out/resolve-ready/proposed");
    assert_eq!(read_manifest(&proposed), expected);
    assert_eq!(
        std::fs::read_to_string(proposed.join("go.sum")).unwrap(),
        expected_sums
    );
    assert_eq!(
        std::fs::read_to_string(root.join("go.mod")).unwrap(),
        manifest
    );
    assert_eq!(
        std::fs::read_to_string(root.join("go.sum")).unwrap(),
        original_sums
    );
}

#[test]
fn go_graph_tidy_rejects_ambiguous_providers_even_without_buildable_files() {
    let Some(go) = go() else { return };
    for filename in ["source.go", "_hidden.go"] {
        let fixture = fixture(&go);
        let root = &fixture.workspace;
        let scratch = fixture.root.path().join("scratch");
        write(&root.join("greet/greet.go"), "package greet\n");
        write(&root.join("go.mod"), "module example.com/app\ngo 1.22\nrequire (\nexample.com/parent v1.0.0\nexample.com/parent/child v1.0.0\n)\nreplace example.com/parent => ./testdata/parent\nreplace example.com/parent/child => ./testdata/child\n");
        write(
            &root.join("cmd/hello/main.go"),
            "package main\nimport _ \"example.com/parent/child\"\nfunc main() {}\n",
        );
        write(
            &root.join("testdata/parent/go.mod"),
            "module example.com/parent\ngo 1.22\n",
        );
        write(
            &root.join("testdata/parent/child").join(filename),
            "//go:build ignore\n\npackage child\n",
        );
        write(
            &root.join("testdata/child/go.mod"),
            "module example.com/parent/child\ngo 1.22\n",
        );
        write(&root.join("testdata/child/source.go"), "package child\n");
        let native = go_env(Command::new(&go).args(["mod", "tidy"]), &scratch)
            .current_dir(root)
            .env("GOPROXY", "off")
            .output()
            .unwrap();
        assert!(!native.status.success(), "{}", combined(&native));
        assert!(
            combined(&native).contains("ambiguous import"),
            "{}",
            combined(&native)
        );
        write(
            &root.join("struo.star"),
            r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "go.sum", "**/*.go"],
    operation = "tidy",
    propose_updates = True,
)
"#,
        );
        let output = struo(root, &["build", "--sandbox", "inputs", "resolve"]);
        assert!(!output.status.success(), "{}", combined(&output));
        assert!(
            combined(&output).contains("go_import_ambiguous"),
            "{}",
            combined(&output)
        );
        assert!(!root
            .join(".struo/out/resolve-ready/transaction.json")
            .exists());
    }
}

#[test]
fn go_graph_tidy_loads_lazy_transitives_and_minimizes_test_only_roots() {
    let Some(go) = go() else { return };
    for (tests_only, horizon) in [(false, false), (true, false), (true, true)] {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("workspace");
        let scratch = root.path().join("scratch");
        let requirements = if tests_only && !horizon {
            "require (\nexample.com/a v1.0.0\nexample.com/b v1.2.0 // indirect\nexample.com/c v1.2.0 // indirect\n)\n"
        } else {
            "require example.com/a v1.0.0\n"
        };
        let manifest = format!("module example.com/app\ngo 1.22\n{requirements}replace example.com/a => ./testdata/a\nreplace example.com/b => ./testdata/b\nreplace example.com/c => ./testdata/c\n");
        write(&workspace.join("go.mod"), &manifest);
        write(
            &workspace.join("main.go"),
            if horizon {
                "package main\nimport (_ \"example.com/a\"; _ \"example.com/c\")\nfunc main() {}\n"
            } else {
                "package main\nimport _ \"example.com/a\"\nfunc main() {}\n"
            },
        );
        for (name, dependency, version) in [("a", "b", "v1.0.0"), ("b", "c", "v1.2.0")] {
            let extra = if name == "a" && horizon {
                "require example.com/c v1.0.0\n"
            } else {
                ""
            };
            write(&workspace.join(format!("testdata/{name}/go.mod")), &format!("module example.com/{name}\ngo 1.22\nrequire example.com/{dependency} {version}\n{extra}"));
            let source = if name == "a" && tests_only {
                "a_test.go"
            } else {
                "source.go"
            };
            write(
                &workspace.join(format!("testdata/{name}/{source}")),
                &if name == "b" && horizon {
                    "package b\n".to_string()
                } else {
                    format!("package {name}\nimport _ \"example.com/{dependency}\"\n")
                },
            );
            write(
                &workspace.join(format!("testdata/{name}/empty.go")),
                &format!("package {name}\n"),
            );
        }
        write(
            &workspace.join("testdata/c/go.mod"),
            "module example.com/c\ngo 1.22\n",
        );
        write(&workspace.join("testdata/c/source.go"), "package c\n");
        let native = go_env(Command::new(&go).args(["mod", "tidy"]), &scratch)
            .current_dir(&workspace)
            .env("GOPROXY", "off")
            .output()
            .unwrap();
        success(&native);
        let read_manifest = |directory: &Path| {
            let output = go_env(Command::new(&go).args(["mod", "edit", "-json"]), &scratch)
                .current_dir(directory)
                .output()
                .unwrap();
            success(&output);
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
        };
        let expected = read_manifest(&workspace);
        write(&workspace.join("go.mod"), &manifest);
        write(
            &workspace.join("struo.star"),
            r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "**/*.go"],
    operation = "tidy",
    propose_updates = True,
)
"#,
        );
        success(&struo(
            &workspace,
            &["build", "--sandbox", "inputs", "resolve"],
        ));
        assert_eq!(
            read_manifest(&workspace.join(".struo/out/resolve-ready/proposed")),
            expected,
            "tests_only={tests_only}, horizon={horizon}"
        );
    }
}

#[test]
fn go_graph_tidy_prefers_explicit_roots_over_unloaded_module_prefixes() {
    let Some(go) = go() else { return };
    for (ambiguous_prefix, fallback) in [(false, false), (true, false), (false, true)] {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("workspace");
        let scratch = root.path().join("scratch");
        let child = if fallback {
            ""
        } else {
            "example.com/parent/child v1.0.0\n"
        };
        let manifest = format!("module example.com/app\ngo 1.22\nrequire (\nexample.com/a v1.0.0\n{child})\nreplace example.com/a => ./testdata/a\nreplace example.com/parent => ./testdata/parent\nreplace example.com/parent/child => ./testdata/child\n");
        write(&workspace.join("go.mod"), &manifest);
        write(&workspace.join("main.go"), "package main\nimport (_ \"example.com/a\"; _ \"example.com/parent/child\")\nfunc main() {}\n");
        write(
            &workspace.join("testdata/a/go.mod"),
            if fallback {
                "module example.com/a\ngo 1.22\nrequire (\nexample.com/parent v1.0.0\nexample.com/parent/child v1.0.0\n)\n"
            } else {
                "module example.com/a\ngo 1.22\nrequire example.com/parent v1.0.0\n"
            },
        );
        write(&workspace.join("testdata/a/source.go"), "package a\n");
        write(
            &workspace.join("testdata/parent/go.mod"),
            if ambiguous_prefix {
                "module example.com/parent\ngo 1.22\n"
            } else {
                "module example.com/parent\ngo 1.22\nrequire example.com/parent/child v1.2.0\n"
            },
        );
        write(
            &workspace.join(if ambiguous_prefix {
                "testdata/parent/child/source.go"
            } else {
                "testdata/parent/source.go"
            }),
            "package child\n",
        );
        write(
            &workspace.join("testdata/child/go.mod"),
            "module example.com/parent/child\ngo 1.22\n",
        );
        write(
            &workspace.join("testdata/child/source.go"),
            "package child\n",
        );
        run(go_env(Command::new(&go).args(["mod", "tidy"]), &scratch)
            .current_dir(&workspace)
            .env("GOPROXY", "off"));
        let read_manifest = |directory: &Path| {
            let output = go_env(Command::new(&go).args(["mod", "edit", "-json"]), &scratch)
                .current_dir(directory)
                .output()
                .unwrap();
            success(&output);
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
        };
        let expected = read_manifest(&workspace);
        write(&workspace.join("go.mod"), &manifest);
        write(
            &workspace.join("struo.star"),
            r#"go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "**/*.go"],
    operation = "tidy",
    propose_updates = True,
)
"#,
        );
        success(&struo(
            &workspace,
            &["build", "--sandbox", "inputs", "resolve"],
        ));
        assert_eq!(
            read_manifest(&workspace.join(".struo/out/resolve-ready/proposed")),
            expected,
            "ambiguous_prefix={ambiguous_prefix}, fallback={fallback}"
        );
    }
}
