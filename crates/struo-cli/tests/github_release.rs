//! Tools declared with `github_release` and `http_release`: `struo lock` asks
//! once and records the file of each platform, and a build downloads exactly
//! that file. Spawns the real binary against a fake GitHub.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use sha2::Digest as _;

const SYSTEMS: [&str; 4] = [
    "linux-aarch64",
    "linux-x86_64",
    "macos-aarch64",
    "macos-x86_64",
];

/// Status, extra headers and body of one path.
type Answer = (u16, String, Vec<u8>);

/// Path and Authorization header of one request.
type Request = (String, Option<String>);

struct GitHub {
    url: String,
    answers: Arc<Mutex<BTreeMap<String, Answer>>>,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl GitHub {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let answers = Arc::new(Mutex::new(BTreeMap::<String, Answer>::new()));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (served, seen) = (answers.clone(), requests.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, served, seen) = (stream.unwrap(), served.clone(), seen.clone());
                std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut buffer = [0; 4096];
                    while !request.ends_with(b"\r\n\r\n") {
                        match stream.read(&mut buffer) {
                            Ok(count) if count > 0 => request.extend_from_slice(&buffer[..count]),
                            _ => return,
                        }
                    }
                    let request = String::from_utf8_lossy(&request);
                    let path = request.split_whitespace().nth(1).unwrap().to_owned();
                    let authorization = request.lines().find_map(|line| {
                        let (name, value) = line.split_once(": ")?;
                        name.eq_ignore_ascii_case("authorization")
                            .then(|| value.to_owned())
                    });
                    seen.lock().unwrap().push((path.clone(), authorization));
                    let (status, headers, body) = served
                        .lock()
                        .unwrap()
                        .get(&path)
                        .cloned()
                        .unwrap_or((404, String::new(), Vec::new()));
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} Fixture\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(&body);
                });
            }
        });
        Self {
            url,
            answers,
            requests,
        }
    }

    fn answer(&self, path: &str, status: u16, headers: &str, body: impl Into<Vec<u8>>) {
        self.answers
            .lock()
            .unwrap()
            .insert(path.to_owned(), (status, headers.to_owned(), body.into()));
    }

    /// Publish `tool` with one archive per system as the newest release.
    /// `storage` is where a request for an asset through the API ends up.
    fn publish(&self, tag: &str, says: &str, digests: bool, storage: &GitHub) {
        let assets = SYSTEMS.map(|system| {
            let archive = archive(tag, says);
            let name = format!("tool-{tag}-{system}.tar.gz");
            let digest = format!("sha256:{}", hex::encode(sha2::Sha256::digest(&archive)));
            self.answer(
                &format!("/repos/acme/tool/releases/assets/{name}"),
                302,
                &format!("Location: {}/{name}\r\n", storage.url),
                "",
            );
            storage.answer(&format!("/{name}"), 200, "", archive);
            json!({
                "name": name,
                "state": "uploaded",
                "digest": digests.then_some(digest),
                "url": format!("{}/repos/acme/tool/releases/assets/{name}", self.url),
                "browser_download_url": format!("{}/{name}", storage.url),
            })
        });
        let release = json!({"tag_name": tag, "assets": assets}).to_string();
        for path in [format!("tags/{tag}"), "latest".to_owned()] {
            self.answer(
                &format!("/repos/acme/tool/releases/{path}"),
                200,
                "",
                release.clone(),
            );
        }
    }

    fn take_requests(&self) -> Vec<Request> {
        std::mem::take(&mut *self.requests.lock().unwrap())
    }
}

/// `tool` below a directory named after the release, without the permission to
/// run it, as an archive made on Windows would arrive.
fn archive(tag: &str, says: &str) -> Vec<u8> {
    let script = format!("#!/bin/sh\necho {says}\n");
    let mut header = tar::Header::new_gnu();
    header.set_size(script.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut archive = tar::Builder::new(encoder);
    archive
        .append_data(
            &mut header,
            format!("tool-{tag}/bin/tool"),
            script.as_bytes(),
        )
        .unwrap();
    archive.into_inner().unwrap().finish().unwrap()
}

struct Workspace {
    root: tempfile::TempDir,
    home: tempfile::TempDir,
}

impl Workspace {
    fn new(github: &GitHub, attributes: &str) -> Self {
        let workspace = Self {
            root: tempfile::tempdir().unwrap(),
            home: tempfile::tempdir().unwrap(),
        };
        workspace.declare(github, attributes);
        workspace
    }

    fn declare(&self, github: &GitHub, attributes: &str) {
        std::fs::write(
            self.root.path().join("struo.star"),
            format!(
                r#"github_release(name = "tool", repository = "acme/tool", api_url = "{}"{attributes})

genrule(name = "said", outs = ["said.txt"], tools = ["tool"], cmd = "$(location tool) > $@")
"#,
                github.url
            ),
        )
        .unwrap();
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let home = self.home.path();
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .arg("-C")
            .arg(self.root.path())
            .args(arguments)
            .env("HOME", home)
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("GITHUB_TOKEN", "for-github-only")
            .env_remove("TUIST_TOKEN");
        command
    }

    fn succeeds(&self, arguments: &[&str]) {
        succeeded(&self.command(arguments).output().unwrap());
    }

    fn fails(&self, arguments: &[&str]) -> String {
        let output = self.command(arguments).output().unwrap();
        assert!(!output.status.success(), "{arguments:?} succeeded");
        String::from_utf8(output.stderr).unwrap()
    }

    fn lock_text(&self) -> String {
        std::fs::read_to_string(self.root.path().join("struo.lock/tools/tool.toml")).unwrap()
    }

    fn lock(&self) -> Value {
        toml::from_str(&self.lock_text()).unwrap()
    }

    fn said(&self) -> String {
        std::fs::read_to_string(self.root.path().join(".struo/out/said/said.txt")).unwrap()
    }
}

fn succeeded(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_locked_release_changes_only_when_asked() {
    let github = GitHub::new();
    github.publish("v1.0.0", "one", true, &github);
    let workspace = Workspace::new(&github, "");

    let stale = workspace.fails(&["build", "said"]);
    assert!(stale.contains("struo lock"), "{stale}");

    workspace.succeeds(&["lock"]);
    let lock = workspace.lock();
    let platforms = lock["v1.0.0"]["platforms"].as_object().unwrap();
    assert_eq!(
        platforms.keys().collect::<Vec<_>>(),
        ["linux-arm64", "linux-x86_64", "macos-arm64", "macos-x86_64"]
    );
    assert_eq!(
        platforms["linux-arm64"],
        json!({
            "asset": "tool-v1.0.0-linux-aarch64.tar.gz",
            "url": format!("{}/tool-v1.0.0-linux-aarch64.tar.gz", github.url),
            "sha256": hex::encode(sha2::Sha256::digest(archive("v1.0.0", "one"))),
            "strip_components": 1,
            "executables": ["bin/tool"],
        })
    );
    // A token for GitHub never goes to another server.
    assert!(github
        .take_requests()
        .iter()
        .all(|(_, authorization)| authorization.is_none()));

    github.publish("v2.0.0", "two", true, &github);
    let pinned = workspace.lock_text();
    workspace.succeeds(&["build", "said"]);
    workspace.succeeds(&["lock"]);
    workspace.succeeds(&["lock", "--check"]);
    assert_eq!(workspace.said(), "one\n");
    assert_eq!(workspace.lock_text(), pinned);
    assert!(github
        .take_requests()
        .iter()
        .all(|(path, _)| !path.starts_with("/repos/")));

    workspace.succeeds(&["lock", "--update", "tool"]);
    workspace.succeeds(&["build", "said"]);
    assert_eq!(workspace.said(), "two\n");

    // The declaration wins over the pin, with or without the tag's `v`.
    workspace.declare(&github, r#", version = "1.0.0""#);
    assert!(workspace.fails(&["build", "said"]).contains("struo lock"));
    workspace.succeeds(&["lock"]);
    assert_eq!(workspace.lock_text(), pinned);
    workspace.succeeds(&["build", "said"]);
    assert_eq!(workspace.said(), "one\n");
}

#[test]
fn a_replaced_release_file_is_not_accepted() {
    let github = GitHub::new();
    github.publish("v1.0.0", "one", true, &github);
    let workspace = Workspace::new(&github, "");
    workspace.succeeds(&["lock"]);
    let pinned = workspace.lock_text();

    github.publish("v1.0.0", "tampered", true, &github);
    let refused = workspace.fails(&["lock", "--update", "tool"]);
    assert!(
        refused.contains("no longer has the pinned checksum"),
        "{refused}"
    );
    assert_eq!(workspace.lock_text(), pinned);
    workspace.fails(&["build", "said"]);
}

#[test]
fn a_private_release_needs_its_token_and_keeps_it_from_the_file_store() {
    let (github, storage) = (GitHub::new(), GitHub::new());
    // Releases from before GitHub published digests have none.
    github.publish("v1.0.0", "private", false, &storage);
    let workspace = Workspace::new(&github, r#", token_env = "ACME_TOKEN""#);

    let missing = workspace.fails(&["lock"]);
    assert!(missing.contains("ACME_TOKEN"), "{missing}");

    let locked = workspace
        .command(&["lock"])
        .env("ACME_TOKEN", "s3cret")
        .output()
        .unwrap();
    succeeded(&locked);
    let lock = workspace.lock();
    let pin = &lock["v1.0.0"]["platforms"]["macos-arm64"];
    assert_eq!(
        pin["sha256"],
        hex::encode(sha2::Sha256::digest(archive("v1.0.0", "private")))
    );
    assert_eq!(
        pin["url"],
        format!(
            "{}/repos/acme/tool/releases/assets/tool-v1.0.0-macos-aarch64.tar.gz",
            github.url
        )
    );
    assert!(!workspace.lock_text().contains("s3cret"));

    let built = workspace
        .command(&["build", "said"])
        .env("ACME_TOKEN", "s3cret")
        .output()
        .unwrap();
    succeeded(&built);
    assert_eq!(workspace.said(), "private\n");
    let requests = github.take_requests();
    assert!(!requests.is_empty());
    for (path, authorization) in requests {
        assert_eq!(authorization.as_deref(), Some("Bearer s3cret"), "{path}");
    }
    let stored = storage.take_requests();
    assert!(!stored.is_empty());
    assert!(stored
        .iter()
        .all(|(_, authorization)| authorization.is_none()));

    // Without the token a build still works from the cache.
    std::fs::remove_dir_all(workspace.root.path().join(".struo")).unwrap();
    workspace.succeeds(&["build", "said"]);
}

#[test]
fn an_exhausted_request_limit_says_so() {
    let github = GitHub::new();
    let workspace = Workspace::new(&github, "");
    let latest = "/repos/acme/tool/releases/latest";
    github.answer(latest, 403, "X-RateLimit-Remaining: 0\r\n", "{}");
    let limited = workspace.fails(&["lock"]);
    assert!(limited.contains("request limit is used up"), "{limited}");
    assert!(limited.contains("acme/tool"), "{limited}");

    // The next attempt asks again instead of repeating the answer.
    github.publish("v1.0.0", "one", true, &github);
    workspace.succeeds(&["lock"]);

    github.answer(latest, 403, "", "{}");
    let denied = workspace.fails(&["lock", "--update", "tool"]);
    assert!(!denied.contains("request limit"), "{denied}");
}

#[test]
fn download_links_are_pinned_per_platform() {
    let site = GitHub::new();
    let publish = |version: &str, says: &str| {
        for path in ["mac", "linux/amd64", "linux/arm64"] {
            site.answer(
                &format!("/{version}/{path}/get?file=tool.tar.gz"),
                200,
                "",
                archive(version, says),
            );
        }
        site.answer(&format!("/{version}/tool.exe"), 200, "", "MZ");
    };
    let workspace = Workspace::new(&site, "");
    let declare = |version: &str| {
        let url = &site.url;
        std::fs::write(
            workspace.root.path().join("struo.star"),
            format!(
                r#"http_release(
    name = "tool",
    version = "{version}",
    urls = {{
        "linux-arm64": "{url}/{{version}}/linux/arm64/get?file=tool.tar.gz",
        "linux-x86_64": "{url}/{{version}}/linux/amd64/get?file=tool.tar.gz",
        "macos-arm64": "{url}/{{version}}/mac/get?file=tool.tar.gz",
        "macos-x86_64": "{url}/{{version}}/mac/get?file=tool.tar.gz",
        "windows-x86_64": "{url}/{{version}}/tool.exe",
    }},
)

genrule(name = "said", outs = ["said.txt"], tools = ["tool"], cmd = "$(location tool) > $@")
"#
            ),
        )
        .unwrap();
    };
    publish("1.0.0", "one");
    declare("1.0.0");
    assert!(workspace.fails(&["build", "said"]).contains("struo lock"));

    workspace.succeeds(&["lock"]);
    let platforms = &workspace.lock()["1.0.0"]["platforms"];
    assert_eq!(platforms.as_object().unwrap().len(), 5);
    assert_eq!(
        platforms["macos-arm64"],
        json!({
            "asset": "tool.tar.gz",
            "url": format!("{}/1.0.0/mac/get?file=tool.tar.gz", site.url),
            "sha256": hex::encode(sha2::Sha256::digest(archive("1.0.0", "one"))),
            "strip_components": 1,
            "executables": ["bin/tool"],
        })
    );
    assert_eq!(
        platforms["windows-x86_64"]["executables"],
        json!(["tool.exe"])
    );
    workspace.succeeds(&["build", "said"]);
    assert_eq!(workspace.said(), "one\n");
    assert!(site
        .take_requests()
        .iter()
        .all(|(_, authorization)| authorization.is_none()));

    workspace.succeeds(&["lock"]);
    workspace.succeeds(&["lock", "--check"]);
    assert_eq!(site.take_requests(), []);

    // A new version needs new pins.
    publish("2.0.0", "two");
    declare("2.0.0");
    assert!(workspace.fails(&["build", "said"]).contains("struo lock"));
    workspace.succeeds(&["lock"]);
    workspace.succeeds(&["build", "said"]);
    assert_eq!(workspace.said(), "two\n");

    // The same version with another file does not.
    let pinned = workspace.lock_text();
    publish("2.0.0", "tampered");
    let refused = workspace.fails(&["lock", "--update", "tool"]);
    assert!(
        refused.contains("no longer has the pinned checksum"),
        "{refused}"
    );
    assert_eq!(workspace.lock_text(), pinned);

    declare("3.0.0");
    let missing = workspace.fails(&["lock"]);
    assert!(
        missing.contains("404") && missing.contains("/3.0.0/"),
        "{missing}"
    );
}

#[test]
fn a_download_that_differs_from_its_published_checksum_is_not_pinned() {
    let site = GitHub::new();
    let file = archive("1.0.0", "one");
    site.answer("/1.0.0/tool.tar.gz", 200, "", file.clone());
    let workspace = Workspace::new(&site, "");
    let declare = |checksums: &str| {
        let url = &site.url;
        std::fs::write(
            workspace.root.path().join("struo.star"),
            format!(
                r#"http_release(name = "tool", version = "1.0.0", urls = {{"*": "{url}/{{version}}/tool.tar.gz"}}{checksums})

genrule(name = "said", outs = ["said.txt"], tools = ["tool"], cmd = "$(location tool) > $@")
"#
            ),
        )
        .unwrap();
    };
    declare("");
    workspace.succeeds(&["lock"]);

    // Asking for the comparison later makes existing pins out of date.
    declare(r#", checksums = "{url}.sha512""#);
    assert!(workspace.fails(&["build", "said"]).contains("struo lock"));
    let absent = workspace.fails(&["lock"]);
    assert!(absent.contains("tool.tar.gz.sha512"), "{absent}");

    let pinned = workspace.lock_text();
    let sums = "/1.0.0/tool.tar.gz.sha512";
    let other = "0".repeat(128);
    site.answer(sums, 200, "", other.clone());
    let refused = workspace.fails(&["lock"]);
    assert!(
        refused.contains("does not match its expected checksum") && refused.contains(&other),
        "{refused}"
    );
    assert_eq!(workspace.lock_text(), pinned);

    let published = hex::encode(sha2::Sha512::digest(&file));
    site.answer(sums, 200, "", format!("{published}  tool.tar.gz\n"));
    workspace.succeeds(&["lock"]);
    let pin = &workspace.lock()["1.0.0"]["platforms"]["linux-arm64"];
    assert_eq!(pin["sha256"], hex::encode(sha2::Sha256::digest(&file)));
    assert_eq!(pin["checksums"], format!("{}{sums}", site.url));
    workspace.succeeds(&["lock", "--check"]);
    workspace.succeeds(&["build", "said"]);
    assert_eq!(workspace.said(), "one\n");
}
