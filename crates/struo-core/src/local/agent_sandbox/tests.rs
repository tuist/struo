use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::*;

#[test]
fn helper_entry() {
    if let Some(path) = std::env::var_os("STRUO_AGENT_SANDBOX_SPEC") {
        let code = run_helper(Path::new(&path)).unwrap_or_else(|error| {
            eprintln!("agent sandbox test helper failed: {error}");
            126
        });
        std::process::exit(code);
    }
}

fn private_dir() -> tempfile::TempDir {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder
        .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
        .unwrap()
}

fn profile(read_only: &[&Path], writable: &[&Path]) -> (SandboxProfile, [tempfile::TempDir; 2]) {
    let (home, temp) = (private_dir(), private_dir());
    let profile = SandboxProfile {
        read_only: read_only.iter().map(|path| path.to_path_buf()).collect(),
        writable: writable.iter().map(|path| path.to_path_buf()).collect(),
        home: home.path().into(),
        temp: temp.path().into(),
        proxy: None,
        caches: Vec::new(),
    };
    (profile, [home, temp])
}

/// Runs `script` in the sandbox, or returns `None` where the host can't
/// enforce it, as on kernels without Landlock or in containers that refuse
/// bubblewrap's `/proc` mount.
async fn run(
    profile: &SandboxProfile,
    cwd: &Path,
    script: &str,
    env: &[(&str, &Path)],
) -> Option<(i32, String)> {
    let env: BTreeMap<String, String> = env
        .iter()
        .map(|(name, path)| ((*name).into(), path.to_str().unwrap().into()))
        .chain([("PATH".into(), "/usr/bin:/bin".into())])
        .collect();
    let mut command =
        match sandboxed_command(profile, "/bin/sh", &["-c".into(), script.into()], &env, cwd) {
            Err(error)
                if format!("{error:?}").contains("requires Landlock")
                    || format!("{error:?}").contains("bubblewrap 0.10")
                    || format!("{error:?}").contains("can't start on this host") =>
            {
                assert!(
                    std::env::var_os("STRUO_REQUIRE_AGENT_SANDBOX").is_none(),
                    "STRUO_REQUIRE_AGENT_SANDBOX is set, but the sandbox is unavailable: {error:?}"
                );
                return None;
            }
            command => command.unwrap(),
        };
    let output = command.output().await.unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Some((output.status.code().unwrap_or(-1), text))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn sandbox_shows_only_declared_paths() {
    let (outside, worktree, inputs) = (private_dir(), private_dir(), private_dir());
    std::fs::write(outside.path().join("secret"), "token").unwrap();
    std::fs::write(worktree.path().join("file"), "visible").unwrap();
    std::fs::create_dir(worktree.path().join(".git")).unwrap();
    std::fs::write(worktree.path().join(".git/config"), "token").unwrap();
    std::fs::write(inputs.path().join("input"), "declared").unwrap();
    std::fs::create_dir(inputs.path().join(".git")).unwrap();
    std::fs::write(inputs.path().join(".git/config"), "token").unwrap();
    let protected = worktree.path().join("protected");
    std::fs::create_dir(&protected).unwrap();
    std::fs::write(protected.join("settings.json"), "{}").unwrap();
    let (profile, _dirs) = profile(&[inputs.path(), &protected], &[worktree.path()]);
    let script = r#"
        cat "$W/file" >/dev/null || exit 10
        cat "$OUT/secret" 2>/dev/null && exit 11
        cat "$W/.git/config" 2>/dev/null && exit 12
        echo written > "$W/new" || exit 13
        cat "$IN/input" >/dev/null || exit 14
        echo x 2>/dev/null > "$IN/new" && exit 15
        test "$HOME" = "$H" || exit 16
        echo x > "$HOME/file" || exit 17
        env | grep -q LEAKED && exit 18
        cat "$IN/.git/config" 2>/dev/null && exit 19
        echo x 2>/dev/null > "$W/protected/settings.json" && exit 20
        echo ok
    "#;
    std::env::set_var("LEAKED", "1");
    let Some((code, output)) = run(
        &profile,
        worktree.path(),
        script,
        &[
            ("W", worktree.path()),
            ("OUT", outside.path()),
            ("IN", inputs.path()),
            ("H", &profile.home),
        ],
    )
    .await
    else {
        return;
    };
    assert_eq!(code, 0, "{output}");
    assert_eq!(output.trim().lines().last(), Some("ok"), "{output}");
    assert_eq!(
        std::fs::read_to_string(worktree.path().join("new")).unwrap(),
        "written\n"
    );
    assert!(!inputs.path().join("new").exists());
    assert_eq!(
        std::fs::read_to_string(protected.join("settings.json")).unwrap(),
        "{}"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn sandbox_hides_unlisted_system_paths() {
    let worktree = private_dir();
    let (profile, _dirs) = profile(&[], &[worktree.path()]);
    let script = r"
        test -e /etc/hostname && exit 10
        test -e /root && exit 11
        test -e /home && exit 12
        test -d /usr/local && ls -A /usr/local | grep -q . && exit 13
        ls /usr/bin/env >/dev/null || exit 14
        getent hosts localhost >/dev/null || exit 15
        grep -qv localhost /etc/hosts && exit 16
        echo ok
    ";
    let Some((code, output)) = run(&profile, worktree.path(), script, &[]).await else {
        return;
    };
    assert_eq!(code, 0, "{output}");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn toolchain_under_a_hidden_system_path_can_be_listed() {
    let toolchain = Path::new("/usr/local/bin");
    if !toolchain.is_dir() {
        return;
    }
    let worktree = private_dir();
    let (profile, _dirs) = profile(&[toolchain], &[worktree.path()]);
    let script = r"
        test -d /usr/local/bin || exit 10
        ls /usr/local | grep -vqx bin && exit 11
        touch /usr/local/new 2>/dev/null && exit 12
        echo ok
    ";
    let Some((code, output)) = run(&profile, worktree.path(), script, &[]).await else {
        return;
    };
    assert_eq!(code, 0, "{output}");
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn writable_path_inside_a_read_only_root_stays_writable() {
    let sources = private_dir();
    let out = sources.path().join("out");
    std::fs::create_dir(&out).unwrap();
    std::fs::write(sources.path().join("main.rs"), "fn main() {}").unwrap();
    let (profile, _dirs) = profile(&[sources.path()], &[&out]);
    let script = r#"
        echo built > "$S/out/artifact" || exit 10
        echo x 2>/dev/null > "$S/main.rs" && exit 11
        echo ok
    "#;
    let Some((code, output)) = run(&profile, &out, script, &[("S", sources.path())]).await else {
        return;
    };
    assert_eq!(code, 0, "{output}");
    assert_eq!(
        std::fs::read_to_string(out.join("artifact")).unwrap(),
        "built\n"
    );
    assert_eq!(
        std::fs::read_to_string(sources.path().join("main.rs")).unwrap(),
        "fn main() {}"
    );
}

#[tokio::test]
async fn read_only_path_deep_inside_a_writable_root_is_refused() {
    let worktree = private_dir();
    let nested = worktree.path().join(".claude");
    std::fs::create_dir(&nested).unwrap();
    std::fs::write(nested.join("settings.json"), "{}").unwrap();
    let (profile, _dirs) = profile(&[&nested.join("settings.json")], &[worktree.path()]);
    let error = sandboxed_command(
        &profile,
        "/bin/true",
        &[],
        &BTreeMap::new(),
        worktree.path(),
    )
    .err()
    .unwrap();
    assert!(
        format!("{error:?}").contains("nested inside writable"),
        "{error:?}"
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn cache_layer_is_writable_but_never_changes_the_cache() {
    let (cache, scratch, worktree) = (private_dir(), private_dir(), private_dir());
    std::fs::create_dir(cache.path().join("registry")).unwrap();
    std::fs::write(cache.path().join("registry/crate.rs"), "trusted").unwrap();
    let (mut profile, _dirs) = profile(&[], &[worktree.path()]);
    let layer = CacheLayer {
        source: cache.path().into(),
        scratch: scratch.path().into(),
    };
    let view = layer.path();
    profile.caches.push(layer);
    let script = r#"
        test "$(cat "$C/registry/crate.rs")" = trusted || exit 10
        echo poisoned > "$C/registry/crate.rs" || exit 11
        echo new > "$C/registry/new.rs" || exit 12
        test "$(cat "$C/registry/crate.rs")" = poisoned || exit 13
        cat "$SRC/registry/crate.rs" 2>/dev/null && exit 14
        echo ok
    "#;
    let Some((code, output)) = run(
        &profile,
        worktree.path(),
        script,
        &[("C", &view), ("SRC", cache.path())],
    )
    .await
    else {
        return;
    };
    assert_eq!(code, 0, "{output}");
    assert_eq!(
        std::fs::read_to_string(cache.path().join("registry/crate.rs")).unwrap(),
        "trusted"
    );
    assert!(!cache.path().join("registry/new.rs").exists());
}

#[tokio::test]
async fn cache_scratch_the_sandbox_can_see_is_refused() {
    let (cache, worktree) = (private_dir(), private_dir());
    let scratch = worktree.path().join("layer");
    std::fs::create_dir(&scratch).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&scratch, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let (mut profile, _dirs) = profile(&[], &[worktree.path()]);
    profile.caches.push(CacheLayer {
        source: cache.path().into(),
        scratch,
    });
    let error = sandboxed_command(
        &profile,
        "/bin/true",
        &[],
        &BTreeMap::new(),
        worktree.path(),
    )
    .err()
    .unwrap();
    assert!(
        format!("{error:?}").contains("overlaps sandbox path"),
        "{error:?}"
    );
}

#[cfg(target_os = "macos")]
fn alive(pid: i32) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn reaping_ends_daemonized_children_and_spares_other_processes() {
    let worktree = private_dir();
    let (profile, _dirs) = profile(&[], &[worktree.path()]);
    // A detached child, and a grandchild whose parent exits so launchd
    // adopts it.
    let script = r#"
        nohup /bin/sleep 300 >/dev/null 2>&1 &
        echo $! > "$TMPDIR/pids"
        /bin/sh -c '/bin/sleep 301 >/dev/null 2>&1 & echo $! >> "$TMPDIR/pids"' </dev/null >/dev/null 2>&1
        echo ok
    "#;
    let other_sandbox = std::process::Command::new("/usr/bin/sandbox-exec")
        .args(["-p", "(version 1) (allow default)", "/bin/sleep", "302"])
        .spawn()
        .unwrap();
    let unsandboxed = std::process::Command::new("/bin/sleep")
        .arg("303")
        .spawn()
        .unwrap();
    let (code, output) = run(&profile, worktree.path(), script, &[]).await.unwrap();
    assert_eq!(code, 0, "{output}");
    let pids: Vec<i32> = std::fs::read_to_string(profile.temp.join("pids"))
        .unwrap()
        .lines()
        .map(|line| line.trim().parse().unwrap())
        .collect();
    assert_eq!(pids.len(), 2, "{pids:?}");
    assert!(
        pids.iter().all(|&pid| alive(pid)),
        "the step's children ended on their own"
    );

    reap_sandboxed_processes(&profile).unwrap();

    assert!(pids.iter().all(|&pid| !alive(pid)), "{pids:?} survived");
    for mut other in [other_sandbox, unsandboxed] {
        // A killed child stays a zombie until waited on, so `alive` can't tell.
        assert!(
            other.try_wait().unwrap().is_none(),
            "an unrelated process was killed"
        );
        other.kill().unwrap();
        other.wait().unwrap();
    }
}

#[tokio::test]
async fn profile_refuses_root_and_home_directories() {
    let worktree = private_dir();
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    for refused in [Path::new("/"), home.as_path(), Path::new("/home")] {
        let (profile, _dirs) = profile(&[refused], &[worktree.path()]);
        let error = sandboxed_command(
            &profile,
            "/bin/true",
            &[],
            &BTreeMap::new(),
            worktree.path(),
        )
        .err()
        .unwrap();
        assert!(
            format!("{error:?}").contains("home directory") || format!("{error:?}").contains("`/`"),
            "{error:?}"
        );
    }
    let (broad, _broad_dirs) = profile(&[Path::new("/usr")], &[worktree.path()]);
    let error = sandboxed_command(&broad, "/bin/true", &[], &BTreeMap::new(), worktree.path())
        .err()
        .unwrap();
    assert!(
        format!("{error:?}").contains("hidden system path"),
        "{error:?}"
    );
    let (profile, _dirs) = profile(&[], &[worktree.path()]);
    std::fs::write(profile.temp.join("stale"), "").unwrap();
    assert!(sandboxed_command(
        &profile,
        "/bin/true",
        &[],
        &BTreeMap::new(),
        worktree.path()
    )
    .is_err());
}

/// A loopback HTTP service that answers `hello` and reports each request.
async fn upstream() -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buffer = vec![0; 8192];
            let read = stream.read(&mut buffer).await.unwrap_or(0);
            let _ = sender.send(String::from_utf8_lossy(&buffer[..read]).to_string());
            let _ = stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello",
                )
                .await;
        }
    });
    (url, receiver)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test(flavor = "multi_thread")]
async fn network_reaches_only_the_step_proxy() {
    if !Path::new("/usr/bin/curl").is_file() {
        eprintln!("skipping: curl is not installed");
        return;
    }
    let (url, mut received) = upstream().await;
    let secret = "sk-sandbox-0123456789";
    let proxy = crate::StepProxy::start(crate::ProxyPolicy {
        upstreams: vec![crate::UpstreamPolicy {
            name: "model".into(),
            url,
            header: "x-api-key".into(),
            value: "{secret}".into(),
            secret: crate::SecretValue::for_test(secret),
            methods: vec!["POST".into()],
            path_prefixes: vec!["/v1/messages".into()],
            allow_private: true,
            body: None,
        }],
        allow: Vec::new(),
        budgets: crate::ProxyBudgets {
            max_requests: 10,
            max_bytes_sent: 1 << 20,
            max_bytes_received: 1 << 20,
            wall_time: Duration::from_secs(30),
        },
        attribution: crate::Attribution::default(),
    })
    .await
    .unwrap();
    let sockets = private_dir();
    let socket = sockets.path().join("proxy.sock");
    proxy.listen_unix(&socket).unwrap();
    let worktree = private_dir();
    let (mut profile, _dirs) = profile(&[], &[worktree.path()]);
    profile.proxy = Some(SandboxProxy {
        socket,
        port: proxy.address().port(),
        url: proxy.proxy_url(),
    });
    let script = format!(
        r#"
        curl -sS --max-time 5 -X POST -d '{{}}' "{}/v1/messages" || exit 10
        curl -sS --noproxy '*' --max-time 3 http://1.1.1.1/ >/dev/null 2>&1 && exit 11
        curl -sS --max-time 3 https://example.com/ >/dev/null 2>&1 && exit 12
        true
    "#,
        proxy.upstream_url("model").unwrap()
    );
    let Some((code, output)) = run(&profile, worktree.path(), &script, &[]).await else {
        return;
    };
    assert_eq!(
        (code, output.trim().lines().last()),
        (0, Some("hello")),
        "{output}"
    );
    let request = received.recv().await.unwrap();
    assert!(
        request.contains(&format!("x-api-key: {secret}")),
        "{request}"
    );
    assert!(!output.contains(secret));
    let refused: Vec<_> = proxy
        .audit()
        .into_iter()
        .filter_map(|record| record.refused)
        .collect();
    assert!(
        refused
            .iter()
            .any(|reason| reason.contains("example.com:443")),
        "{refused:?}"
    );
}
