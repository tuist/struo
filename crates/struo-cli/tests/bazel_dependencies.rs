#![cfg(unix)]

use std::fmt::Write as _;
use std::path::Path;
use std::process::{Command, Output};

use sha2::Digest as _;

fn invoke_local(workspace: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(workspace)
        .args(args)
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .env_remove("TUIST_TOKEN")
        .output()
        .unwrap()
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn read_json(path: impl AsRef<Path>) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn preimage<'a>(proposal: &'a serde_json::Value, path: &str) -> &'a serde_json::Value {
    &proposal["reads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|read| read["path"] == path)
        .unwrap()["expected"]
}

/// The targets of `manifest` as a root `struo.star` that declares them for
/// `package`.
fn starlark(manifest: &serde_json::Value, package: &str) -> String {
    fn literal(value: &serde_json::Value) -> String {
        match value {
            serde_json::Value::Null => "None".to_owned(),
            serde_json::Value::Bool(true) => "True".to_owned(),
            serde_json::Value::Bool(false) => "False".to_owned(),
            serde_json::Value::Array(items) => {
                format!(
                    "[{}]",
                    items.iter().map(literal).collect::<Vec<_>>().join(", ")
                )
            }
            serde_json::Value::Object(fields) => {
                let fields = fields
                    .iter()
                    .map(|(key, field)| format!("{key:?}: {}", literal(field)));
                format!("{{{}}}", fields.collect::<Vec<_>>().join(", "))
            }
            scalar => scalar.to_string(),
        }
    }
    let mut source = String::from("def targets():\n");
    for target in manifest["target"].as_array().unwrap() {
        let mut fields = target.as_object().unwrap().clone();
        let kind = fields.remove("kind").unwrap();
        if let Some(serde_json::Value::Object(attrs)) = fields.remove("attrs") {
            fields.extend(attrs);
        }
        let fields = fields
            .iter()
            .map(|(key, field)| format!("{key} = {}", literal(field)));
        let fields = fields.collect::<Vec<_>>().join(", ");
        writeln!(source, "    {}({fields})", kind.as_str().unwrap()).unwrap();
    }
    source
        + &if package.is_empty() {
            "\ntargets()\n".to_owned()
        } else {
            format!("\ndirectory({package:?}, targets)\n")
        }
}

#[test]
fn bazel_workspace_only_builds_without_invoking_native_bazel() {
    use std::os::unix::fs::PermissionsExt as _;

    for marker in ["WORKSPACE", "WORKSPACE.bazel"] {
        for package in ["", "app"] {
            let workspace = tempfile::tempdir().unwrap();
            let home = tempfile::tempdir().unwrap();
            let root = workspace.path().join(package);
            std::fs::create_dir_all(&root).unwrap();
            let invoked = home.path().join("native-invoked");
            let executable = home.path().join("bazel");
            std::fs::write(
                &executable,
                format!("#!/bin/sh\ntouch '{}'\nexit 73\n", invoked.display()),
            )
            .unwrap();
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::write(root.join(marker), "workspace(name='app')\n").unwrap();
            let manifest = serde_json::json!({"target":[{"name":"native", "kind":"bazel_workspace", "attrs":{
                "bazel":executable.to_str().unwrap(), "resolver_inputs":[marker],
            }}]});
            std::fs::write(
                workspace.path().join("struo.star"),
                starlark(&manifest, package),
            )
            .unwrap();
            let target = if package.is_empty() {
                "native"
            } else {
                "app/native"
            };
            let output = invoke_local(
                workspace.path(),
                home.path(),
                &["build", target, "--format", "json"],
            );
            assert!(
                output.status.success(),
                "WORKSPACE-only Bazel build failed for {package}/{marker}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                !invoked.exists(),
                "native Bazel was invoked for {package}/{marker}"
            );
        }
    }
}

#[test]
fn bazel_workspace_rejects_protocol_flags_and_unlisted_native_configuration() {
    for package in ["", "app"] {
        let workspace = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let root = workspace.path().join(package);
        std::fs::create_dir_all(root.join("tools")).unwrap();
        std::fs::write(
            root.join("MODULE.bazel"),
            "module(name='app')\nlocal_path_override(module_name='bazel_tools', path='tools')\n",
        )
        .unwrap();
        std::fs::write(
            root.join("tools/MODULE.bazel"),
            "module(name='bazel_tools')\n",
        )
        .unwrap();
        let target = if package.is_empty() {
            "native"
        } else {
            "app/native"
        };
        for flag in [
            "--output=jsonproto",
            "--starlark:expr=1",
            "--noinclude_commandline",
            "",
        ] {
            let manifest = serde_json::json!({"target":[{
                "name":"native", "kind":"bazel_workspace", "attrs":{
                    "native_tool":{"install_base":"/missing", "bridge":"/missing", "driver":"/missing", "python":"/missing"},
                    "resolver_inputs":["MODULE.bazel", "tools/MODULE.bazel"],
                    "native_flags": if flag.is_empty() { vec![] } else { vec![flag] },
                },
            }]});
            std::fs::write(
                workspace.path().join("struo.star"),
                starlark(&manifest, package),
            )
            .unwrap();
            let expected = if flag.is_empty() {
                std::fs::write(root.join(".bazelrc"), "build --compilation_mode=opt\n").unwrap();
                "bazel_rc_graph_unsupported"
            } else {
                "bazel_native_configuration_flag_unsupported"
            };
            let output = invoke_local(
                workspace.path(),
                home.path(),
                &["build", target, "--format", "json"],
            );
            assert!(!output.status.success());
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(expected), "{package} {flag}: {stderr}");
        }
    }
}

#[test]
#[ignore = "requires the pinned native Bazel bridge and OS read-only-workspace confinement"]
fn bazel_workspace_builds_selected_local_sources_without_native_selection() {
    for package in ["", "app"] {
        run_bazel_workspace_build(package);
    }
}

#[test]
#[ignore = "requires the pinned native Bazel bridge and OS read-only-workspace confinement"]
fn bazel_workspace_materializes_patched_registry_sources_without_native_selection() {
    run_bazel_registry_build(false);
}

#[test]
#[ignore = "requires the pinned native Bazel bridge and OS read-only-workspace confinement"]
fn bazel_workspace_preserves_unused_dangling_registry_symlinks() {
    run_bazel_registry_build(true);
}

#[test]
#[ignore = "requires the pinned native Bazel bridge and OS read-only-workspace confinement"]
fn bazel_compiles_while_an_unrelated_registry_source_is_held() {
    run_bazel_registry_overlap(false);
    run_bazel_registry_overlap(true);
}

#[allow(clippy::too_many_lines)]
fn run_bazel_registry_overlap(shared_source: bool) {
    use std::io::{Read as _, Write as _};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let workspace = tempfile::tempdir().unwrap();
    let registry = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let install = std::env::var("STRUO_BAZEL_INSTALL_BASE").unwrap();
    let tools = Path::new(&install).join("embedded_tools/tools/build_defs/repo");
    for entry in walkdir::WalkDir::new(&tools) {
        let entry = entry.unwrap();
        let destination = root
            .join("tools/tools/build_defs/repo")
            .join(entry.path().strip_prefix(&tools).unwrap());
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(destination).unwrap();
        } else {
            std::fs::copy(entry.path(), destination).unwrap();
        }
    }
    std::fs::write(
        root.join("tools/MODULE.bazel"),
        "module(name='bazel_tools')\n",
    )
    .unwrap();
    let mut archives = std::collections::BTreeMap::new();
    for name in ["fast", "slow"] {
        let module = registry.path().join(format!("modules/{name}/1"));
        std::fs::create_dir_all(&module).unwrap();
        std::fs::write(
            module.join("MODULE.bazel"),
            format!("module(name='{name}', version='1')\n"),
        )
        .unwrap();
        let mut archive = tar::Builder::new(Vec::new());
        for (path, body) in [
            ("BUILD.bazel", "exports_files(['value.c'])\n".into()),
            (
                "value.c",
                format!("int {name}_answer(void) {{ return 41; }}\n"),
            ),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            archive
                .append_data(&mut header, path, body.as_bytes())
                .unwrap();
        }
        let archive = archive.into_inner().unwrap();
        std::fs::write(module.join("source.json"), serde_json::to_vec(&serde_json::json!({
            "url":format!("http://{address}/{name}.tar"), "archive_type":"tar", "strip_prefix":"",
            "integrity":format!("sha256-{}", {
                use base64::Engine as _;
                base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(&archive))
            }),
        })).unwrap()).unwrap();
        archives.insert(name, archive);
    }
    std::fs::write(root.join("MODULE.bazel"), format!("module(name='app')\nbazel_dep(name='fast', version='1')\nbazel_dep(name='slow', version='1')\nsingle_version_override(module_name='fast', registry='file://{registry}')\nsingle_version_override(module_name='slow', registry='file://{registry}')\nlocal_path_override(module_name='bazel_tools', path='tools')\n", registry=registry.path().display())).unwrap();
    let lock = b"{\"lockFileVersion\":28,\"registryFileHashes\":{}}\n";
    std::fs::write(root.join("MODULE.bazel.lock"), lock).unwrap();
    std::fs::write(root.join("compile.bzl"), "def _impl(ctx):\n    out = ctx.actions.declare_file(ctx.label.name + '.s')\n    ctx.actions.run(executable='/usr/bin/cc', arguments=['-S', ctx.file.src.path, '-o', out.path], inputs=[ctx.file.src], outputs=[out])\n    return [DefaultInfo(files=depset([out]))]\ncompile = rule(implementation=_impl, attrs={'src':attr.label(allow_single_file=True)})\n").unwrap();
    let fast_source = if shared_source { "slow" } else { "fast" };
    std::fs::write(root.join("BUILD.bazel"), format!("load(':compile.bzl', 'compile')\nplatform(name='host')\ncompile(name='fast', src='@{fast_source}//:value.c')\ncompile(name='slow', src='@slow//:value.c')\n")).unwrap();
    let manifest = serde_json::json!({"target":[{"name":"native", "kind":"bazel_workspace", "attrs":{
        "bazel":"/NATIVE_SELECTION_MUST_NOT_RUN", "resolver_inputs":["MODULE.bazel", "MODULE.bazel.lock", "tools/MODULE.bazel"],
        "native_flags":["--host_platform=//:host", "--platforms=//:host"],
        "native_tool":{"install_base":install, "bridge":std::env::var("STRUO_BAZEL_BRIDGE_CLASSPATH").unwrap(), "driver":Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/bazel/driver.py").canonicalize().unwrap().to_str().unwrap(), "python":std::env::var("STRUO_BAZEL_PYTHON").unwrap_or_else(|_| "/usr/bin/python3".into())},
    }}]});
    std::fs::write(workspace.path().join("struo.star"), starlark(&manifest, "")).unwrap();
    let stopped = AtomicBool::new(false);
    let slow_started = AtomicBool::new(false);
    let compiled_before_release = AtomicBool::new(false);
    let fast_assembly = || {
        walkdir::WalkDir::new(root.join(".struo/out"))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file() && entry.file_name() == "fast.s")
            .find_map(|entry| {
                std::fs::read_to_string(entry.path())
                    .ok()
                    .filter(|text| text.contains("_answer"))
            })
    };
    let output = std::thread::scope(|scope| {
        let server = scope.spawn(|| {
            let deadline = Instant::now() + Duration::from_secs(120);
            let mut handlers = Vec::new();
            while !stopped.load(Ordering::SeqCst) && Instant::now() < deadline {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                };
                let (stopped, slow_started, compiled_before_release, archives, fast_assembly) = (
                    &stopped,
                    &slow_started,
                    &compiled_before_release,
                    &archives,
                    &fast_assembly,
                );
                let handler = scope.spawn(move || {
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut request = [0; 4096];
                    let count = stream.read(&mut request).unwrap();
                    let request = String::from_utf8_lossy(&request[..count]);
                    let slow = request.starts_with("GET /slow.tar ");
                    assert!(slow || request.starts_with("GET /fast.tar "), "{request}");
                    let timeout = if shared_source { 1 } else { 45 };
                    let deadline = Instant::now() + Duration::from_secs(timeout);
                    if slow {
                        slow_started.store(true, Ordering::SeqCst);
                        while !stopped.load(Ordering::SeqCst) && Instant::now() < deadline {
                            if fast_assembly().is_some() {
                                compiled_before_release.store(true, Ordering::SeqCst);
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(25));
                        }
                    } else {
                        while !slow_started.load(Ordering::SeqCst)
                            && !stopped.load(Ordering::SeqCst)
                            && Instant::now() < deadline
                        {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    }
                    let bytes = &archives[if slow { "slow" } else { "fast" }];
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bytes.len()
                    )
                    .unwrap();
                    stream.write_all(bytes).unwrap();
                });
                handlers.push(handler);
            }
            for handler in handlers {
                handler.join().unwrap();
            }
        });
        let output = invoke_local(root, home.path(), &["build", "native"]);
        stopped.store(true, Ordering::SeqCst);
        server.join().unwrap();
        output
    });
    assert_success(&output);
    assert!(
        slow_started.load(Ordering::SeqCst),
        "slow archive must actually be requested"
    );
    assert_eq!(
        compiled_before_release.load(Ordering::SeqCst),
        !shared_source,
        "fast compilation must overlap only when its own source is available"
    );
    assert!(fast_assembly()
        .unwrap()
        .contains(&format!("{fast_source}_answer")));
    let slow = walkdir::WalkDir::new(root.join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .find(|entry| entry.file_type().is_file() && entry.file_name() == "slow.s")
        .unwrap();
    assert!(std::fs::read_to_string(slow.path())
        .unwrap()
        .contains("slow_answer"));
    assert_eq!(std::fs::read(root.join("MODULE.bazel.lock")).unwrap(), lock);
}

#[test]
#[ignore = "requires the pinned native Bazel bridge and OS read-only-workspace confinement"]
#[allow(clippy::too_many_lines)]
fn bazel_workspace_demands_individual_direct_repository_rules() {
    let workspace = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::create_dir(root.join("tools")).unwrap();
    std::fs::write(
        root.join("tools/MODULE.bazel"),
        "module(name='bazel_tools')\n",
    )
    .unwrap();
    std::fs::write(root.join("MODULE.bazel"), "module(name='app')\nlocal_path_override(module_name='bazel_tools', path='tools')\nwrite = use_repo_rule('@//:repo.bzl', 'write')\nwrite(name='generated', source=':seed.txt', settings={'z':'last','a':'first'})\nwrite(name='unused', source=':missing.txt')\n").unwrap();
    std::fs::write(root.join("seed.txt"), "direct repository source\n").unwrap();
    std::fs::write(root.join("repo.bzl"), "def _impl(ctx):\n    ctx.file('data.txt', ctx.read(ctx.attr.source) + ','.join(ctx.attr.settings.keys()) + '\\n' + ctx.os.environ.get('REPO_TEXT', 'wrong') + '\\n', executable=False)\n    ctx.file('BUILD.bazel', \"exports_files(['data.txt'])\\n\", executable=False)\nwrite = repository_rule(implementation=_impl, attrs={'source':attr.label(mandatory=True), 'settings':attr.string_dict()}, environ=['REPO_TEXT'])\n").unwrap();
    std::fs::write(root.join("rules.bzl"), "def _impl(ctx):\n    out = ctx.actions.declare_file(ctx.label.name + '.txt')\n    ctx.actions.run(executable='/bin/cp', arguments=[ctx.file.src.path, out.path], inputs=[ctx.file.src], outputs=[out])\n    return [DefaultInfo(files=depset([out]))]\ncopy_file = rule(implementation=_impl, attrs={'src':attr.label(allow_single_file=True)})\n").unwrap();
    let build = "load(':rules.bzl', 'copy_file')\nexports_files(['seed.txt'])\nplatform(name='host')\ncopy_file(name='copy', src='@generated//:data.txt')\n";
    std::fs::write(root.join("BUILD.bazel"), build).unwrap();
    let manifest = serde_json::json!({"target":[{"name":"native", "kind":"bazel_workspace", "attrs":{
        "bazel":"/NATIVE_SELECTION_MUST_NOT_RUN", "resolver_inputs":["MODULE.bazel", "tools/MODULE.bazel"], "native_flags":["--host_platform=//:host", "--platforms=//:host", "--repo_env=REPO_TEXT"], "env":{"REPO_TEXT":"expected"},
        "native_tool":{"install_base":std::env::var("STRUO_BAZEL_INSTALL_BASE").unwrap(), "bridge":std::env::var("STRUO_BAZEL_BRIDGE_CLASSPATH").unwrap(), "driver":Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/bazel/driver.py").canonicalize().unwrap().to_str().unwrap(), "python":std::env::var("STRUO_BAZEL_PYTHON").unwrap_or_else(|_| "/usr/bin/python3".into())},
    }}]});
    std::fs::write(workspace.path().join("struo.star"), starlark(&manifest, "")).unwrap();
    assert_success(&invoke_local(root, home.path(), &["build", "bz_copy"]));
    assert!(walkdir::WalkDir::new(root.join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|entry| entry.file_name() == "copy.txt"
            && std::fs::read(entry.path()).unwrap()
                == b"direct repository source\nz,a\nexpected\n"));
    assert!(!root.join("MODULE.bazel.lock").exists());
    std::fs::write(root.join("seed.txt"), "changed direct source\n").unwrap();
    let config = root.join("struo.star");
    let mut manifest = manifest.clone();
    manifest["target"][0]["attrs"]["native_flags"] = serde_json::Value::Array(vec![
        "--host_platform=//:host".into(),
        "--platforms=//:host".into(),
        "--repo_env=REPO_TEXT=first".into(),
        "--repo_env=REPO_TEXT=updated".into(),
    ]);
    std::fs::write(&config, starlark(&manifest, "")).unwrap();
    assert_success(&invoke_local(root, home.path(), &["build", "bz_copy"]));
    assert!(walkdir::WalkDir::new(root.join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|entry| entry.file_name() == "copy.txt"
            && std::fs::read(entry.path()).unwrap() == b"changed direct source\nz,a\nupdated\n"));
    std::fs::write(
        root.join("BUILD.bazel"),
        build.replace("@generated//", "@unused//"),
    )
    .unwrap();
    assert!(!invoke_local(root, home.path(), &["build", "bz_copy"])
        .status
        .success());
    std::fs::create_dir(root.join("lib")).unwrap();
    std::fs::write(root.join("lib/MODULE.bazel"), "module(name='lib')\nwrite = use_repo_rule('//:repo.bzl', 'write')\nwrite(name='generated', source=':seed.txt', settings={'lib':'value'})\nunused = use_repo_rule('@//:repo.bzl', 'write')\nunused(name='unused', source=':seed.txt')\n").unwrap();
    std::fs::copy(root.join("repo.bzl"), root.join("lib/repo.bzl")).unwrap();
    std::fs::write(root.join("lib/seed.txt"), "dependency-owned source\n").unwrap();
    std::fs::write(root.join("lib/BUILD.bazel"), "exports_files(['seed.txt'])\nfilegroup(name='forward', srcs=['@generated//:data.txt'], visibility=['//visibility:public'])\n").unwrap();
    let module = root.join("MODULE.bazel");
    std::fs::write(
        &module,
        std::fs::read_to_string(&module).unwrap()
            + "bazel_dep(name='lib')\nlocal_path_override(module_name='lib', path='lib')\n",
    )
    .unwrap();
    std::fs::write(
        root.join("BUILD.bazel"),
        build.replace("@generated//:data.txt", "@lib//:forward"),
    )
    .unwrap();
    let mut manifest = manifest;
    manifest["target"][0]["attrs"]["resolver_inputs"]
        .as_array_mut()
        .unwrap()
        .push("lib/MODULE.bazel".into());
    std::fs::write(&config, starlark(&manifest, "")).unwrap();
    assert_success(&invoke_local(root, home.path(), &["build", "bz_copy"]));
    assert!(walkdir::WalkDir::new(root.join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|entry| entry.file_name() == "copy.txt"
            && std::fs::read(entry.path()).unwrap() == b"dependency-owned source\nlib\nupdated\n"));
    let build_path = root.join("lib/BUILD.bazel");
    let dependency_build = std::fs::read_to_string(&build_path).unwrap();
    std::fs::write(
        &build_path,
        dependency_build.replace("@generated//", "@unused//"),
    )
    .unwrap();
    let rejected = invoke_local(root, home.path(), &["build", "bz_copy"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("@//"));
    std::fs::write(&build_path, dependency_build).unwrap();
    let module = root.join("lib/MODULE.bazel");
    let declaration = std::fs::read_to_string(&module).unwrap();
    std::fs::write(
        &module,
        declaration.replace("'//:repo.bzl'", "'@//:repo.bzl'"),
    )
    .unwrap();
    let rejected = invoke_local(root, home.path(), &["build", "bz_copy"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("@//"));
    std::fs::write(
        &module,
        declaration.replace("'//:repo.bzl'", "'@@//:repo.bzl'"),
    )
    .unwrap();
    assert_success(&invoke_local(root, home.path(), &["build", "bz_copy"]));
    std::fs::write(root.join("MODULE.bazel"), "module(name='app')\nlocal_path_override(module_name='bazel_tools', path='tools')\ne=use_extension('//:extension.bzl', 'files')\ne.item(source=':seed.txt', settings={'z':'last','a':'first'})\nuse_repo(e, 'generated', 'unused')\n").unwrap();
    std::fs::write(root.join("seed.txt"), "extension source\n").unwrap();
    std::fs::write(root.join("repo.bzl"), "def _impl(ctx):\n    ctx.file('data.txt', ctx.read(ctx.attr.source) + ','.join(ctx.attr.settings.keys()) + '\\n' + ctx.os.environ.get('REPO_TEXT', 'wrong') + '\\n', executable=False)\n    build = \"alias(name='data.txt', actual='@sibling//:data.txt', visibility=['//visibility:public'])\\n\" if ctx.attr.forward else \"exports_files(['data.txt'])\\n\"\n    ctx.file('BUILD.bazel', build, executable=False)\nwrite = repository_rule(implementation=_impl, attrs={'source':attr.label(mandatory=True), 'settings':attr.string_dict(), 'forward':attr.bool()}, environ=['REPO_TEXT'])\n").unwrap();
    std::fs::write(root.join("extension.bzl"), "load('//:repo.bzl', 'write')\ndef _impl(ctx):\n    for mod in ctx.modules:\n        for tag in mod.tags.item:\n            write(name='sibling', source=tag.source, settings=tag.settings)\n            write(name='generated', source=tag.source, forward=True)\n    write(name='unused', source='//:missing.txt')\nfiles = module_extension(implementation=_impl, tag_classes={'item':tag_class(attrs={'source':attr.label(), 'settings':attr.string_dict()})})\n").unwrap();
    std::fs::write(
        root.join("BUILD.bazel"),
        build.replace("@generated//", "@@+files+sibling//"),
    )
    .unwrap();
    assert_success(&invoke_local(root, home.path(), &["build", "bz_copy"]));
    assert!(walkdir::WalkDir::new(root.join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|entry| entry.file_name() == "copy.txt"
            && std::fs::read(entry.path()).unwrap() == b"extension source\nz,a\nupdated\n"));
    std::fs::write(root.join("BUILD.bazel"), build).unwrap();
    assert_success(&invoke_local(root, home.path(), &["build", "bz_copy"]));
    let evaluated = walkdir::WalkDir::new(root.join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name() == "stdout.txt")
        .filter_map(|entry| {
            serde_json::from_slice::<serde_json::Value>(&std::fs::read(entry.path()).unwrap()).ok()
        })
        .find(|value| {
            value["unique_name"] == "+files" && value["lockFileInfo"]["entry"].is_object()
        })
        .unwrap();
    let mut entry = evaluated["lockFileInfo"]["entry"].clone();
    entry["generatedRepoSpecs"]["sibling"]["attributes"]["source"] =
        serde_json::json!("@@//:locked.txt");
    entry["generatedRepoSpecs"]["sibling"]["attributes"]["settings"] =
        serde_json::json!({"z":"last","a":"first"});
    let lock = serde_json::to_string(&serde_json::json!({"lockFileVersion":28,"registryFileHashes":{},"selectedYankedVersions":{},"moduleExtensions":{"//:extension.bzl%files":{evaluated["lockFileInfo"]["factor"].as_str().unwrap():entry}}})).unwrap().replace("\"settings\":{\"a\":\"first\",\"z\":\"last\"}", "\"settings\":{\"z\":\"last\",\"a\":\"first\"}").into_bytes();
    std::fs::write(root.join("MODULE.bazel.lock"), &lock).unwrap();
    std::fs::write(root.join("locked.txt"), "locked extension source\n").unwrap();
    manifest["target"][0]["attrs"]["resolver_inputs"]
        .as_array_mut()
        .unwrap()
        .push("MODULE.bazel.lock".into());
    std::fs::write(&config, starlark(&manifest, "")).unwrap();
    assert_success(&invoke_local(root, home.path(), &["build", "bz_copy"]));
    assert!(walkdir::WalkDir::new(root.join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|entry| entry.file_name() == "copy.txt"
            && std::fs::read(entry.path()).unwrap() == b"locked extension source\nz,a\nupdated\n"));
    assert_eq!(std::fs::read(root.join("MODULE.bazel.lock")).unwrap(), lock);
    let extension = root.join("extension.bzl");
    std::fs::write(&extension, std::fs::read_to_string(&extension).unwrap() + "\ndef _other(ctx):\n    write(name='hidden', source='//:seed.txt', settings={'b':'source'})\nother = module_extension(implementation=_other)\ndef _unrelated(ctx):\n    fail('UNRELATED_EXTENSION_MUST_NOT_RUN')\nunrelated = module_extension(implementation=_unrelated)\n").unwrap();
    let module = root.join("MODULE.bazel");
    std::fs::write(
        &module,
        std::fs::read_to_string(&module)
            .unwrap()
            .replace("source=':seed.txt'", "source='@@+other+hidden//:data.txt'")
            + "b=use_extension('//:extension.bzl', 'other')\nc=use_extension('//:extension.bzl', 'unrelated')\n",
    )
    .unwrap();
    assert_success(&invoke_local(root, home.path(), &["build", "bz_copy"]));
    assert!(walkdir::WalkDir::new(root.join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|entry| entry.file_name() == "copy.txt"
            && std::fs::read(entry.path()).unwrap()
                == b"extension source\nb\nupdated\nz,a\nupdated\n"));
    assert_eq!(std::fs::read(root.join("MODULE.bazel.lock")).unwrap(), lock);
}

#[allow(clippy::too_many_lines)]
fn run_bazel_registry_build(dangling_link: bool) {
    let workspace = tempfile::tempdir().unwrap();
    let registry = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let module = registry.path().join("modules/lib/1");
    std::fs::create_dir_all(module.join("patches")).unwrap();
    std::fs::create_dir_all(module.join("overlay")).unwrap();
    let install = std::env::var("STRUO_BAZEL_INSTALL_BASE").unwrap();
    let tools = Path::new(&install).join("embedded_tools/tools/build_defs/repo");
    for entry in walkdir::WalkDir::new(&tools) {
        let entry = entry.unwrap();
        let destination = root
            .join("tools/tools/build_defs/repo")
            .join(entry.path().strip_prefix(&tools).unwrap());
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(destination).unwrap();
        } else {
            std::fs::copy(entry.path(), destination).unwrap();
        }
    }
    std::fs::write(
        root.join("tools/MODULE.bazel"),
        "module(name='bazel_tools')\n",
    )
    .unwrap();
    std::fs::write(
        module.join("MODULE.bazel"),
        "module(name='lib', version='1')\n",
    )
    .unwrap();
    std::fs::create_dir_all(registry.path().join("modules/unused/1")).unwrap();
    std::fs::write(
        registry.path().join("modules/unused/1/MODULE.bazel"),
        "module(name='unused', version='1')\n",
    )
    .unwrap();
    std::fs::write(root.join("MODULE.bazel"), format!("module(name='app')\nbazel_dep(name='lib', version='1')\nbazel_dep(name='unused', version='1')\nsingle_version_override(module_name='lib', registry='file://{registry}')\nsingle_version_override(module_name='unused', registry='file://{registry}')\nlocal_path_override(module_name='bazel_tools', path='tools')\n", registry=registry.path().display())).unwrap();
    let registry_metadata = " \n\t";
    std::fs::write(
        registry.path().join("bazel_registry.json"),
        registry_metadata,
    )
    .unwrap();
    let mut hashes = serde_json::Map::new();
    hashes.insert(
        format!(
            "file://{}/modules/unused/1/source.json",
            registry.path().display()
        ),
        serde_json::json!("not found"),
    );
    hashes.insert(
        format!("file://{}/bazel_registry.json", registry.path().display()),
        hex::encode(sha2::Sha256::digest(registry_metadata.as_bytes())).into(),
    );
    let lock =
        serde_json::to_vec(&serde_json::json!({"lockFileVersion":28, "registryFileHashes":hashes}))
            .unwrap();
    std::fs::write(root.join("MODULE.bazel.lock"), &lock).unwrap();
    let archive_path = registry.path().join("lib.tar");
    let mut archive = tar::Builder::new(std::fs::File::create(&archive_path).unwrap());
    for (path, bytes) in [
        ("pkg/data.txt", "archive source\n"),
        (
            "pkg/MODULE.bazel",
            "fail('ARCHIVE_MODULE_MUST_BE_REPLACED')\n",
        ),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        archive
            .append_data(&mut header, path, bytes.as_bytes())
            .unwrap();
    }
    if dangling_link {
        let mut link = tar::Header::new_gnu();
        link.set_entry_type(tar::EntryType::Symlink);
        link.set_size(0);
        link.set_mode(0o777);
        link.set_link_name("missing.txt").unwrap();
        link.set_cksum();
        archive
            .append_data(&mut link, "pkg/unrelated-link", std::io::empty())
            .unwrap();
    }
    archive.finish().unwrap();
    let first_patch =
        "--- a/data.txt\n+++ b/data.txt\n@@ -1 +1 @@\n-archive source\n+intermediate source\n";
    let patch = "--- a/data.txt\n+++ b/data.txt\n@@ -1 +1 @@\n-intermediate source\n+patched registry source\n";
    let overlay = "exports_files(['data.txt'])\n";
    std::fs::write(module.join("patches/z.patch"), first_patch).unwrap();
    std::fs::write(module.join("patches/a.patch"), patch).unwrap();
    std::fs::write(module.join("overlay/BUILD.bazel"), overlay).unwrap();
    let integrity = |bytes: &[u8]| {
        use base64::Engine as _;
        format!(
            "sha256-{}",
            base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(bytes))
        )
    };
    let mut source = serde_json::to_string(&serde_json::json!({
        "url":format!("file://{}", archive_path.display()), "integrity":integrity(&std::fs::read(&archive_path).unwrap()), "archive_type":"tar", "strip_prefix":"pkg", "patch_strip":1,
        "overlay":{"BUILD.bazel":integrity(overlay.as_bytes())},
    })).unwrap();
    source.pop();
    let source = format!(
        "{source},\"patches\":{{\"z.patch\":{},\"a.patch\":{}}}}}",
        serde_json::to_string(&integrity(first_patch.as_bytes())).unwrap(),
        serde_json::to_string(&integrity(patch.as_bytes())).unwrap(),
    );
    std::fs::write(module.join("source.json"), source).unwrap();
    std::fs::write(root.join("rules.bzl"), "def _impl(ctx):\n    out = ctx.actions.declare_file(ctx.label.name + '.txt')\n    ctx.actions.run(executable='/bin/cp', arguments=[ctx.file.src.path, out.path], inputs=[ctx.file.src], outputs=[out])\n    return [DefaultInfo(files=depset([out]))]\ncopy_file = rule(implementation=_impl, attrs={'src':attr.label(allow_single_file=True)})\n").unwrap();
    std::fs::write(root.join("BUILD.bazel"), "load(':rules.bzl', 'copy_file')\nplatform(name='host')\ncopy_file(name='copy', src='@lib//:data.txt')\n").unwrap();
    let manifest = serde_json::json!({"target":[{"name":"native", "kind":"bazel_workspace", "attrs":{
        "bazel":"/NATIVE_SELECTION_MUST_NOT_RUN", "resolver_inputs":["MODULE.bazel", "MODULE.bazel.lock", "tools/MODULE.bazel"], "native_flags":["--host_platform=//:host", "--platforms=//:host"],
        "native_tool":{"install_base":install, "bridge":std::env::var("STRUO_BAZEL_BRIDGE_CLASSPATH").unwrap(), "driver":Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/bazel/driver.py").canonicalize().unwrap().to_str().unwrap(), "python":std::env::var("STRUO_BAZEL_PYTHON").unwrap_or_else(|_| "/usr/bin/python3".into())},
    }}]});
    std::fs::write(workspace.path().join("struo.star"), starlark(&manifest, "")).unwrap();
    assert_success(&invoke_local(root, home.path(), &["build", "bz_copy"]));
    let output = walkdir::WalkDir::new(root.join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .find(|entry| entry.file_type().is_file() && entry.file_name() == "copy.txt")
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(output.path()).unwrap(),
        "patched registry source\n"
    );
    assert_eq!(std::fs::read(root.join("MODULE.bazel.lock")).unwrap(), lock);
    std::fs::remove_dir_all(registry.path()).unwrap();
    std::fs::remove_dir_all(root.join(".struo/out")).unwrap();
    assert_success(&invoke_local(root, home.path(), &["build", "bz_copy"]));
    assert_eq!(
        std::fs::read_to_string(output.path()).unwrap(),
        "patched registry source\n"
    );
    assert_eq!(std::fs::read(root.join("MODULE.bazel.lock")).unwrap(), lock);
    std::fs::write(root.join("BUILD.bazel"), "load(':rules.bzl', 'copy_file')\nplatform(name='host')\ncopy_file(name='copy', src='@unused//:data.txt')\n").unwrap();
    let output = invoke_local(root, home.path(), &["build", "bz_copy", "--format", "json"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("bazel_registry_source_missing"));
}

#[allow(clippy::too_many_lines)]
fn run_bazel_workspace_build(package: &str) {
    let workspace = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let package_root = workspace.path().join(package);
    std::fs::create_dir_all(&package_root).unwrap();
    if !package.is_empty() {
        std::fs::write(workspace.path().join("BUILD.bazel"), "ROOT_DECOY\n").unwrap();
    }
    let target = if package.is_empty() {
        "bz_copy"
    } else {
        "app/bz_copy"
    };
    for (directory, name) in [("tools", "bazel_tools"), ("lib", "lib")] {
        let root = package_root.join(directory);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("MODULE.bazel"),
            format!("module(name='{name}')\n"),
        )
        .unwrap();
        std::fs::write(root.join("BUILD.bazel"), "exports_files(['data.txt'])\n").unwrap();
        std::fs::write(root.join("data.txt"), "selected local source\n").unwrap();
    }
    std::fs::write(package_root.join("MODULE.bazel"), "module(name='app')\nbazel_dep(name='lib', version='1')\nlocal_path_override(module_name='lib', path='lib')\nlocal_path_override(module_name='bazel_tools', path='tools')\n").unwrap();
    std::fs::write(package_root.join("rules.bzl"), r"def _impl(ctx):
    out = ctx.actions.declare_file(ctx.label.name + '.txt')
    ctx.actions.run(executable='/bin/cp', arguments=[ctx.file.src.path, out.path], inputs=[ctx.file.src], outputs=[out])
    names = ctx.actions.declare_file(ctx.label.name + '.names')
    ctx.actions.write(names, ','.join([f.basename for f in ctx.files.srcs]))
    validation = ctx.actions.declare_file(ctx.label.name + '.validated')
    ctx.actions.write(validation, 'validated')
    extra = ctx.actions.declare_file(ctx.label.name + '.debug')
    ctx.actions.run(executable='/usr/bin/false', outputs=[extra])
    return [DefaultInfo(files=depset([out, names])), OutputGroupInfo(_validation=depset([validation]), debug=depset([extra]))]
copy_file = rule(implementation=_impl, attrs={'src': attr.label(allow_single_file=True), 'srcs': attr.label_list(allow_files=True)})

def _cross(ctx):
    out = ctx.actions.declare_file('cross.out')
    ctx.actions.write(out, ctx.bin_dir.path)
    return [DefaultInfo(files=depset([out]))]
cross_rule = rule(implementation=_cross, attrs={'other': attr.label(cfg='exec')})
").unwrap();
    std::fs::write(package_root.join("a.dat"), [0xff, 0x00]).unwrap();
    std::fs::create_dir(package_root.join("third_party")).unwrap();
    std::fs::write(package_root.join("third_party/z.dat"), [0xfe, 0x00]).unwrap();
    std::fs::write(
        package_root.join("BUILD.bazel"),
        "load(':rules.bzl', 'copy_file', 'cross_rule')\nplatform(name='host')\ncopy_file(name='copy', src='@lib//:data.txt', srcs=glob(['*.dat', 'third_party/*.dat']))\ncopy_file(name='unused', src='missing.txt')\ntest_suite(name='empty', tags=['manual'])\nconfig_setting(name='opt', values={'compilation_mode':'opt'})\ncross_rule(name='cross', other=select({':opt': None, '//conditions:default': ':cross'}), tags=['manual'])\n",
    )
    .unwrap();
    let manifest = serde_json::json!({"target":[{
        "name":"native", "kind":"bazel_workspace",
        "attrs":{
            "bazel":"/NATIVE_SELECTION_MUST_NOT_RUN",
            "resolver_inputs":["MODULE.bazel", "BUILD.bazel", "rules.bzl", "lib/MODULE.bazel", "tools/MODULE.bazel"],
            "native_flags":["--host_platform=//:host", "--platforms=//:host"],
            "native_tool":{
                "install_base":std::env::var("STRUO_BAZEL_INSTALL_BASE").unwrap(),
                "bridge":std::env::var("STRUO_BAZEL_BRIDGE_CLASSPATH").unwrap(),
                "driver":Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/bazel/driver.py").canonicalize().unwrap().to_str().unwrap(),
                "python":std::env::var("STRUO_BAZEL_PYTHON").unwrap_or_else(|_| "/usr/bin/python3".into()),
            },
        },
    }]});
    std::fs::write(
        workspace.path().join("struo.star"),
        starlark(&manifest, package),
    )
    .unwrap();
    let output = invoke_local(workspace.path(), home.path(), &["build", target]);
    assert_success(&output);
    let output = walkdir::WalkDir::new(workspace.path().join(".struo/out"))
        .into_iter()
        .filter_map(Result::ok)
        .find(|entry| entry.file_type().is_file() && entry.file_name() == "copy.txt")
        .expect("the graph-owned action must execute, not just settle metadata");
    assert_eq!(
        std::fs::read_to_string(output.path()).unwrap(),
        "selected local source\n"
    );
    let names = output.path().with_extension("names");
    assert_eq!(std::fs::read_to_string(&names).unwrap(), "a.dat,z.dat");
    assert_eq!(
        std::fs::read_to_string(output.path().with_extension("validated")).unwrap(),
        "validated"
    );
    assert!(!workspace
        .path()
        .join(".struo/out")
        .join(package)
        .join("bz_unused_analysis_0")
        .exists());
    std::fs::write(package_root.join("b.dat"), "second").unwrap();
    assert_success(&invoke_local(
        workspace.path(),
        home.path(),
        &["build", target],
    ));
    assert_eq!(
        std::fs::read_to_string(&names).unwrap(),
        "a.dat,b.dat,z.dat"
    );
    std::fs::remove_file(package_root.join("a.dat")).unwrap();
    std::fs::write(package_root.join("lib/data.txt"), "changed local source\n").unwrap();
    assert_success(&invoke_local(
        workspace.path(),
        home.path(),
        &["build", target],
    ));
    assert_eq!(std::fs::read_to_string(&names).unwrap(), "b.dat,z.dat");
    assert_eq!(
        std::fs::read_to_string(output.path()).unwrap(),
        "changed local source\n"
    );
    assert!(!package_root.join("MODULE.bazel.lock").exists());
    let empty = if package.is_empty() {
        "bz_empty"
    } else {
        "app/bz_empty"
    };
    assert_success(&invoke_local(
        workspace.path(),
        home.path(),
        &["build", empty],
    ));
    let cross = if package.is_empty() {
        "bz_cross"
    } else {
        "app/bz_cross"
    };
    assert_success(&invoke_local(
        workspace.path(),
        home.path(),
        &["build", cross],
    ));
    let cross_outputs: std::collections::BTreeSet<_> =
        walkdir::WalkDir::new(workspace.path().join(".struo/out").join(cross))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file() && entry.file_name() == "cross.out")
            .map(|entry| std::fs::read_to_string(entry.path()).unwrap())
            .collect();
    assert_eq!(cross_outputs.len(), 2, "{cross_outputs:?}");
    assert!(cross_outputs.iter().any(|path| path.contains("-opt-exec")));
    assert!(cross_outputs
        .iter()
        .any(|path| path.contains("-fastbuild/")));
    std::fs::create_dir_all(package_root.join("repos/lib+")).unwrap();
    std::fs::write(package_root.join("repos/lib+/BUILD.bazel"), "").unwrap();
    let collision = invoke_local(
        workspace.path(),
        home.path(),
        &["build", target, "--format", "json"],
    );
    assert!(!collision.status.success());
    assert!(
        String::from_utf8_lossy(&collision.stderr).contains("bazel_native_workspace_collision"),
        "{}",
        String::from_utf8_lossy(&collision.stderr)
    );
}

#[test]
#[ignore = "requires the pinned native Bazel bridge and OS read-only-workspace confinement"]
fn bazel_selected_native_repository_stage_materializes_only_its_declared_tree() {
    for package in ["", "app"] {
        let workspace = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let root = workspace.path().join(package);
        std::fs::create_dir_all(&root).unwrap();
        if !package.is_empty() {
            std::fs::write(workspace.path().join("BUILD.bazel"), "ROOT_DECOY\n").unwrap();
            std::fs::write(workspace.path().join(".bazelrc"), "ROOT_DECOY\n").unwrap();
        }
        std::fs::write(
            root.join("MODULE.bazel"),
            "fail('NATIVE_SELECTION_MUST_NOT_RUN')\n",
        )
        .unwrap();
        let lock = "{\"lockFileVersion\":28,\"sentinel\":true}\n";
        std::fs::write(root.join("MODULE.bazel.lock"), lock).unwrap();
        std::fs::write(root.join("BUILD.bazel"), "").unwrap();
        std::fs::write(root.join(".bazelrc"), "PACKAGE_CONFIGURATION\n").unwrap();
        std::fs::write(root.join("repo.bzl"), "def _impl(ctx):\n    ctx.file('data.txt', ctx.attr.text, executable=False)\nwrite_repository = repository_rule(implementation=_impl, attrs={'text': attr.string()})\n").unwrap();
        let selected = serde_json::json!({
            "format": 1,
            "modules": [
                {"key":"<root>", "name":"app", "version":"", "repo_name":"app", "canonical_name":"", "deps":{"lib":"lib@1", "slow":"slow@1"}},
                {"key":"lib@1", "name":"lib", "version":"1", "repo_name":"lib", "canonical_name":"lib+", "deps":{}},
                {"key":"slow@1", "name":"slow", "version":"1", "repo_name":"slow", "canonical_name":"slow+", "deps":{}},
            ],
            "extensions": [],
            "repositories": {"lib+":{"state":"pending", "producer":"fetch_lib"}, "slow+":{"state":"pending", "producer":"fetch_slow"}},
            "repository_evaluation": {"canonical_name":"lib+", "spec":{"repoRuleId":"@@//:repo.bzl%write_repository", "attributes":{"text":"selected source"}}},
        });
        let mut manifest = serde_json::json!({"target":[{
            "name":"native", "kind":"bazel_module_metadata",
            "srcs":["BUILD.bazel", "MODULE.bazel", "MODULE.bazel.lock", "repo.bzl", ".bazelrc"],
            "attrs": {
                "_phase":"native",
                "_native_tool": {
                    "install_base":std::env::var("STRUO_BAZEL_INSTALL_BASE").unwrap(),
                    "bridge":std::env::var("STRUO_BAZEL_BRIDGE_CLASSPATH").unwrap(),
                    "driver":Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/bazel/driver.py").canonicalize().unwrap().to_str().unwrap(),
                    "python":std::env::var("STRUO_BAZEL_PYTHON").unwrap_or_else(|_| "/usr/bin/python3".into()),
                },
                "_native_request":{"operation":"repository", "selected":selected, "flags":["--incompatible_autoload_externally="]},
                "_native_files":{"BUILD.bazel":"BUILD.bazel", "MODULE.bazel":"MODULE.bazel", "MODULE.bazel.lock":"MODULE.bazel.lock", "repo.bzl":"repo.bzl", ".bazelrc":".bazelrc"},
            },
        }]});
        let target = if package.is_empty() {
            "native"
        } else {
            "app/native"
        };
        manifest["target"].as_array_mut().unwrap().push(serde_json::json!({
            "name":"published", "kind":"bazel_module_metadata", "deps":["./native"],
            "attrs":{"_phase":"native_result", "_native_result_path":format!(".struo/out/{target}/result")},
        }));
        std::fs::write(
            workspace.path().join("struo.star"),
            starlark(&manifest, package),
        )
        .unwrap();
        let published = if package.is_empty() {
            "published"
        } else {
            "app/published"
        };
        let output = invoke_local(workspace.path(), home.path(), &["build", published]);
        if !output.status.success() {
            if let Ok(receipt) = std::fs::read_to_string(
                workspace
                    .path()
                    .join(".struo/out")
                    .join(target)
                    .join("receipt.json"),
            ) {
                eprintln!("native stage receipt: {receipt}");
            }
        }
        assert_success(&output);
        let result = workspace
            .path()
            .join(format!(".struo/out/{published}/result"));
        let source = result.join("repository/data.txt");
        assert_eq!(std::fs::read_to_string(source).unwrap(), "selected source");
        let staged_configuration = workspace
            .path()
            .join(format!(".struo/out/{target}/workspace/.bazelrc"));
        assert_eq!(
            std::fs::read_to_string(staged_configuration).unwrap(),
            "PACKAGE_CONFIGURATION\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("MODULE.bazel.lock")).unwrap(),
            lock
        );
        let outcome = read_json(result.join("outcome.json"));
        assert_eq!(outcome["repository"], "lib+");
        assert_eq!(outcome["repositories"], serde_json::json!([]));
    }
}

struct MetadataRegistry {
    url: String,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl MetadataRegistry {
    fn new(metadata: &'static str) -> Self {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicBool, Ordering};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let worker = std::thread::spawn(move || {
            while !stopped.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                            .unwrap();
                        let mut bytes = [0; 4096];
                        let count = stream.read(&mut bytes).unwrap_or(0);
                        let found = String::from_utf8_lossy(&bytes[..count])
                            .starts_with("GET /modules/lib/1/MODULE.bazel ");
                        let (status, body) = if found {
                            ("200 OK", metadata)
                        } else if String::from_utf8_lossy(&bytes[..count])
                            .starts_with("GET /poison/modules/lib/1/MODULE.bazel ")
                        {
                            (
                                "200 OK",
                                "module(name = 'lib', version = '1')\nbazel_dep(name = 'poison', version = '1')",
                            )
                        } else {
                            ("404 Not Found", "")
                        };
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(error) => panic!("registry accept failed: {error}"),
                }
            }
        });
        Self {
            url,
            stop,
            worker: Some(worker),
        }
    }
}

impl Drop for MetadataRegistry {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        self.worker.take().unwrap().join().unwrap();
    }
}

#[test]
fn bazel_module_metadata_converges_in_graph_and_replays_without_its_registry() {
    let workspace = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let registry = tempfile::tempdir().unwrap();
    for (name, version, source) in [
        (
            "lib",
            "1",
            "module(name = 'lib', version = '1')\nbazel_dep(name = 'obsolete', version = '1')",
        ),
        (
            "lib",
            "2",
            "module(name = 'lib', version = '2')\nwrite = use_repo_rule('//:repo.bzl', 'write')\nwrite(name = 'data', text = 'dependency')",
        ),
        (
            "bridge",
            "1",
            "module(name = 'bridge', version = '1')\nbazel_dep(name = 'lib', version = '2')",
        ),
        ("obsolete", "1", "module(name = 'obsolete', version = '1')"),
    ] {
        let directory = registry.path().join("modules").join(name).join(version);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("MODULE.bazel"), source).unwrap();
    }
    let source = "module(name = 'app')\nbazel_dep(name = 'lib', version = '1', repo_name = 'renamed')\nbazel_dep(name = 'bridge', version = '1')\ne = use_extension('@renamed//:ext.bzl', 'files')\nuse_repo(e, renamed_data = 'data')\nwrite = use_repo_rule('//:repo.bzl', 'write')\nwrite(name = 'data', text = 'root')\n";
    std::fs::write(workspace.path().join("MODULE.bazel"), source).unwrap();
    std::fs::write(workspace.path().join("struo.star"), format!(
        "bazel_module_resolution(name = 'modules', srcs = ['MODULE.bazel'], registries = ['file://{0}/absent', 'file://{0}'])\n",
        registry.path().display()
    )).unwrap();
    let invoke_raw = |args: &[&str]| {
        let mut formatted = vec!["--format", "json"];
        formatted.extend_from_slice(args);
        invoke_local(workspace.path(), home.path(), &formatted)
    };
    let invoke = |args: &[&str]| {
        let output = invoke_raw(args);
        assert_success(&output);
        output
    };
    invoke(&["build", "modules"]);
    let result = workspace
        .path()
        .join(".struo/out/modules_selected/selection.json");
    let before = std::fs::read(&result).unwrap();
    let selected: serde_json::Value = serde_json::from_slice(&before).unwrap();
    assert_eq!(selected["modules"]["<root>"]["deps"]["renamed"], "lib@2");
    assert!(selected["modules"].get("lib@1").is_none());
    assert!(selected["modules"].get("obsolete@1").is_none());
    let catalog_path = result.with_file_name("extension_catalog.json");
    let catalog_before = std::fs::read(&catalog_path).unwrap();
    let catalog = read_json(&catalog_path);
    assert_eq!(catalog[0]["label"], "@@lib+//:ext.bzl");
    assert_eq!(catalog[0]["unique_name"], "lib++files");
    assert_eq!(
        catalog[0]["usages"][0]["imports"],
        serde_json::json!({"renamed_data":"data"})
    );
    assert_eq!(catalog[1]["unique_name"], "+write");
    assert_eq!(catalog[2]["unique_name"], "lib++write");
    assert_eq!(catalog[1]["calls"][0]["values"]["text"], "root");
    assert_eq!(catalog[2]["calls"][0]["values"]["text"], "dependency");
    std::fs::remove_dir_all(registry.path()).unwrap();
    invoke(&["query", "targets"]);
    std::fs::remove_file(&result).unwrap();
    std::fs::remove_file(&catalog_path).unwrap();
    invoke(&["build", "modules"]);
    assert_eq!(std::fs::read(&result).unwrap(), before);
    assert_eq!(std::fs::read(&catalog_path).unwrap(), catalog_before);
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("MODULE.bazel")).unwrap(),
        source
    );
    assert!(!workspace.path().join("MODULE.bazel.lock").exists());
    std::fs::write(
        workspace.path().join("MODULE.bazel"),
        format!("{source}bazel_dep(name = 'new', version = '1')\n"),
    )
    .unwrap();
    for args in [
        vec!["query", "targets"],
        vec!["query", "affected-tests", "--changed-path", "MODULE.bazel"],
    ] {
        let stale = invoke_raw(&args);
        assert!(
            !stale.status.success(),
            "stale resolution accepted: {args:?}"
        );
        assert!(
            String::from_utf8_lossy(&stale.stderr).contains("deferred_graph_incomplete"),
            "{}",
            String::from_utf8_lossy(&stale.stderr)
        );
    }
}

#[test]
fn bazel_module_metadata_honors_fallback_lock_pins_and_cache_only_in_a_package() {
    for mode in "fallback wrong-hash cache-only recorded-miss pinned-miss".split_whitespace() {
        let workspace = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let package = workspace.path().join("nested");
        std::fs::create_dir(&package).unwrap();
        let metadata = "module(name = 'lib', version = '1')\n";
        let registry = MetadataRegistry::new(metadata);
        std::fs::write(
            package.join("MODULE.bazel"),
            "module(name = 'app')\nbazel_dep(name = 'lib', version = '1')\n",
        )
        .unwrap();
        let url = format!("{}/modules/lib/1/MODULE.bazel", registry.url);
        let hash = if mode == "wrong-hash" {
            "00".repeat(32)
        } else {
            hex::encode(sha2::Sha256::digest(metadata.as_bytes()))
        };
        let mut lock = serde_json::json!({"lockFileVersion":28, "registryFileHashes":{url: hash}});
        let first = if mode == "recorded-miss" {
            "poison"
        } else {
            "absent"
        };
        if mode == "recorded-miss" {
            lock["registryFileHashes"]
                [format!("{}/{first}/modules/lib/1/MODULE.bazel", registry.url)] =
                serde_json::json!("not found");
        }
        if mode == "pinned-miss" {
            lock["registryFileHashes"]
                [format!("{}/{first}/modules/lib/1/MODULE.bazel", registry.url)] =
                serde_json::Value::String("ff".repeat(32));
        }
        lock["future"] = serde_json::json!({"keep": [1, "two"]});
        let lock = lock.to_string();
        std::fs::write(package.join("MODULE.bazel.lock"), &lock).unwrap();
        let mut registries = vec![format!("{}/{first}", registry.url)];
        if mode == "recorded-miss" {
            registries.push(format!("{}/absent", registry.url));
        }
        registries.push(registry.url.clone());
        std::fs::write(workspace.path().join("struo.star"), format!(
            "directory('nested', lambda: bazel_module_resolution(name = 'modules', srcs = ['MODULE.bazel', 'MODULE.bazel.lock'], registries = {}, cache_only = {}))\n",
            serde_json::to_string(&registries).unwrap(), if mode == "cache-only" { "True" } else { "False" }
        )).unwrap();
        let invoke = || {
            invoke_local(
                workspace.path(),
                home.path(),
                &["--format", "json", "build", "nested/modules"],
            )
        };
        let output = invoke();
        let stderr = String::from_utf8_lossy(&output.stderr);
        if matches!(mode, "fallback" | "recorded-miss" | "pinned-miss") {
            assert_success(&output);
            let outputs = workspace.path().join(".struo/out/nested/modules_selected");
            let candidate = read_json(outputs.join("MODULE.bazel.lock"));
            assert_eq!(candidate["future"], serde_json::json!({"keep": [1, "two"]}));
            assert_eq!(
                candidate["registryFileHashes"]
                    [format!("{}/{first}/modules/lib/1/MODULE.bazel", registry.url)],
                "not found"
            );
            let proposal = read_json(outputs.join("source_transaction.json"));
            assert_eq!(preimage(&proposal, "struo.star")["kind"], "sha256");
        } else {
            assert!(!output.status.success(), "{mode} must fail");
            let diagnostic = if mode == "cache-only" {
                "cache-only"
            } else {
                "integrity"
            };
            assert!(stderr.contains(diagnostic), "mode={mode}: {stderr}");
        }
        assert_eq!(
            std::fs::read_to_string(package.join("MODULE.bazel.lock")).unwrap(),
            lock
        );
        if mode == "recorded-miss" {
            drop(registry);
            let manifest = workspace.path().join("struo.star");
            let policy = std::fs::read_to_string(&manifest)
                .unwrap()
                .replace("cache_only = False", "cache_only = True");
            std::fs::write(manifest, policy).unwrap();
            let offline = invoke();
            assert_success(&offline);
        }
    }
}

#[test]
fn bazel_module_metadata_restores_in_a_fresh_checkout_without_origin_or_local_cache() {
    let cache = tempfile::tempdir().unwrap();
    let registry = MetadataRegistry::new("module(name = 'lib', version = '1')\n");
    let registry_url = registry.url.clone();
    let build = |workspace: &std::path::Path, shared: &std::path::Path, cache_only: bool| {
        std::fs::write(
            workspace.join("MODULE.bazel"),
            "module(name = 'app')\nbazel_dep(name = 'lib', version = '1')\n",
        )
        .unwrap();
        std::fs::write(workspace.join("struo.star"), format!(
            r"use_infrastructure(cache = {{'provider': 'shared'}})
infrastructure(name = 'shared', kind = 'object_store', url = 'file://{}')
bazel_module_resolution(name = 'modules', srcs = ['MODULE.bazel'], registries = ['{registry_url}'], cache_only = {})
",
            shared.display(),
            if cache_only { "True" } else { "False" }
        )).unwrap();
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(workspace)
            .args(["--format", "json", "build", "modules"])
            .env("HOME", workspace.join("home"))
            .env("XDG_CACHE_HOME", workspace.join("cache"))
            .env("XDG_CONFIG_HOME", workspace.join("config"))
            .env("XDG_STATE_HOME", workspace.join("state"))
            .env_remove("STRUO_CACHE_PROVIDER")
            .env_remove("TUIST_TOKEN")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap()
    };
    let first = tempfile::tempdir().unwrap();
    let warm = build(first.path(), cache.path(), false);
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    drop(first);
    drop(registry);
    let second = tempfile::tempdir().unwrap();
    let restored = build(second.path(), cache.path(), true);
    assert!(
        restored.status.success(),
        "{}",
        String::from_utf8_lossy(&restored.stderr)
    );
    let selected: serde_json::Value = serde_json::from_slice(
        &std::fs::read(
            second
                .path()
                .join(".struo/out/modules_selected/selection.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(selected["modules"]["<root>"]["deps"]["lib"], "lib@1");
    let control = tempfile::tempdir().unwrap();
    let empty_cache = tempfile::tempdir().unwrap();
    let missing = build(control.path(), empty_cache.path(), true);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("cache-only"));
}

#[test]
fn bazel_registry_lock_proposal_has_exact_preimages_and_explicit_native_writeback() {
    let workspace = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let metadata = "module(name = 'lib', version = '1')\n";
    let registry = MetadataRegistry::new(metadata);
    let source = "module(name = 'app')\nbazel_dep(name = 'lib', version = '1')\n";
    std::fs::write(workspace.path().join("MODULE.bazel"), source).unwrap();
    std::fs::write(workspace.path().join("struo.star"), format!(
        "bazel_module_resolution(name = 'modules', srcs = ['MODULE.bazel'], resolver_inputs = ['MODULE.bazel', 'MODULE.bazel.lock'], registries = ['{}'])\n", registry.url
    )).unwrap();
    let invoke = |args: &[&str]| invoke_local(workspace.path(), home.path(), args);
    let built = invoke(&["build", "modules"]);
    assert_success(&built);
    let outputs = workspace.path().join(".struo/out/modules_selected");
    let candidate =
        std::fs::read(outputs.join("MODULE.bazel.lock")).expect("graph-owned native lock output");
    let lock: serde_json::Value = serde_json::from_slice(&candidate).unwrap();
    assert_eq!(lock["lockFileVersion"], 28);
    assert_eq!(
        lock["registryFileHashes"][format!("{}/modules/lib/1/MODULE.bazel", registry.url)],
        hex::encode(sha2::Sha256::digest(metadata.as_bytes()))
    );
    let proposal = outputs.join("source_transaction.json");
    let record = read_json(&proposal);
    assert_eq!(
        preimage(&record, "MODULE.bazel")["digest"],
        hex::encode(sha2::Sha256::digest(source.as_bytes()))
    );
    assert_eq!(record["updates"][0]["expected"]["kind"], "absent");
    let edit = |check: bool| {
        let mut args = vec![
            "edit",
            "sources",
            "--file",
            proposal.to_str().unwrap(),
            "--outputs",
            outputs.to_str().unwrap(),
        ];
        if check {
            args.push("--check");
        }
        invoke(&args)
    };
    assert!(!workspace.path().join("MODULE.bazel.lock").exists());
    let checked = edit(true);
    assert_success(&checked);
    assert!(!workspace.path().join("MODULE.bazel.lock").exists());
    std::fs::write(outputs.join("MODULE.bazel.lock"), b"tampered candidate").unwrap();
    assert!(!edit(true).status.success());
    assert!(!edit(false).status.success());
    std::fs::write(outputs.join("MODULE.bazel.lock"), &candidate).unwrap();
    std::fs::write(
        workspace.path().join("MODULE.bazel.lock"),
        b"concurrent lock",
    )
    .unwrap();
    assert!(!edit(true).status.success());
    assert!(!edit(false).status.success());
    assert_eq!(
        std::fs::read(workspace.path().join("MODULE.bazel.lock")).unwrap(),
        b"concurrent lock"
    );
    std::fs::remove_file(workspace.path().join("MODULE.bazel.lock")).unwrap();
    let config = workspace.path().join("struo.star");
    let original_config = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        format!("{original_config}# concurrent configuration edit\n"),
    )
    .unwrap();
    assert!(!edit(true).status.success());
    assert!(!edit(false).status.success());
    std::fs::write(&config, &original_config).unwrap();
    std::fs::write(
        workspace.path().join("MODULE.bazel"),
        format!("{source}# concurrent edit\n"),
    )
    .unwrap();
    assert!(!edit(true).status.success());
    assert!(!edit(false).status.success());
    assert!(!workspace.path().join("MODULE.bazel.lock").exists());
    std::fs::write(workspace.path().join("MODULE.bazel"), source).unwrap();
    let applied = edit(false);
    assert_success(&applied);
    assert_eq!(
        std::fs::read(workspace.path().join("MODULE.bazel.lock")).unwrap(),
        candidate
    );
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("MODULE.bazel")).unwrap(),
        source
    );
    drop(registry);
    std::fs::write(config, format!("{original_config}cache_only = True\n")).unwrap();
    let locked_offline = invoke(&["build", "modules"]);
    assert_success(&locked_offline);
    assert_eq!(
        std::fs::read(workspace.path().join("MODULE.bazel.lock")).unwrap(),
        candidate
    );
}

#[test]
fn bazel_repository_content_restores_native_cache_files_without_the_origin() {
    fn find(root: &std::path::Path, suffix: &str) -> std::path::PathBuf {
        let mut pending = vec![root.to_path_buf()];
        while let Some(path) = pending.pop() {
            if path.ends_with(suffix) {
                return path;
            }
            if path.is_dir() {
                pending.extend(
                    std::fs::read_dir(path)
                        .unwrap()
                        .map(|entry| entry.unwrap().path()),
                );
            }
        }
        panic!("missing {suffix}")
    }

    let workspace = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let origin = tempfile::tempdir().unwrap();
    let bytes = b"native Bazel repository bytes\n";
    let digest = hex::encode(sha2::Sha256::digest(bytes));
    let marker = hex::encode(sha2::Sha256::digest(b"repository-id"));
    let source = origin.path().join("archive");
    std::fs::write(&source, bytes).unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        format!(
            "bazel_repository_content(name = 'content', urls = ['file://{}'], algorithm = 'sha256', digest = '{digest}', canonical_ids = ['repository-id'])\n",
            source.display()
        ),
    ).unwrap();
    let build = || {
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(workspace.path())
            .args(["--format", "json", "build", "content"])
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "stdout={}\nstderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    };
    build();
    let native_path = format!("content_addressable/sha256/{digest}");
    let output = find(
        &workspace.path().join(".struo"),
        &format!("{native_path}/file"),
    );
    assert_eq!(std::fs::read(&output).unwrap(), bytes);
    let marker_path = output.parent().unwrap().join(format!("id-{marker}"));
    assert_eq!(std::fs::read(&marker_path).unwrap(), b"");
    std::fs::remove_file(&source).unwrap();
    std::fs::remove_file(&output).unwrap();
    std::fs::remove_file(&marker_path).unwrap();
    let manifest = workspace.path().join("struo.star");
    let changed = std::fs::read_to_string(&manifest)
        .unwrap()
        .replace(
            &source.display().to_string(),
            &origin.path().join("missing").display().to_string(),
        )
        .replace("['repository-id']", "['repository-id', 'added-id']");
    std::fs::write(manifest, changed).unwrap();
    build();
    assert_eq!(std::fs::read(&output).unwrap(), bytes);
    assert_eq!(std::fs::read(marker_path).unwrap(), b"");
    let added_marker = hex::encode(sha2::Sha256::digest(b"added-id"));
    assert_eq!(
        std::fs::read(output.parent().unwrap().join(format!("id-{added_marker}"))).unwrap(),
        b""
    );
}
