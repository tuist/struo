#![cfg(unix)]

use std::process::{Command, Output};

const MODULE: &str = r#"
def _seed(ctx):
    if ctx["label"]["name"] == "other":
        return {"deferred": [defer_graph(key = "other-discovery", after = [], implementation = "unrelated", promises = {"other-ready": "product"}, selectors = {"unrelated_": "./other-ready"})]}
    return {"targets": [{"name": "discovery-input", "kind": "metadata"}], "deferred": [defer_graph(key = "discovery", after = ["./discovery-input"], implementation = "discover", promises = {"ready": "product"}, selectors = {"generated_": "./ready"})]}

def discover(ctx):
    return {"deferred": [defer_graph(key = "converged", after = ctx["after"], implementation = "finish", promises = {"ready": "product"})]}

def finish(ctx):
    return {"targets": [
        {"name": "ready", "kind": "product"},
        {"name": "generated_source-v2", "kind": "product"},
    ]}

def unrelated(ctx):
    fail("unrelated owner must not execute")

def _metadata(ctx):
    out = declare_output("manifest.txt")
    run_action(argv = ["/bin/sh", "-c", "printf discovered >> discovery-count; printf x > \"$1\"", "sh", out], outputs = [out], cacheable = False)
    return {}

def _product(ctx):
    write_path(declare_output(ctx["verb"] + ".txt"), ctx["label"]["name"])
    return {}

metadata = target_kind(verbs = [verb("build", ["default"])], impl = _metadata)
product = target_kind(verbs = [verb("build", ["default"]), verb("run", ["default"]), verb("test", ["default"])], impl = _product)
project = target_kind(resolver = _seed)
"#;

struct Workspace {
    root: tempfile::TempDir,
    home: tempfile::TempDir,
}

impl Workspace {
    fn new(module: &str, package: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("modules")).unwrap();
        std::fs::write(root.path().join("modules/selectors.star"), module).unwrap();
        let targets = "[[target]]\nname = \"app\"\nkind = \"project\"\n\n[[target]]\nname = \"other\"\nkind = \"project\"\n";
        let mut manifest = "[modules]\npaths = [\"modules/*.star\"]\n".to_string();
        if package.is_empty() {
            manifest.push_str(targets);
        } else {
            std::fs::create_dir_all(root.path().join(package)).unwrap();
            std::fs::write(root.path().join(package).join("struo.toml"), targets).unwrap();
        }
        std::fs::write(root.path().join("struo.toml"), manifest).unwrap();
        Self {
            root,
            home: tempfile::tempdir().unwrap(),
        }
    }

    fn invoke(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(self.root.path())
            .args(["--format", "json", "--memory-limit", "2GiB"])
            .args(args)
            .env("HOME", self.home.path())
            .env("XDG_CACHE_HOME", self.home.path().join("cache"))
            .env("XDG_STATE_HOME", self.home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN")
            .output()
            .unwrap()
    }
}

#[allow(clippy::needless_pass_by_value)]
fn succeeds(output: Output) {
    assert!(
        output.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[test]
fn generated_selectors_discover_only_the_claimed_same_package_owner() {
    for package in ["", "nested"] {
        for args in [
            vec!["build"],
            vec!["run"],
            vec!["test"],
            vec!["test", "--jobs", "1"],
        ] {
            let workspace = Workspace::new(MODULE, package);
            let selector = if package.is_empty() {
                "generated_source-v2"
            } else {
                "nested/generated_source-v2"
            };
            let mut command = vec![args[0], selector];
            command.extend_from_slice(&args[1..]);
            succeeds(workspace.invoke(&command));
            let path = workspace.root.path().join(".struo/out").join(selector);
            assert_eq!(
                std::fs::read_to_string(path.join(format!("{}.txt", args[0]))).unwrap(),
                "generated_source-v2"
            );
            assert_eq!(
                std::fs::read_to_string(workspace.root.path().join("discovery-count")).unwrap(),
                "discovered"
            );
            let anchor = if package.is_empty() {
                "ready"
            } else {
                "nested/ready"
            };
            assert!(!workspace
                .root
                .path()
                .join(".struo/out")
                .join(anchor)
                .join("build.txt")
                .exists());
        }
    }
}

#[test]
fn overlapping_prefixes_fail_before_either_owner_expands() {
    let workspace = Workspace::new(
        &MODULE
            .replace(
                "\"unrelated_\": \"./other-ready\"",
                "\"generated_source\": \"./other-ready\"",
            )
            .replace(
                "def discover(ctx):",
                "def discover(ctx):\n    fail(\"selected owner must not execute\")",
            ),
        "",
    );
    let output = workspace.invoke(&["build", "generated_source-v2"]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("ambiguous deferred selector prefixes"),
        "{error}"
    );
    assert!(
        !error.contains("unrelated owner must not execute"),
        "{error}"
    );
    assert!(
        !error.contains("selected owner must not execute"),
        "{error}"
    );
    assert!(!workspace.root.path().join("discovery-count").exists());
}

#[test]
fn unclaimed_and_claimed_but_absent_selectors_do_not_run_unrelated_owners() {
    for selector in ["unknown_source", "generated_missing"] {
        let workspace = Workspace::new(MODULE, "");
        let output = workspace.invoke(&["build", selector]);
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("no target matches"), "{error}");
        assert!(
            !error.contains("unrelated owner must not execute"),
            "{error}"
        );
    }
}

#[test]
fn selector_declarations_reject_invalid_or_excessive_mappings() {
    let many = (0..65)
        .map(|index| format!("\"prefix{index}_\": \"ready\""))
        .collect::<Vec<_>>()
        .join(", ");
    let bytes = (0..20)
        .map(|index| format!("\"{index}{}\": \"ready\"", "x".repeat(900)))
        .collect::<Vec<_>>()
        .join(", ");
    for mapping in [
        "{\"\": \"ready\"}".to_string(),
        "{\"../outside_\": \"ready\"}".to_string(),
        "{\"generated_\": \"../ready\"}".to_string(),
        "{\"generated_\": \"not-promised\"}".to_string(),
        "{\"generated_\": 17}".to_string(),
        "{\"generated_\": \"ready\", \"./generated_\": \"ready\"}".to_string(),
        format!("{{\"{}\": \"ready\"}}", "x".repeat(1025)),
        format!("{{{many}}}"),
        format!("{{{bytes}}}"),
    ] {
        let workspace = Workspace::new(
            &MODULE.replace("{\"generated_\": \"./ready\"}", &mapping),
            "",
        );
        let output = workspace.invoke(&["build", "generated_source-v2"]);
        assert!(!output.status.success(), "accepted {mapping}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("selector"), "{mapping}: {error}");
        assert!(
            !error.contains("unrelated owner must not execute"),
            "{error}"
        );
    }
}
