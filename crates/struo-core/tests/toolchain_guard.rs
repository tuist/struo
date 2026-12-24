//! Commands that name toolchain roots run under the toolchain guard on the
//! local executor.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use struo_cas::{CacheProvider, Cas};
use struo_core::toolchain_guard::{placeholder, root_digest, Entry, EntryKind, Manifest, Root};
use struo_core::{
    Action, Error, NetworkPolicy, OutputSymlinkMode, RemoteExecution, ResourceRequest, RunOpts,
    Runner, SandboxMode, WorkspacePath,
};
use tempfile::TempDir;

/// Set in a copy of this test binary that must find the guard by itself:
/// `present` when the guard sits next to the copy, `absent` when it does not.
const LOOKUP_CHILD: &str = "STRUO_TOOLCHAIN_GUARD_LOOKUP_CHILD";

/// Build the guard and point the executor at it, except in a lookup child,
/// which must find the guard without being told where it is.
fn ensure_guard_binary() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let output = std::process::Command::new(env!("CARGO"))
            .args([
                "build",
                "--quiet",
                "--message-format=json",
                "-p",
                "struo-toolchain-guard",
                "--bin",
                "struo-toolchain-guard",
            ])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "building struo-toolchain-guard failed"
        );
        let executable = String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .find_map(|message| message["executable"].as_str().map(str::to_string))
            .expect("cargo reports the guard executable");
        if std::env::var_os(LOOKUP_CHILD).is_none() {
            // Every test in this file sets the same value before running anything.
            std::env::set_var("STRUO_TOOLCHAIN_GUARD", &executable);
        }
        PathBuf::from(executable)
    })
}

struct Fixture {
    workspace: TempDir,
    installs: TempDir,
}

impl Fixture {
    fn new() -> Self {
        ensure_guard_binary();
        let installs = TempDir::new().unwrap();
        let install = installs.path().join("compiler-12");
        std::fs::create_dir_all(install.join("bin")).unwrap();
        std::fs::write(install.join("bin/cc"), "compiler").unwrap();
        Self {
            workspace: TempDir::new().unwrap(),
            installs,
        }
    }

    fn install(&self) -> PathBuf {
        std::fs::canonicalize(self.installs.path().join("compiler-12")).unwrap()
    }

    fn manifest(&self, digest: Option<String>) -> Manifest {
        let entries = vec![Entry {
            kind: EntryKind::Tree,
            path: "bin".into(),
        }];
        Manifest {
            protocol: struo_core::toolchain_guard::PROTOCOL,
            roots: vec![Root {
                instance: "compiler-12".into(),
                root: "install".into(),
                env: None,
                within: None,
                candidates: vec![format!("{}/compiler-*", self.installs.path().display())],
                digest: Some(
                    digest.unwrap_or_else(|| root_digest(&self.install(), &entries).unwrap()),
                ),
                entries,
                verified: Vec::new(),
                read: Vec::new(),
            }],
            action_env: BTreeMap::from([(
                "COMPILER_HOME".into(),
                Some(placeholder("compiler-12", "install")),
            )]),
            scratch_tmpdir: true,
            ..Manifest::default()
        }
    }

    /// Writes the compiler path and `COMPILER_HOME` into `out/result.txt`.
    fn action(sandbox: SandboxMode, manifest: Manifest) -> Action {
        Action::RunCommand {
            argv: vec![
                "/bin/sh".into(),
                "-c".into(),
                "mkdir -p out && printf '%s|%s' \"$0\" \"$COMPILER_HOME\" > out/result.txt".into(),
                format!("{}/bin/cc", placeholder("compiler-12", "install")),
            ],
            env: BTreeMap::new(),
            cwd: None,
            input_digest: None,
            inputs: vec![],
            outputs: vec![WorkspacePath::try_from("out/result.txt").unwrap()],
            stdout_path: None,
            stderr_path: None,
            output_symlink_mode: OutputSymlinkMode::default(),
            resources: ResourceRequest::default(),
            sandbox,
            network: NetworkPolicy::Unrestricted,
            timeout_ms: Some(30_000),
            success_exit_codes: vec![0],
            remote: None,
            toolchain_guard: Some(Box::new(manifest)),
        }
    }

    fn runner(&self) -> (CacheProvider, Runner) {
        let cache = CacheProvider::Local(Cas::open(self.workspace.path().join(".cas")));
        let runner = Runner::with_cache(cache.clone(), self.workspace.path(), RunOpts::default());
        (cache, runner)
    }

    fn output(&self) -> PathBuf {
        self.workspace.path().join("out/result.txt")
    }
}

fn guard_code(error: &Error) -> Option<&'static str> {
    match error {
        Error::ToolchainGuard { code, .. } => Some(code),
        _ => None,
    }
}

#[tokio::test]
async fn the_guard_resolves_roots_for_local_and_sandboxed_commands() {
    for sandbox in [SandboxMode::Off, SandboxMode::Inputs] {
        let fixture = Fixture::new();
        let (_, runner) = fixture.runner();
        let action = Fixture::action(sandbox, fixture.manifest(None));
        let result = runner.run(&action).await.unwrap();
        assert_eq!(result.result.exit_code, 0, "{sandbox:?}");
        let install = fixture.install();
        assert_eq!(
            std::fs::read_to_string(fixture.output()).unwrap(),
            format!("{0}/bin/cc|{0}", install.display()),
            "{sandbox:?}"
        );
    }
}

#[tokio::test]
async fn a_missing_installation_fails_before_running_and_is_never_cached() {
    let fixture = Fixture::new();
    let (cache, runner) = fixture.runner();
    let action = Fixture::action(
        SandboxMode::Off,
        fixture.manifest(Some(format!("sha256:{}", "0".repeat(64)))),
    );
    for _ in 0..2 {
        let error = runner.run(&action).await.unwrap_err();
        assert_eq!(guard_code(&error), Some("toolchain_unavailable"), "{error}");
        assert!(
            error
                .to_string()
                .contains(&fixture.install().display().to_string()),
            "{error}"
        );
    }
    assert!(!fixture.output().exists());
    assert!(cache
        .get_action_result(&action.digest())
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn a_sandboxed_relocatable_output_that_names_a_root_fails() {
    let fixture = Fixture::new();
    let (cache, runner) = fixture.runner();
    let mut manifest = fixture.manifest(None);
    manifest.relocatable = true;
    let action = Fixture::action(SandboxMode::Inputs, manifest.clone());
    let error = runner.run(&action).await.unwrap_err();
    assert_eq!(guard_code(&error), Some("toolchain_path_leak"), "{error}");
    assert!(cache
        .get_action_result(&action.digest())
        .await
        .unwrap()
        .is_none());

    manifest.normalize = vec![Path::new("out/result.txt").into()];
    let action = Fixture::action(SandboxMode::Inputs, manifest);
    runner.run(&action).await.unwrap();
    let marker = placeholder("compiler-12", "install");
    assert_eq!(
        std::fs::read_to_string(fixture.output()).unwrap(),
        format!("{marker}/bin/cc|{marker}")
    );
}

/// The executor hashes an installation once and later actions compare only
/// its metadata, so an edit made between actions must still be caught.
#[tokio::test]
async fn an_installation_edited_after_it_was_verified_is_hashed_again() {
    let fixture = Fixture::new();
    std::thread::sleep(
        struo_core::toolchain_guard::SETTLE_WINDOW + std::time::Duration::from_millis(200),
    );
    let (cache, runner) = fixture.runner();
    let manifest = fixture.manifest(None);
    let action = Fixture::action(SandboxMode::Off, manifest.clone());
    for _ in 0..2 {
        assert_eq!(runner.run(&action).await.unwrap().result.exit_code, 0);
    }
    std::fs::remove_file(fixture.output()).unwrap();
    std::fs::write(fixture.install().join("bin/cc"), "patched").unwrap();
    // A different key, so the result cached above cannot answer it.
    let uncached = Fixture::action(
        SandboxMode::Off,
        Manifest {
            scratch_tmpdir: false,
            ..manifest
        },
    );
    let error = runner.run(&uncached).await.unwrap_err();
    assert_eq!(guard_code(&error), Some("toolchain_unavailable"), "{error}");
    assert!(!fixture.output().exists());
    assert!(cache
        .get_action_result(&uncached.digest())
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn remote_executors_refuse_guarded_commands() {
    let fixture = Fixture::new();
    let (_, runner) = fixture.runner();
    let mut action = Fixture::action(SandboxMode::Off, fixture.manifest(None));
    if let Action::RunCommand { remote, .. } = &mut action {
        let mut binding = RemoteExecution::provider("docker");
        binding.environment = Some(format!("sha256:{}", "0".repeat(64)));
        *remote = Some(Box::new(binding));
    }
    let error = runner.run(&action).await.unwrap_err();
    assert!(
        matches!(error, Error::ToolchainGuardUnavailable { .. }),
        "{error}"
    );
}

/// The executor finds the guard installed next to its own executable. A copy
/// of this test binary stands in for an installed `struo`, so the lookup the
/// release archive relies on runs unchanged.
#[cfg(unix)]
#[test]
fn the_executor_finds_the_guard_next_to_its_own_executable() {
    if std::env::var_os(LOOKUP_CHILD).is_some() {
        return;
    }
    let guard = ensure_guard_binary();
    for expected in ["present", "absent"] {
        let installed = TempDir::new().unwrap();
        let exe = installed.path().join("struo");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        if expected == "present" {
            std::fs::copy(guard, installed.path().join("struo-toolchain-guard")).unwrap();
        }
        let output = std::process::Command::new(&exe)
            .args([
                "--exact",
                "lookup_child_runs_a_guarded_command",
                "--nocapture",
            ])
            .env_remove("STRUO_TOOLCHAIN_GUARD")
            .env(LOOKUP_CHILD, expected)
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stdout).into_owned()
            + &String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "guard {expected}: {log}");
        assert!(log.contains("1 passed"), "guard {expected}: {log}");
    }
}

/// Runs only inside the copy that the lookup test starts.
#[tokio::test]
async fn lookup_child_runs_a_guarded_command() {
    let Some(expected) = std::env::var_os(LOOKUP_CHILD) else {
        return;
    };
    let fixture = Fixture::new();
    let (_, runner) = fixture.runner();
    let action = Fixture::action(SandboxMode::Off, fixture.manifest(None));
    let outcome = runner.run(&action).await;
    if expected == "present" {
        assert_eq!(outcome.unwrap().result.exit_code, 0);
        assert_eq!(
            std::fs::read_to_string(fixture.output()).unwrap(),
            format!("{0}/bin/cc|{0}", fixture.install().display())
        );
    } else {
        let error = outcome.unwrap_err();
        assert!(
            matches!(&error, Error::ToolchainGuardUnavailable { reason } if reason.contains("is not installed next to")),
            "{error}"
        );
        assert!(!fixture.output().exists());
    }
}
