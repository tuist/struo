use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::WorkspacePath;

#[tokio::test]
async fn path_cwd_environment_and_shared_redirects_match_command_semantics() {
    let (workspace, cache) = setup();
    let bin = workspace.path().join("sub/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let tool = bin.join("probe");
    let cwd = WorkspacePath::try_from("sub".to_string()).unwrap();
    let output = WorkspacePath::try_from("logs/combined".to_string()).unwrap();
    let env = BTreeMap::from([
        ("PATH".into(), "missing:bin".into()),
        ("VALUE".into(), "a=b c".into()),
    ]);
    for header in ["#!/bin/sh\n", ""] {
        std::fs::write(&tool, format!("{header}printf '%s|%s|%s|' \"$PWD\" \"$VALUE\" \"$1\"; printf err >&2; read line && exit 4; exit 7\n")).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        for program in ["probe", "bin/probe"] {
            let argv = vec![program.into(), "quoted arg".into()];
            let mut invocation = invocation(&argv, &env, Some(3000), NetworkPolicy::Unrestricted);
            invocation.cwd = Some(&cwd);
            invocation.redirect = Redirect {
                stdout: Some(&output),
                stderr: Some(&output),
            };
            let result = execute_command(invocation, workspace.path(), &cache)
                .await
                .unwrap();
            assert_eq!(result.exit_code, 7);
            assert_eq!((result.stdout, result.stderr), (None, None));
            assert_eq!(
                std::fs::read_to_string(output.resolve(workspace.path())).unwrap(),
                format!(
                    "{}|a=b c|quoted arg|err",
                    // The shell reports the physical directory, and macOS
                    // temporary directories sit behind the /var symlink.
                    workspace
                        .path()
                        .join("sub")
                        .canonicalize()
                        .unwrap()
                        .display()
                )
            );
        }
    }
    let argv = vec!["/usr/bin/env".into()];
    let empty = BTreeMap::new();
    let result = execute_command(
        invocation(&argv, &empty, None, NetworkPolicy::Unrestricted),
        workspace.path(),
        &cache,
    )
    .await
    .unwrap();
    assert_eq!(result.exit_code, 0);
    assert!(cache
        .get_blob(&result.stdout.unwrap())
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn missing_program_bad_cwd_and_denied_executable_fail_at_spawn() {
    let (workspace, cache) = setup();
    std::fs::write(workspace.path().join("blocked"), "not executable").unwrap();
    let env = BTreeMap::from([("PATH".into(), ":missing".into())]);
    let missing = WorkspacePath::try_from("missing".to_string()).unwrap();
    for (program, cwd, code) in [
        ("", None, libc::ENOENT),
        ("no-such-program", None, libc::ENOENT),
        ("/bin/true", Some(&missing), libc::ENOENT),
        ("blocked", None, libc::EACCES),
    ] {
        let argv = vec![program.into()];
        let mut invocation = invocation(&argv, &env, None, NetworkPolicy::Unrestricted);
        invocation.cwd = cwd;
        let error = execute_command(invocation, workspace.path(), &cache)
            .await
            .unwrap_err();
        assert!(
            matches!(error, Error::Spawn { source, .. } if source.raw_os_error() == Some(code))
        );
    }
}

#[tokio::test]
async fn executable_still_open_for_writing_runs_once_the_writer_closes() {
    let (workspace, cache) = setup();
    let tool = workspace.path().join("tool");
    std::fs::copy("/bin/sh", &tool).unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Stands in for the descriptor a concurrently forked child inherits while
    // an executable input is copied into a sandbox.
    let writer = std::fs::OpenOptions::new().write(true).open(&tool).unwrap();
    let closer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        drop(writer);
    });
    let argv = vec![tool.display().to_string(), "-c".into(), "exit 3".into()];
    let env = BTreeMap::new();
    let result = execute_command(
        invocation(&argv, &env, Some(5000), NetworkPolicy::Unrestricted),
        workspace.path(),
        &cache,
    )
    .await
    .unwrap();
    closer.join().unwrap();
    assert_eq!(result.exit_code, 3);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn relative_workspace_roots_find_relative_executables() {
    let parent = std::env::current_dir().unwrap();
    let workspace = TempDir::new_in(&parent).unwrap();
    let root = workspace.path().strip_prefix(&parent).unwrap();
    let cache = CacheProvider::open_local(workspace.path().join("cache"));
    let probe = workspace.path().join("probe");
    std::fs::write(&probe, "#!/bin/sh\nprintf ready").unwrap();
    std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let argv = vec!["./probe".into()];
    let result = execute_command(
        invocation(
            &argv,
            &BTreeMap::new(),
            Some(3000),
            NetworkPolicy::Unrestricted,
        ),
        root,
        &cache,
    )
    .await
    .unwrap();
    assert_eq!(result.exit_code, 0);
    assert_eq!(
        cache.get_blob(&result.stdout.unwrap()).await.unwrap(),
        b"ready"
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn path_search_skips_loops_and_overlong_candidates() {
    let (workspace, cache) = setup();
    let cycle = workspace.path().join("cycle");
    std::os::unix::fs::symlink("cycle", &cycle).unwrap();
    let overlong = workspace.path().join("x".repeat(256));
    let argv = vec!["sh".into(), "-c".into(), "exit 0".into()];
    let mut outcomes = Vec::new();
    for path in [
        format!("{}:/bin", cycle.display()),
        format!("{}:/bin", overlong.display()),
        cycle.display().to_string(),
        overlong.display().to_string(),
    ] {
        let env = BTreeMap::from([("PATH".into(), path)]);
        outcomes.push(
            execute_command(
                invocation(&argv, &env, Some(3000), NetworkPolicy::Unrestricted),
                workspace.path(),
                &cache,
            )
            .await
            .map(|result| result.exit_code)
            .map_err(|error| match error {
                Error::Spawn { source, .. } => source.raw_os_error(),
                error => panic!("unexpected execution error: {error}"),
            }),
        );
    }
    assert_eq!(
        outcomes,
        [
            Ok(0),
            Ok(0),
            Err(Some(libc::ENOENT)),
            Err(Some(libc::ENOENT))
        ]
    );
}
