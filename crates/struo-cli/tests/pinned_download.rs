//! A locked package fetched with `download` is its own graph target: a
//! consumer starts once that fetch is done, and the fetch's cache key is the
//! pin, so moving or dropping a mirror keeps the cache hit. Spawns the real
//! binary against an isolated cache with a `file://` mirror.
#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};

use sha2::Digest as _;

#[allow(dead_code)]
#[path = "support/tuist_execution.rs"]
mod remote_cache;

const MODULE: &str = r#"
def _package_impl(ctx):
    out = declare_output("pkg")
    download(
        urls = ctx["attr"]["urls"],
        destination = out,
        integrity = {"sha256": ctx["attr"]["sha256"]},
        extract = "tar.gz",
        strip_components = 1,
    )
    return {"package_root": out}

def _consumer_impl(ctx):
    root = ctx["deps_by_role"]["packages"][0]["package_root"]
    out = declare_output("app")
    run_action(
        argv = ["/bin/sh", "-c", "cat \"$1\" \"$3\" > \"$2\"; printf consume >> runs.log", "sh", root + "/lib.txt", out, "marker.txt"],
        inputs = [root + "/lib.txt", "marker.txt"],
        outputs = [out],
    )
    return {}

package = target_kind(
    attrs = [
        attr("urls", "list<string>", required = True),
        attr("sha256", "string", required = True),
    ],
    providers = ["package"],
    verbs = [verb("build", ["default"])],
    impl = _package_impl,
)

consumer = target_kind(
    deps = [dep("packages", ["package"])],
    verbs = [verb("build", ["default"])],
    impl = _consumer_impl,
)
"#;

struct Workspace {
    root: tempfile::TempDir,
    home: tempfile::TempDir,
    mirror: tempfile::TempDir,
}

impl Workspace {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("modules")).unwrap();
        std::fs::write(root.path().join("modules/kinds.star"), MODULE).unwrap();
        std::fs::write(root.path().join("marker.txt"), "").unwrap();
        Self {
            root,
            home: tempfile::tempdir().unwrap(),
            mirror: tempfile::tempdir().unwrap(),
        }
    }

    /// Pack `lib.txt` under a `demo-1.0.0/` top directory, as registries do,
    /// and return the archive's path and sha256.
    fn publish(&self, contents: &str) -> (String, String) {
        let staging = self.mirror.path().join("staging/demo-1.0.0");
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("lib.txt"), contents).unwrap();
        let archive = self.mirror.path().join("demo-1.0.0.tgz");
        let status = Command::new("tar")
            .arg("czf")
            .arg(&archive)
            .arg("-C")
            .arg(self.mirror.path().join("staging"))
            .arg("demo-1.0.0")
            .status()
            .unwrap();
        assert!(status.success());
        let digest = sha2::Sha256::digest(std::fs::read(&archive).unwrap());
        let sha256 = hex::encode(digest);
        (archive.display().to_string(), sha256)
    }

    fn configure(&self, urls: &[String], sha256: &str) {
        let urls = urls
            .iter()
            .map(|url| format!("{url:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        std::fs::write(
            self.root.path().join("struo.star"),
            format!(
                r#"load("modules/kinds.star", "consumer", "package")

modules(paths = ["modules/*.star"])

consumer(name = "app", dependencies = {{"packages": ["./demo"]}})

package(name = "demo", urls = [{urls}], sha256 = "{sha256}")
"#
            ),
        )
        .unwrap();
    }

    fn command(&self) -> Command {
        let home = self.home.path();
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .arg("-C")
            .arg(self.root.path())
            .args(["--format", "json", "build", "app"])
            .env("HOME", home)
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env_remove("TUIST_TOKEN");
        command
    }

    fn build(&self) -> Output {
        self.command().output().unwrap()
    }

    fn build_remote(&self, endpoint: &str) -> Output {
        self.command()
            .env_remove("STRUO_CACHE_PROVIDER")
            .env("TUIST_TOKEN", "test-token")
            .env("TUIST_CACHE_ENDPOINT", endpoint)
            .output()
            .unwrap()
    }

    fn build_succeeds(&self) {
        let output = self.build();
        assert!(
            output.status.success(),
            "build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn app(&self) -> String {
        std::fs::read_to_string(self.root.path().join(".struo/out/app/app")).unwrap()
    }

    fn runs(&self) -> String {
        std::fs::read_to_string(self.root.path().join("runs.log")).unwrap_or_default()
    }

    fn path(&self) -> &Path {
        self.root.path()
    }
}

#[test]
fn a_pinned_download_feeds_its_consumer_and_hits_the_cache_whatever_the_mirrors() {
    let workspace = Workspace::new();
    let (archive, sha256) = workspace.publish("locked contents");
    workspace.configure(
        &[
            "file:///nonexistent/struo-mirror/demo-1.0.0.tgz".to_string(),
            format!("file://{archive}"),
        ],
        &sha256,
    );
    workspace.build_succeeds();
    assert_eq!(workspace.app(), "locked contents");
    assert_eq!(workspace.runs(), "consume");

    // The mirror is gone and the declared list differs: the pin alone keys
    // the fetch, so the rebuild restores from the cache without fetching.
    std::fs::remove_file(&archive).unwrap();
    std::fs::remove_dir_all(workspace.path().join(".struo/out")).unwrap();
    workspace.configure(
        &["https://mirror.invalid/demo-1.0.0.tgz".to_string()],
        &sha256,
    );
    workspace.build_succeeds();
    assert_eq!(workspace.app(), "locked contents");
    assert_eq!(workspace.runs(), "consume", "nothing ran again");
}

#[test]
fn bytes_that_do_not_match_the_pin_fail_the_build() {
    let workspace = Workspace::new();
    let (archive, _) = workspace.publish("tampered");
    workspace.configure(&[format!("file://{archive}")], &"ab".repeat(32));
    let output = workspace.build();
    assert!(
        !output.status.success(),
        "a mismatching archive was accepted"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("checksum"), "{stderr}");
    assert!(!workspace.path().join(".struo/out/app/app").exists());
    assert!(workspace.runs().is_empty());
}

#[test]
fn nested_archives_are_independent_content_keyed_graph_actions() {
    let workspace = Workspace::new();
    let module = MODULE.replace(
        "extract = \"tar.gz\",\n        strip_components = 1,",
        "extract = \"tar\",",
    ).replace(
        "return {\"package_root\": out}",
        "sources = declare_output(\"sources\")\n    extract_archive(source = out + \"/contents.tar.gz\", destination = sources, format = \"tar.gz\", strip_components = 1)\n    return {\"package_root\": sources}",
    );
    std::fs::write(workspace.path().join("modules/kinds.star"), module).unwrap();
    for contents in ["first locked source", "changed locked source"] {
        let (inner, _) = workspace.publish(contents);
        std::fs::copy(inner, workspace.mirror.path().join("contents.tar.gz")).unwrap();
        let outer = workspace.mirror.path().join("outer.tar");
        assert!(Command::new("tar")
            .arg("cf")
            .arg(&outer)
            .arg("-C")
            .arg(workspace.mirror.path())
            .arg("contents.tar.gz")
            .status()
            .unwrap()
            .success());
        let pin = hex::encode(sha2::Sha256::digest(std::fs::read(&outer).unwrap()));
        workspace.configure(&[format!("file://{}", outer.display())], &pin);
        workspace.build_succeeds();
        assert_eq!(workspace.app(), contents);
        std::fs::remove_file(outer).unwrap();
        std::fs::remove_dir_all(workspace.path().join(".struo/out")).unwrap();
        workspace.build_succeeds();
        assert_eq!(workspace.app(), contents);
    }
    assert_eq!(workspace.runs(), "consumeconsume");
}

#[test]
fn rejected_extraction_does_not_replace_its_source_with_an_output_parent() {
    let workspace = Workspace::new();
    let module = MODULE.replace("extract = \"tar.gz\",\n        strip_components = 1,", "")
        .replace("return {\"package_root\": out}", "extract_archive(source = out, destination = out + \"/expanded\", format = \"tar.gz\")\n    return {\"package_root\": out}");
    std::fs::write(workspace.path().join("modules/kinds.star"), module).unwrap();
    let (archive, pin) = workspace.publish("preserve source");
    let bytes = std::fs::read(&archive).unwrap();
    workspace.configure(&[format!("file://{archive}")], &pin);
    assert!(!workspace.build().status.success());
    assert_eq!(
        std::fs::read(workspace.path().join(".struo/out/demo/pkg")).unwrap(),
        bytes
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pinned_archives_and_extracted_sources_restore_from_remote_cache_without_the_origin() {
    let server = remote_cache::start().await;
    let first = Workspace::new();
    let (archive, sha256) = first.publish("locked source");
    first.configure(&[format!("file://{archive}")], &sha256);
    let use_extraction = |workspace: &Workspace| {
        let module = MODULE.replace("extract = \"tar.gz\",\n        strip_components = 1,", "")
            .replace("return {\"package_root\": out}", "sources = declare_output(\"sources\")\n    extract_archive(source = out, destination = sources, format = \"tar.gz\", strip_components = 1)\n    return {\"package_root\": sources}");
        std::fs::write(workspace.path().join("modules/kinds.star"), module).unwrap();
    };
    let use_remote = |workspace: &Workspace| {
        use std::io::Write as _;
        use_extraction(workspace);
        let mut manifest = std::fs::OpenOptions::new()
            .append(true)
            .open(workspace.path().join("struo.star"))
            .unwrap();
        write!(
            manifest,
            r"
use_infrastructure(cache = {{'provider': 'tuist'}})
infrastructure(name = 'tuist', kind = 'tuist', url = {:?}, account = 'test', project = 'download')
",
            server.url
        )
        .unwrap();
    };
    use_remote(&first);
    let output = tokio::task::block_in_place(|| first.build_remote(&server.grpc));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(first.app(), "locked source");
    let reads_before = server.service.state.lock().await.batch_reads.len();

    std::fs::remove_file(&archive).unwrap();
    drop(first);
    let second = Workspace::new();
    second.configure(&[format!("file://{archive}")], &sha256);
    use_remote(&second);
    std::fs::write(second.path().join("marker.txt"), "; consumed in checkout B").unwrap();
    let output = tokio::task::block_in_place(|| second.build_remote(&server.grpc));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(second.app(), "locked source; consumed in checkout B");
    assert_eq!(second.runs(), "consume");
    assert!(server.service.state.lock().await.batch_reads.len() > reads_before);

    let control = Workspace::new();
    control.configure(&[format!("file://{archive}")], &sha256);
    use_extraction(&control);
    assert!(
        !control.build().status.success(),
        "missing source succeeded without the remote cache"
    );
}

#[test]
fn cached_extraction_checks_current_path_aliases_before_restoring() {
    let workspace = Workspace::new();
    let package_impl = MODULE.split("def _consumer_impl").next().unwrap();
    let module = MODULE.replacen(package_impl, r#"
def _package_impl(ctx):
    extract_archive(source = "src/expanded/archive.tgz", destination = "out/expanded", format = "tar.gz", strip_components = 1)
    return {"package_root": "out/expanded"}

"#, 1);
    std::fs::write(workspace.path().join("modules/kinds.star"), module).unwrap();
    let (archive, pin) = workspace.publish("preserve aliased source");
    let bytes = std::fs::read(&archive).unwrap();
    std::fs::create_dir_all(workspace.path().join("src/expanded")).unwrap();
    std::fs::write(workspace.path().join("src/expanded/archive.tgz"), &bytes).unwrap();
    workspace.configure(&[], &pin);
    workspace.build_succeeds();
    assert_eq!(workspace.app(), "preserve aliased source");
    std::fs::remove_dir_all(workspace.path().join("out")).unwrap();
    std::os::unix::fs::symlink("src", workspace.path().join("out")).unwrap();
    let output = workspace.build();
    assert!(
        !output.status.success(),
        "cache restore accepted an overlapping alias"
    );
    assert_eq!(
        std::fs::read(workspace.path().join("src/expanded/archive.tgz")).unwrap(),
        bytes
    );
}
