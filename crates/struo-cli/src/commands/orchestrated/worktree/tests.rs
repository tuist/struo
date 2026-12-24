use std::os::unix::fs::{symlink, PermissionsExt as _};

use super::*;

struct Pair {
    _root: tempfile::TempDir,
    local: PathBuf,
    copy: PathBuf,
    state: PathBuf,
}

impl Pair {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let local = root.path().join("local");
        fs::create_dir(&local).unwrap();
        let pair = Self {
            copy: root.path().join("copy"),
            state: root.path().join("state/held.json"),
            local,
            _root: root,
        };
        pair.git(&["init", "--quiet"]);
        pair
    }

    fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&self.local)
            .status()
            .unwrap();
        assert!(status.success());
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.local.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn read(&self) -> Snapshot {
        Snapshot::read(&self.local, &BTreeSet::new()).unwrap().0
    }

    fn send(&self, snapshot: &Snapshot, base: Option<&Snapshot>) -> (usize, Applied) {
        let mut archive = Vec::new();
        let files = pack(&self.local, snapshot, base, &mut archive).unwrap();
        (
            files,
            apply(archive.as_slice(), &self.copy, &self.state).unwrap(),
        )
    }

    fn copied(&self, path: &str) -> String {
        fs::read_to_string(self.copy.join(path)).unwrap()
    }
}

#[test]
fn the_copy_matches_the_worktree_and_a_second_sync_sends_only_changes() {
    let pair = Pair::new();
    pair.write(".gitignore", "ignored/\n");
    pair.write("src/committed.txt", "one");
    pair.write("src/deleted.txt", "bye");
    pair.write("old/only.txt", "moved");
    pair.write("tool.sh", "#!/bin/sh\n");
    fs::set_permissions(
        pair.local.join("tool.sh"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    symlink("src/committed.txt", pair.local.join("link")).unwrap();
    pair.git(&["add", "-A"]);
    pair.git(&["commit", "--quiet", "-m", "first"]);
    pair.write("src/committed.txt", "uncommitted edit");
    pair.write("untracked file.txt", "new");
    pair.write("ignored/product", "stays here");
    let first = pair.read();
    assert_eq!(pair.send(&first, None).1, Applied::Yes);
    assert_eq!(pair.copied("src/committed.txt"), "uncommitted edit");
    assert_eq!(pair.copied("untracked file.txt"), "new");
    assert!(!pair.copy.join("ignored").exists());
    assert_eq!(
        fs::read_link(pair.copy.join("link")).unwrap(),
        Path::new("src/committed.txt")
    );
    let mode = fs::metadata(pair.copy.join("tool.sh"))
        .unwrap()
        .permissions();
    assert_ne!(mode.mode() & 0o100, 0);

    // The build leaves its products in the copy.
    fs::create_dir_all(pair.copy.join("ignored")).unwrap();
    fs::write(pair.copy.join("ignored/output"), "built").unwrap();
    fs::remove_file(pair.local.join("src/deleted.txt")).unwrap();
    fs::remove_dir_all(pair.local.join("old")).unwrap();
    pair.write("src/committed.txt", "second edit");
    let second = pair.read();
    assert_eq!(pair.send(&second, Some(&first)), (1, Applied::Yes));
    assert_eq!(pair.copied("src/committed.txt"), "second edit");
    assert!(!pair.copy.join("src/deleted.txt").exists());
    assert!(!pair.copy.join("old").exists());
    assert_eq!(pair.copied("ignored/output"), "built");
}

#[test]
fn changes_against_another_copy_are_refused_until_everything_is_sent() {
    let pair = Pair::new();
    pair.write("a", "1");
    pair.write("b", "1");
    let first = pair.read();
    assert_eq!(pair.send(&first, None).1, Applied::Yes);
    pair.write("a", "2");
    let second = pair.read();

    fs::remove_file(pair.copy.join("b")).unwrap();
    assert_eq!(pair.send(&second, Some(&first)).1, Applied::Stale);
    assert_eq!(pair.copied("a"), "1");
    assert_eq!(pair.send(&second, None), (2, Applied::Yes));
    assert_eq!(pair.copied("b"), "1");
}

#[test]
fn untracked_credentials_stay_unless_named() {
    let pair = Pair::new();
    pair.write(".env", "TOKEN=1");
    pair.write(".env.example", "TOKEN=");
    pair.write("certs/dev.pem", "key");
    pair.write("tracked.pem", "public");
    pair.git(&["add", "tracked.pem"]);
    let (snapshot, withheld) = Snapshot::read(&pair.local, &BTreeSet::new()).unwrap();
    assert_eq!(
        snapshot.0.keys().collect::<Vec<_>>(),
        [".env.example", "tracked.pem"]
    );
    assert_eq!(withheld.0, [".env", "certs/dev.pem"]);
    let include = BTreeSet::from([".env".to_owned()]);
    let (snapshot, withheld) = Snapshot::read(&pair.local, &include).unwrap();
    assert!(snapshot.0.contains_key(".env"));
    assert_eq!(withheld.0, ["certs/dev.pem"]);
}

#[test]
fn a_link_in_the_copy_cannot_lead_a_write_outside_it() {
    let pair = Pair::new();
    pair.write("dir/file", "mine");
    let snapshot = pair.read();
    let outside = pair.copy.with_file_name("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(&pair.copy).unwrap();
    symlink(&outside, pair.copy.join("dir")).unwrap();
    assert_eq!(pair.send(&snapshot, None).1, Applied::Yes);
    assert_eq!(pair.copied("dir/file"), "mine");
    assert!(fs::read_dir(&outside).unwrap().next().is_none());
    assert!(checked("../up").is_err() && checked("/abs").is_err());
}

#[test]
fn an_edit_during_packing_that_is_undone_does_not_stay_in_the_copy() {
    let pair = Pair::new();
    pair.write("a", "original");
    let snapshot = pair.read();
    pair.write("a", "edited while packing");
    assert_eq!(pair.send(&snapshot, None).1, Applied::Yes);
    pair.write("a", "original");
    let undone = pair.read();
    assert_eq!(undone, snapshot);
    assert_eq!(pair.send(&undone, Some(&snapshot)).1, Applied::Stale);
    assert_eq!(pair.send(&undone, None).1, Applied::Yes);
    assert_eq!(pair.copied("a"), "original");
}

#[test]
fn outputs_changed_or_removed_here_are_not_taken_as_held() {
    let root = tempfile::tempdir().unwrap();
    let (built, here) = (root.path().join("built"), root.path().join("here"));
    let state = root.path().join("state.json");
    fs::create_dir_all(built.join("lib/empty")).unwrap();
    fs::write(built.join("lib/a"), "1").unwrap();
    fs::write(built.join("lib/b"), "1").unwrap();
    let take = |base: Option<&Snapshot>| {
        let current = Snapshot::walk(&built).unwrap();
        let mut archive = Vec::new();
        let sent = pack(&built, &current, base, &mut archive).unwrap();
        assert_eq!(
            apply(archive.as_slice(), &here, &state).unwrap(),
            Applied::Yes
        );
        sent
    };
    assert_eq!(take(None), 3);
    assert!(here.join("lib/empty").is_dir());

    // A file only this computer built does not matter, and stays.
    fs::write(here.join("mine"), "local").unwrap();
    fs::write(built.join("lib/a"), "2").unwrap();
    fs::remove_file(built.join("lib/b")).unwrap();
    let held = Snapshot::still_held(&here, &state).unwrap();
    assert_eq!(take(Some(&held)), 1);
    assert_eq!(fs::read_to_string(here.join("lib/a")).unwrap(), "2");
    assert!(!here.join("lib/b").exists() && here.join("mine").exists());

    // Same size, so only the content tells.
    fs::write(here.join("lib/a"), "3").unwrap();
    assert!(Snapshot::still_held(&here, &state).is_none());
    assert_eq!(take(None), 2);
    assert_eq!(fs::read_to_string(here.join("lib/a")).unwrap(), "2");
    fs::remove_file(here.join("lib/a")).unwrap();
    assert!(Snapshot::still_held(&here, &state).is_none());
}
