//! Drives the guard binary through each outcome against a fake installation.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use struo_toolchain_guard::{
    measure, placeholder, root_digest, stat_fingerprint, survey, Entry, EntryKind, Manifest,
    Marker, MarkerCode, Measurement, Root, Verified, Within, PROTOCOL, RESERVED_STATUS,
    SETTLE_WINDOW,
};

struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    /// `<dir>/opt/compiler-12/` holds an installation with a `bin/cc` script
    /// that writes its own location into the file it is given.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let install = dir.path().join("opt/compiler-12");
        fs::create_dir_all(install.join("bin")).unwrap();
        fs::create_dir_all(dir.path().join("out")).unwrap();
        fs::write(install.join("bin/cc"), "compiler").unwrap();
        Self { dir }
    }

    fn install(&self) -> PathBuf {
        fs::canonicalize(self.dir.path().join("opt/compiler-12")).unwrap()
    }

    fn root(&self) -> Root {
        let entries = vec![Entry {
            kind: EntryKind::Tree,
            path: "bin".into(),
        }];
        let install = self.install();
        Root {
            instance: "compiler-12".into(),
            root: "install".into(),
            env: None,
            within: None,
            candidates: vec![format!("{}/opt/compiler-*", self.dir.path().display())],
            digest: Some(root_digest(&install, &entries).unwrap()),
            entries,
            verified: Vec::new(),
            read: Vec::new(),
        }
    }

    fn output(&self) -> PathBuf {
        self.dir.path().join("out/result.txt")
    }

    fn relative_output() -> PathBuf {
        PathBuf::from("out/result.txt")
    }

    fn run(&self, manifest: &Manifest, command: &[String]) -> (i32, Option<Marker>) {
        let manifest_path = self.dir.path().join("manifest.json");
        let marker_path = self.dir.path().join("marker.json");
        let _ = fs::remove_file(&marker_path);
        fs::write(&manifest_path, serde_json::to_vec(manifest).unwrap()).unwrap();
        let status = Command::new(env!("CARGO_BIN_EXE_struo-toolchain-guard"))
            .arg("run")
            .arg(&manifest_path)
            .arg(&marker_path)
            .arg(self.dir.path())
            .arg("--")
            .args(command)
            .status()
            .unwrap();
        (status.code().unwrap(), Marker::read(&marker_path).unwrap())
    }

    fn manifest(&self) -> Manifest {
        Manifest {
            protocol: PROTOCOL,
            roots: vec![self.root()],
            outputs: vec![Self::relative_output()],
            ..Manifest::default()
        }
    }
}

fn marker() -> String {
    placeholder("compiler-12", "install")
}

fn write_command(output: &Path, text: &str) -> Vec<String> {
    vec![
        "/bin/sh".into(),
        "-c".into(),
        format!("printf '%s' \"$0\" > '{}'", output.display()),
        text.into(),
    ]
}

#[test]
fn expands_placeholders_and_returns_the_command_status() {
    let fixture = Fixture::new();
    let mut manifest = fixture.manifest();
    manifest
        .action_env
        .insert("COMPILER_HOME".into(), Some(format!("{}/bin", marker())));
    let command = vec![
        "/bin/sh".into(),
        "-c".into(),
        format!(
            "printf '%s|%s' \"$0\" \"$COMPILER_HOME\" > '{}'; exit 7",
            fixture.output().display()
        ),
        format!("{}/bin/cc", marker()),
    ];
    let (status, written) = fixture.run(&manifest, &command);
    assert_eq!((status, written), (7, None));
    let install = fixture.install();
    assert_eq!(
        fs::read_to_string(fixture.output()).unwrap(),
        format!("{0}/bin/cc|{0}/bin", install.display())
    );
}

#[test]
fn scratch_home_and_tmpdir_are_fresh_and_removed_afterwards() {
    let fixture = Fixture::new();
    let mut manifest = fixture.manifest();
    manifest.scratch_tmpdir = true;
    manifest.scratch_home = true;
    let command = vec![
        "/bin/sh".into(),
        "-c".into(),
        format!(
            "touch \"$HOME/written\" \"$TMPDIR/written\" && printf '%s\\n%s' \"$HOME\" \"$TMPDIR\" > '{}'",
            fixture.output().display()
        ),
    ];
    let previous_home = std::env::var("HOME").unwrap_or_default();
    assert_eq!(fixture.run(&manifest, &command), (0, None));
    let written = fs::read_to_string(fixture.output()).unwrap();
    let (home, tmpdir) = written.split_once('\n').unwrap();
    assert_ne!(home, previous_home);
    assert_ne!(home, tmpdir);
    assert!(!Path::new(home).exists() && !Path::new(tmpdir).exists());
}

#[test]
fn reports_unavailable_without_running_when_no_candidate_matches() {
    let fixture = Fixture::new();
    let mut manifest = fixture.manifest();
    manifest.roots[0].digest = Some("sha256:other".into());
    let (status, written) = fixture.run(&manifest, &write_command(&fixture.output(), "ran"));
    let written = written.expect("a marker");
    assert_eq!(status, RESERVED_STATUS);
    assert_eq!(written.code, MarkerCode::ToolchainUnavailable);
    assert_eq!(written.roots[0].candidates[0].real, fixture.install());
    assert!(!fixture.output().exists());
}

#[test]
fn a_command_exiting_with_the_reserved_status_writes_no_marker() {
    let fixture = Fixture::new();
    let command = vec![
        "/bin/sh".into(),
        "-c".into(),
        format!("exit {RESERVED_STATUS}"),
    ];
    assert_eq!(
        fixture.run(&fixture.manifest(), &command),
        (RESERVED_STATUS, None)
    );
}

#[test]
fn deletes_outputs_when_the_installation_changes_during_the_run() {
    let fixture = Fixture::new();
    let command = vec![
        "/bin/sh".into(),
        "-c".into(),
        format!(
            "echo out > '{}' && echo patched > '{}/bin/cc'",
            fixture.output().display(),
            fixture.install().display()
        ),
    ];
    let (status, written) = fixture.run(&fixture.manifest(), &command);
    assert_eq!(status, RESERVED_STATUS);
    assert_eq!(written.unwrap().code, MarkerCode::ToolchainChanged);
    assert!(!fixture.output().exists());
}

#[test]
fn relocatable_outputs_may_not_name_a_root_unless_normalized() {
    let fixture = Fixture::new();
    let mut manifest = fixture.manifest();
    manifest.relocatable = true;
    let command = write_command(&fixture.output(), &format!("{}/bin/cc", marker()));

    let (status, written) = fixture.run(&manifest, &command);
    let written = written.expect("a marker");
    assert_eq!(status, RESERVED_STATUS);
    assert_eq!(written.code, MarkerCode::ToolchainPathLeak);
    assert_eq!(written.outputs, [fixture.output()]);
    assert!(!fixture.output().exists());

    manifest.normalize = vec![Fixture::relative_output()];
    assert_eq!(fixture.run(&manifest, &command), (0, None));
    assert_eq!(
        fs::read_to_string(fixture.output()).unwrap(),
        format!("{}/bin/cc", marker())
    );

    let parent = fixture.install().parent().unwrap().to_path_buf();
    let ancestor = write_command(
        &fixture.output(),
        &format!("{}/bin/cc {}", marker(), parent.display()),
    );
    // The parent is the glob's fixed base, which is not a root spelling.
    assert_eq!(fixture.run(&manifest, &ancestor), (0, None));
}

#[test]
fn rejects_a_placeholder_for_a_root_outside_the_manifest() {
    let fixture = Fixture::new();
    let command = vec![format!("{}/bin/cc", placeholder("other", "install"))];
    let (status, written) = fixture.run(&fixture.manifest(), &command);
    assert_eq!(status, RESERVED_STATUS);
    assert_eq!(written.unwrap().code, MarkerCode::ToolchainGuardError);
}

#[test]
fn verified_installations_are_accepted_by_metadata_until_they_change() {
    let fixture = Fixture::new();
    std::thread::sleep(SETTLE_WINDOW + std::time::Duration::from_millis(200));
    let install = fixture.install();
    let measurements = fixture.dir.path().join("measured.json");
    let command = write_command(&fixture.output(), "ran");

    let mut manifest = fixture.manifest();
    manifest.measurements = Some(measurements.clone());
    assert_eq!(fixture.run(&manifest, &command), (0, None));
    let measured: Vec<Measurement> =
        serde_json::from_slice(&fs::read(&measurements).unwrap()).unwrap();
    let stat = stat_fingerprint(&install, &manifest.roots[0].entries)
        .unwrap()
        .unwrap();
    assert_eq!(measured.len(), 1);
    assert_eq!(measured[0].real, install);
    assert_eq!(Some(&measured[0].digest), manifest.roots[0].digest.as_ref());
    assert_eq!(measured[0].stat, stat);

    // No content hashes to this digest, so only the metadata hint accepts it.
    fs::remove_file(&measurements).unwrap();
    manifest.roots[0].digest = Some("sha256:vouched".into());
    manifest.roots[0].verified = vec![Verified {
        real: install.clone(),
        stat,
    }];
    assert_eq!(fixture.run(&manifest, &command), (0, None));
    assert!(
        !measurements.exists(),
        "a verified installation is not hashed"
    );

    let patch = vec![
        "/bin/sh".into(),
        "-c".into(),
        format!(
            "echo out > '{}' && echo patched > '{}/bin/cc'",
            fixture.output().display(),
            install.display()
        ),
    ];
    let (status, written) = fixture.run(&manifest, &patch);
    assert_eq!(status, RESERVED_STATUS);
    assert_eq!(written.unwrap().code, MarkerCode::ToolchainChanged);
    assert!(!fixture.output().exists());

    let (status, written) = fixture.run(&manifest, &command);
    let written = written.expect("a marker");
    assert_eq!(status, RESERVED_STATUS);
    assert_eq!(written.code, MarkerCode::ToolchainUnavailable);
    assert_ne!(written.roots[0].candidates[0].digest, "sha256:vouched");
}

/// Two installations, each with a `lib/sysroot` root inside it.
fn two_installations(fixture: &Fixture) -> (Root, Root, PathBuf) {
    let newer = fixture.dir.path().join("opt/compiler-13");
    fs::create_dir_all(newer.join("bin")).unwrap();
    fs::write(newer.join("bin/cc"), "compiler 13").unwrap();
    for (install, text) in [(fixture.install(), "12"), (newer.clone(), "13")] {
        fs::create_dir_all(install.join("lib/sysroot")).unwrap();
        fs::write(install.join("lib/sysroot/VERSION"), text).unwrap();
    }
    let sysroot = Root {
        instance: "compiler-12".into(),
        root: "sysroot".into(),
        within: Some(Within {
            root: "install".into(),
            path: "lib/sysroot".into(),
        }),
        entries: vec![Entry {
            kind: EntryKind::File,
            path: "VERSION".into(),
        }],
        read: vec!["VERSION".into()],
        ..Root::default()
    };
    (fixture.root(), sysroot, fs::canonicalize(newer).unwrap())
}

#[test]
fn a_root_inside_another_root_comes_from_the_same_installation() {
    let fixture = Fixture::new();
    let (mut install, mut sysroot, newer) = two_installations(&fixture);

    let surveyed = survey(&[install.clone(), sysroot.clone()]).unwrap();
    assert!(surveyed[0].candidates.iter().all(|c| c.digest.is_empty()));
    let found: Vec<_> = surveyed[1]
        .candidates
        .iter()
        .map(|c| (c.within.clone().unwrap(), c.files["VERSION"].clone()))
        .collect();
    assert_eq!(
        found,
        [
            (fixture.install(), "12".to_string()),
            (newer.clone(), "13".to_string())
        ]
    );
    let measured = measure(&[install.clone(), sysroot.clone()]).unwrap();
    assert_eq!(
        measured[1].candidates[1].digest,
        root_digest(&newer.join("lib/sysroot"), &sysroot.entries).unwrap()
    );

    install.digest = Some(root_digest(&newer, &install.entries).unwrap());
    sysroot.digest = Some(root_digest(&newer.join("lib/sysroot"), &sysroot.entries).unwrap());
    let manifest = Manifest {
        protocol: PROTOCOL,
        roots: vec![sysroot.clone(), install.clone()],
        ..fixture.manifest()
    };
    let command = write_command(
        &fixture.output(),
        &format!("{}/VERSION", placeholder("compiler-12", "sysroot")),
    );
    assert_eq!(fixture.run(&manifest, &command), (0, None));
    assert_eq!(
        fs::read_to_string(fixture.output()).unwrap(),
        format!("{}/lib/sysroot/VERSION", newer.display())
    );

    // The older installation's sysroot matches its digest, but it is not
    // inside the installation the `install` root accepted.
    let older = fixture.install().join("lib/sysroot");
    let mut mixed = manifest;
    mixed.roots[0].digest = Some(root_digest(&older, &sysroot.entries).unwrap());
    fs::remove_file(fixture.output()).unwrap();
    let (status, written) = fixture.run(&mixed, &command);
    let written = written.expect("a marker");
    assert_eq!(status, RESERVED_STATUS);
    assert_eq!(written.code, MarkerCode::ToolchainUnavailable);
    assert_eq!(written.roots[0].root, "sysroot");
    assert!(!fixture.output().exists());
}
