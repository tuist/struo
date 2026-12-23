use std::path::Path;

use serde_json::{json, Value};

use super::sources::Source;
use super::{check_with, refresh_value, RefreshOptions};

const FAMILY: &str = r#"
def _version(files):
    return files.get("VERSION", "").strip()

def _accepts(selector, candidates):
    found = []
    for index, candidate in enumerate(candidates["install"]):
        if _version(candidate["files"]) == selector["version"]:
            return {"install": index}
        found.append(_version(candidate["files"]))
    return "found " + ", ".join(sorted(found))

def _producer(selector, installation):
    files = installation["files"]
    return {
        "record": {"version": _version(files["install"])},
        "components": {"cross": {"settings": files["cross"]["lib/SETTINGS"]}},
        "sidecars": {"modules": {"core": ["lib/core.mod"]}},
    }

example_compiler = toolchain_family(
    name = "example-compiler",
    schema = "struo.example-compiler.facts.v1",
    roots = {"install": {"candidates": ["INSTALLS/compiler-*"]}},
    evidence = {"install": [{"kind": "file", "path": "VERSION"}, {"kind": "tree", "path": "bin"}]},
    read = {"install": ["VERSION"]},
    components = {"cross": {
        "roots": {"cross": {"within": "install", "path": "sysroots/cross"}},
        "evidence": {"cross": [{"kind": "tree", "path": "lib"}]},
        "read": {"cross": ["lib/SETTINGS"]},
    }},
    action_env = {"COMPILER_HOME": [{"root": "install"}]},
    accepts = _accepts,
    producer = _producer,
)
"#;

/// A workspace whose module declares `example-compiler`, and two
/// installations of it, 12.4 and 13.0, each with a `cross` sysroot.
fn workspace(version: &str) -> tempfile::TempDir {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    for installed in ["12.4", "13.0"] {
        let install = root.join(format!("installs/compiler-{installed}"));
        std::fs::create_dir_all(install.join("bin")).unwrap();
        std::fs::create_dir_all(install.join("sysroots/cross/lib")).unwrap();
        std::fs::write(install.join("VERSION"), format!("{installed}\n")).unwrap();
        std::fs::write(install.join("bin/cc"), format!("cc {installed}")).unwrap();
        std::fs::write(
            install.join("sysroots/cross/lib/SETTINGS"),
            format!("cross-{installed}"),
        )
        .unwrap();
    }
    std::fs::create_dir_all(root.join("modules")).unwrap();
    let installs = std::fs::canonicalize(root.join("installs")).unwrap();
    std::fs::write(
        root.join("modules/compiler.star"),
        FAMILY.replace("INSTALLS", &installs.display().to_string()),
    )
    .unwrap();
    std::fs::write(
        root.join("struo.star"),
        format!(
            "modules(paths = [\"modules/compiler.star\"])\n\ntoolchain(\n    name = \"compiler-12\",\n    family = \"example-compiler\",\n    select = {{\"version\": \"{version}\"}},\n    platforms = [\"{}\"],\n    components = [\"cross\"],\n    facts = \"toolchains/compiler-12.facts.json\",\n)\n",
            struo_frontend::host_toolchain_platform().unwrap()
        ),
    )
    .unwrap();
    workspace
}

fn outcome(value: &Value) -> (&str, &str) {
    let instance = &value["instances"][0];
    (
        instance["outcome"].as_str().unwrap_or(""),
        instance["code"].as_str().unwrap_or(""),
    )
}

/// Check every instance with this host measured twice, as two sources
/// that declare different image identities.
fn check_on_two_hosts(root: &Path) -> Value {
    let selected = super::selected_instances(root, &[]).unwrap();
    let source = |identity: &str| Source {
        probe: &struo_frontend::HostProbe,
        runner: &struo_frontend::NoProducerActions,
        identity: identity.into(),
    };
    check_with(root, &selected, &[source("image a"), source("image b")]).unwrap()
}

fn record(workspace: &Path) -> Value {
    serde_json::from_slice(
        &std::fs::read(workspace.join("toolchains/compiler-12.facts.json")).unwrap(),
    )
    .unwrap()
}

#[test]
fn refresh_commits_the_accepted_installation_and_its_components() {
    let workspace = workspace("12.4");
    let root = workspace.path();
    let refreshed = refresh_value(root, &RefreshOptions::default()).unwrap();
    assert_eq!(outcome(&refreshed), ("committed", ""), "{refreshed}");

    let record = record(root);
    let platform = struo_frontend::host_toolchain_platform().unwrap();
    let variant = &record["variants"][platform];
    assert_eq!(variant["record"], json!({"version": "12.4"}));
    assert_eq!(
        variant["action_env"],
        json!({"COMPILER_HOME": [{"root": "install"}]})
    );
    let cross = &variant["components"]["cross"];
    assert_eq!(cross["record"], json!({"settings": "cross-12.4"}));
    assert_eq!(
        cross["roots"]["cross"],
        json!({"within": "install", "path": "sysroots/cross"})
    );
    let install = std::fs::canonicalize(root.join("installs/compiler-12.4")).unwrap();
    let entries = [struo_core::toolchain_guard::Entry {
        kind: struo_core::toolchain_guard::EntryKind::Tree,
        path: "lib".into(),
    }];
    assert_eq!(
        cross["evidence"]["roots"]["cross"],
        struo_core::toolchain_guard::root_digest(&install.join("sysroots/cross"), &entries)
            .unwrap()
    );
    assert_eq!(record["sidecars"][0]["name"], "modules");

    // The guard finds the component inside the accepted installation from
    // the committed record alone.
    let mut roots = Vec::new();
    for scope in [variant, cross] {
        roots.extend(
            struo_frontend::scope_guard_roots("compiler-12", scope.as_object().unwrap()).unwrap(),
        );
    }
    let output = root.join("settings.txt");
    let manifest = struo_core::toolchain_guard::Manifest {
        protocol: struo_core::toolchain_guard::PROTOCOL,
        roots,
        ..Default::default()
    };
    let status = struo_core::toolchain_guard::run(
        &manifest,
        root,
        &[
            "/bin/sh".into(),
            "-c".into(),
            format!("cat \"$0\" > '{}'", output.display()),
            format!(
                "{}/lib/SETTINGS",
                struo_core::toolchain_guard::placeholder("compiler-12", "cross")
            ),
        ],
    )
    .unwrap();
    assert_eq!(
        (status, std::fs::read_to_string(&output).unwrap().as_str()),
        (0, "cross-12.4")
    );

    let again = refresh_value(root, &RefreshOptions::default()).unwrap();
    assert_eq!(outcome(&again), ("unchanged", ""), "{again}");
    let checked = check_on_two_hosts(root);
    assert_eq!(outcome(&checked), ("unchanged", ""), "{checked}");

    std::fs::write(install.join("sysroots/cross/lib/SETTINGS"), "patched").unwrap();
    let checked = check_on_two_hosts(root);
    assert_eq!(checked["ok"], false);
    assert_eq!(
        outcome(&checked),
        ("failed", "toolchain_facts_stale"),
        "{checked}"
    );
}

#[test]
fn refresh_explains_an_installation_or_family_it_cannot_use() {
    let workspace = workspace("99.0");
    let root = workspace.path();
    let refreshed = refresh_value(root, &RefreshOptions::default()).unwrap();
    assert_eq!(outcome(&refreshed), ("failed", "toolchain_unavailable"));
    let message = refreshed["instances"][0]["message"].as_str().unwrap();
    assert!(message.contains("found 12.4, 13.0"), "{message}");
    assert!(!root.join("toolchains/compiler-12.facts.json").exists());

    let manifest = std::fs::read_to_string(root.join("struo.star")).unwrap();
    std::fs::write(
        root.join("struo.star"),
        manifest.replace("\"example-compiler\"", "\"other-compiler\""),
    )
    .unwrap();
    let refreshed = refresh_value(root, &RefreshOptions::default()).unwrap();
    assert_eq!(outcome(&refreshed), ("failed", "toolchain_family_unknown"));
    let message = refreshed["instances"][0]["message"].as_str().unwrap();
    assert!(message.contains("example-compiler"), "{message}");
}

/// Measures the host's files while reporting another platform, and records
/// what it was asked to hash, as a worker of an executor would.
struct Worker {
    platform: &'static str,
    digested: std::cell::RefCell<Vec<std::path::PathBuf>>,
}

impl struo_frontend::InstallationProbe for Worker {
    fn platform(&self) -> Option<&str> {
        Some(self.platform)
    }

    fn place(&self) -> String {
        "a worker".into()
    }

    fn survey(
        &self,
        roots: &[struo_core::toolchain_guard::Root],
    ) -> Result<Vec<struo_core::toolchain_guard::MeasuredRoot>, String> {
        struo_frontend::HostProbe.survey(roots)
    }

    fn digest(
        &self,
        installations: &[struo_core::toolchain_guard::DigestRequest],
    ) -> Result<Vec<String>, String> {
        self.digested
            .borrow_mut()
            .extend(installations.iter().map(|install| install.real.clone()));
        struo_frontend::HostProbe.digest(installations)
    }
}

#[test]
fn a_worker_measures_another_platform_and_hashes_only_the_accepted_installation() {
    let workspace = workspace("12.4");
    let root = workspace.path();
    let host = struo_frontend::host_toolchain_platform().unwrap();
    let platform = if host == "macos-arm64" {
        "linux-x86_64"
    } else {
        "macos-arm64"
    };
    let manifest = std::fs::read_to_string(root.join("struo.star")).unwrap();
    std::fs::write(
        root.join("struo.star"),
        manifest.replace(&format!("[\"{host}\"]"), &format!("[\"{platform}\"]")),
    )
    .unwrap();
    let instance = &super::selected_instances(root, &[]).unwrap()[0];
    assert!(super::produce(
        root,
        instance,
        &struo_frontend::HostProbe,
        &struo_frontend::NoProducerActions
    )
    .is_err());

    let worker = Worker {
        platform,
        digested: std::cell::RefCell::default(),
    };
    let produced = super::produce(root, instance, &worker, &struo_frontend::NoProducerActions)
        .unwrap_or_else(|failed| {
            panic!("{}", failed.message.unwrap_or_default());
        });
    let variants = produced.record["variants"].as_object().unwrap();
    assert_eq!(variants.keys().collect::<Vec<_>>(), [platform]);
    assert_eq!(variants[platform]["record"], json!({"version": "12.4"}));
    let accepted = std::fs::canonicalize(root.join("installs/compiler-12.4")).unwrap();
    assert_eq!(
        *worker.digested.borrow(),
        [accepted.clone(), accepted.join("sysroots/cross")]
    );
}

/// Point the local executor at a guard: the one `STRUO_TOOLCHAIN_GUARD`
/// already names, or one built with the cargo running the tests. False when
/// neither is available, such as when another build tool runs the tests.
fn guard_binary() -> bool {
    static BUILT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *BUILT.get_or_init(|| {
        if std::env::var_os("STRUO_TOOLCHAIN_GUARD").is_some() {
            return true;
        }
        let Some(cargo) = std::env::var_os("CARGO") else {
            return false;
        };
        let output = std::process::Command::new(cargo)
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
        assert!(output.status.success(), "building the guard failed");
        let executable = String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find_map(|message| message["executable"].as_str().map(str::to_string))
            .expect("cargo reports the guard executable");
        std::env::set_var("STRUO_TOOLCHAIN_GUARD", executable);
        true
    })
}

/// A family whose record needs a tool's output: the action prints the
/// installation's version and its own location.
const ACTIONS: &str = r#"
def _actions(selector, installation):
    return {"about": producer_action(
        ["/bin/sh", "-c", "cat \"$0/VERSION\"; printf '%s\\n' \"$0\" \"$PRODUCER_MARK\"", installation["paths"]["install"]],
        env = {"PRODUCER_MARK": "from-env"},
        normalize = True,
    )}

def _producer_with_actions(selector, installation):
    produced = _producer(selector, installation)
    produced["record"]["about"] = installation["outputs"]["about"]
    return produced
"#;

#[test]
fn producer_actions_run_guarded_and_report_roots_as_placeholders() {
    if !guard_binary() {
        eprintln!("skipped: no toolchain guard; set STRUO_TOOLCHAIN_GUARD or run under cargo");
        return;
    }
    let workspace = workspace("12.4");
    let root = workspace.path();
    let module = root.join("modules/compiler.star");
    let source = std::fs::read_to_string(&module).unwrap().replace(
        "    producer = _producer,\n",
        "    producer = _producer_with_actions,\n    actions = _actions,\n",
    );
    let (head, tail) = source.split_once("example_compiler = ").unwrap();
    std::fs::write(
        &module,
        format!("{head}{ACTIONS}\nexample_compiler = {tail}"),
    )
    .unwrap();

    let refreshed = refresh_value(root, &RefreshOptions::default()).unwrap();
    assert_eq!(outcome(&refreshed), ("committed", ""), "{refreshed}");
    let platform = struo_frontend::host_toolchain_platform().unwrap();
    let about = record(root)["variants"][platform]["record"]["about"].clone();
    assert_eq!(
        about,
        json!(format!(
            "12.4\n{}\nfrom-env\n",
            struo_core::toolchain_guard::placeholder("compiler-12", "install")
        ))
    );

    let again = refresh_value(root, &RefreshOptions::default()).unwrap();
    assert_eq!(outcome(&again), ("unchanged", ""), "{again}");

    let source = std::fs::read_to_string(&module).unwrap();
    std::fs::write(
        &module,
        source.replace("cat \\\"$0/VERSION\\\"; ", "exit 3; "),
    )
    .unwrap();
    let failed = refresh_value(root, &RefreshOptions::default()).unwrap();
    assert_eq!(
        outcome(&failed),
        ("failed", "toolchain_producer_failed"),
        "{failed}"
    );
}

/// Reports a version file other than the one on disk, as a worker whose
/// installation differs in something the evidence leaves out would.
struct Diverging;

impl struo_frontend::InstallationProbe for Diverging {
    fn platform(&self) -> Option<&str> {
        struo_frontend::host_toolchain_platform()
    }

    fn place(&self) -> String {
        "a diverging worker".into()
    }

    fn survey(
        &self,
        roots: &[struo_core::toolchain_guard::Root],
    ) -> Result<Vec<struo_core::toolchain_guard::MeasuredRoot>, String> {
        let mut measured = struo_frontend::HostProbe.survey(roots)?;
        for root in &mut measured {
            for candidate in &mut root.candidates {
                if let Some(settings) = candidate.files.get_mut("lib/SETTINGS") {
                    *settings = format!("{settings}-patched");
                }
            }
        }
        Ok(measured)
    }

    fn digest(
        &self,
        installations: &[struo_core::toolchain_guard::DigestRequest],
    ) -> Result<Vec<String>, String> {
        struo_frontend::HostProbe.digest(installations)
    }
}

#[test]
fn verification_needs_two_identities_and_agreeing_records() {
    let workspace = workspace("12.4");
    let root = workspace.path();
    let selected = super::selected_instances(root, &[]).unwrap();
    let host = |identity: &str| Source {
        probe: &struo_frontend::HostProbe,
        runner: &struo_frontend::NoProducerActions,
        identity: identity.into(),
    };

    let alone =
        super::refresh_with(root, &selected, &[host("image a"), host("image a")], true).unwrap();
    assert_eq!(
        outcome(&alone),
        ("failed", "toolchain_facts_unverifiable"),
        "{alone}"
    );
    assert!(!root.join("toolchains/compiler-12.facts.json").exists());

    let diverging = Source {
        probe: &Diverging,
        runner: &struo_frontend::NoProducerActions,
        identity: "image b".into(),
    };
    let disagree =
        super::refresh_with(root, &selected, &[host("image a"), diverging], true).unwrap();
    assert_eq!(
        outcome(&disagree),
        ("failed", "toolchain_facts_disagree"),
        "{disagree}"
    );
    let sources = disagree["instances"][0]["sources"].as_array().unwrap();
    assert_ne!(sources[0]["digest"], sources[1]["digest"]);
    assert!(!root.join("toolchains/compiler-12.facts.json").exists());

    let verified =
        super::refresh_with(root, &selected, &[host("image a"), host("image b")], true).unwrap();
    assert_eq!(outcome(&verified), ("committed", ""), "{verified}");
    let sources = verified["instances"][0]["sources"].as_array().unwrap();
    assert_eq!(
        sources
            .iter()
            .map(|s| s["identity"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["image a", "image b"]
    );
    assert_eq!(sources[0]["digest"], verified["instances"][0]["digest"]);

    // Without a second identity, checking reports that instead of
    // comparing a source with itself.
    let checked = check_with(root, &selected, &[host("image a")]).unwrap();
    assert_eq!(
        outcome(&checked),
        ("failed", "toolchain_facts_unverifiable"),
        "{checked}"
    );
}
