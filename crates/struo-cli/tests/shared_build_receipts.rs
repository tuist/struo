//! A checkout may take a finished build from another one on the same machine
//! only when it would have built the same thing. Spawns the real binary in
//! two checkouts that share a cache.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;

const MODULE: &str = r#"
def _app_impl(ctx):
    out = ctx["build_dir"]
    script = ctx["attr"]["script"]
    run_action(
        argv = ["/bin/sh", "-c", script + "; printf ran >> \"$2\"", "sh", out, host_env("HOME") + "/runs"],
        inputs = ["source"],
        outputs = [out + "/" + name for name in ctx["attr"]["results"]],
        create_dirs = [out],
    )
    return {}

app = target_kind(
    attrs = [
        attr("script", "string", required = True),
        attr("results", "list<string>", required = True),
    ],
    verbs = [verb("build", ["default"])],
    impl = _app_impl,
)
"#;
const COPY: &str = "script = 'cat source > $1/app', results = ['app']";

struct Machine(tempfile::TempDir);

impl Machine {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn checkout(&self, name: &str, attributes: &str) -> PathBuf {
        let root = self.0.path().canonicalize().unwrap().join(name);
        std::fs::create_dir_all(root.join("modules")).unwrap();
        std::fs::write(root.join("modules/kinds.star"), MODULE).unwrap();
        std::fs::write(root.join("source"), "one").unwrap();
        std::fs::write(
            root.join("struo.star"),
            format!("load('modules/kinds.star', 'app')\nmodules(paths = ['modules/*.star'])\napp(name = 'app', {attributes})\n"),
        )
        .unwrap();
        git(&root, &["init", "-q"]);
        commit(&root, "first");
        root
    }

    /// Build and answer whether the build came from another checkout.
    fn build(&self, checkout: &Path, sharing: &str) -> bool {
        let home = self.0.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_struo"))
            .current_dir(checkout)
            .args(["build", "app"])
            .env("HOME", &home)
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("STRUO_CHANGE_TRACKER", "1")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_SHARED_BUILD_RECEIPTS", sharing)
            .env("RUST_LOG", "struo_engine=debug")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "build failed: {log}");
        log.contains("restored a build another checkout shared")
    }

    /// Build and share the result before returning.
    fn share(&self, checkout: &Path) {
        self.build(checkout, "0");
        self.build(checkout, "publish");
    }

    fn runs(&self) -> usize {
        std::fs::read_to_string(self.0.path().join("home/runs"))
            .unwrap()
            .matches("ran")
            .count()
    }
}

fn git(checkout: &Path, arguments: &[&str]) {
    let status = Command::new("git")
        .current_dir(checkout)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(arguments)
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .status()
        .unwrap();
    assert!(status.success());
}

fn commit(checkout: &Path, message: &str) {
    git(checkout, &["add", "source", "modules", "struo.star"]);
    git(checkout, &["commit", "-q", "--allow-empty", "-m", message]);
}

fn app(checkout: &Path) -> String {
    std::fs::read_to_string(checkout.join(".struo/out/app/app")).unwrap()
}

#[test]
fn a_checkout_with_the_same_content_restores_the_build_and_rebuilds_after_an_edit() {
    let machine = Machine::new();
    let first = machine.checkout("first", COPY);
    let second = machine.checkout("second", COPY);
    machine.share(&first);

    assert!(machine.build(&second, "1"));
    assert_eq!(app(&second), "one");
    assert_eq!(machine.runs(), 1);

    std::fs::write(second.join("source"), "two").unwrap();
    assert!(!machine.build(&second, "1"));
    assert_eq!(app(&second), "two");
    assert_eq!(app(&first), "one");
}

#[test]
fn a_checkout_that_differs_builds_for_itself() {
    type Change = fn(&Path);
    let differences: [(&str, Change); 4] = [
        ("a source", |root| {
            std::fs::write(root.join("source"), "two").unwrap();
        }),
        ("a file the build never declared", |root| {
            std::fs::write(root.join("undeclared"), "").unwrap();
        }),
        ("an executable bit", |root| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(root.join("source"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }),
        ("the commit", |root| commit(root, "second")),
    ];
    for (name, change) in differences {
        let machine = Machine::new();
        let first = machine.checkout("first", COPY);
        let second = machine.checkout("second", COPY);
        machine.share(&first);
        change(&second);

        assert!(!machine.build(&second, "1"), "{name}");
        assert_eq!(
            app(&second),
            std::fs::read_to_string(second.join("source")).unwrap(),
            "{name}"
        );
    }
}

#[test]
fn a_build_that_belongs_to_its_checkout_is_not_shared() {
    for (name, attributes) in [
        (
            "an output holds the checkout path",
            "script = 'pwd > $1/app', results = ['app']",
        ),
        (
            "an output lies inside another",
            "script = 'mkdir -p $1/tree; printf x > $1/tree/file', results = ['tree', 'tree/file']",
        ),
        ("a source is a link out of the workspace", COPY),
    ] {
        let machine = Machine::new();
        let checkouts = ["first", "second"].map(|checkout| {
            let root = machine.checkout(checkout, attributes);
            if name.contains("link") {
                std::os::unix::fs::symlink("/etc/hostname", root.join("link")).unwrap();
            }
            root
        });
        machine.share(&checkouts[0]);

        assert!(!machine.build(&checkouts[1], "1"), "{name}");
    }
}
