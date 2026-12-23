#![cfg(unix)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::process::Output;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::process::Command;
use tokio::sync::Notify;

const CONSUMER: &str = r#"
def _consume(ctx):
    dep = ctx["deps"][0]
    jars = [dep["compile_jar"]] if dep.get("compile_jar") else dep["transitive_compile_jars"]
    out = declare_output("result")
    run_action(
        argv = ["/bin/cp", jars[0], out],
        inputs = jars,
        outputs = [out],
        cacheable = False,
    )
    return {}

consume = target_kind(
    deps = [dep("deps", ["java_library"])],
    providers = ["gradle_fixture_consumer"],
    verbs = [verb("build", ["default"]), verb("test", ["default"])],
    impl = _consume,
)

def _aggregate(ctx):
    return {}

aggregate = target_kind(
    deps = [dep("deps", ["gradle_fixture_consumer"])],
    verbs = [verb("build", ["default"])],
    impl = _aggregate,
)

unrelated = target_kind(
    verbs = [verb("test", ["default"])],
    impl = _aggregate,
)
"#;

#[derive(Default)]
struct ServerState {
    files: BTreeMap<String, Vec<u8>>,
    requests: Vec<(String, String)>,
    offline: bool,
    slow_released: bool,
}

struct Server {
    url: String,
    state: Arc<Mutex<ServerState>>,
    slow_started: Arc<Notify>,
    release: Arc<Notify>,
    task: tokio::task::JoinHandle<()>,
}

impl Server {
    async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(ServerState::default()));
        let slow_started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let shared = state.clone();
        let started = slow_started.clone();
        let gate = release.clone();
        let task = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let shared = shared.clone();
                let started = started.clone();
                let gate = gate.clone();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let header_end = loop {
                        let mut buffer = [0; 8192];
                        let count = socket.read(&mut buffer).await.unwrap();
                        if count == 0 {
                            return;
                        }
                        request.extend_from_slice(&buffer[..count]);
                        if let Some(end) = request.windows(4).position(|s| s == b"\r\n\r\n") {
                            break end + 4;
                        }
                    };
                    let header = String::from_utf8_lossy(&request[..header_end]);
                    let mut words = header.split_whitespace();
                    let method = words.next().unwrap().to_string();
                    let path = words.next().unwrap().to_string();
                    let size = header
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|s| s.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    while request.len() < header_end + size {
                        let mut buffer = [0; 8192];
                        let count = socket.read(&mut buffer).await.unwrap();
                        assert_ne!(count, 0);
                        request.extend_from_slice(&buffer[..count]);
                    }
                    shared
                        .lock()
                        .unwrap()
                        .requests
                        .push((method.clone(), path.clone()));
                    if path.starts_with("/repo/slow/") && !shared.lock().unwrap().slow_released {
                        started.notify_one();
                        gate.notified().await;
                    }
                    let (status, bytes) = {
                        let mut state = shared.lock().unwrap();
                        if path.starts_with("/repo/") && state.offline {
                            (503, Vec::new())
                        } else if method == "PUT" && path.starts_with("/cache/") {
                            state.files.insert(
                                path.clone(),
                                request[header_end..header_end + size].to_vec(),
                            );
                            (200, Vec::new())
                        } else if let Some(bytes) = state.files.get(&path) {
                            (200, bytes.clone())
                        } else {
                            (404, Vec::new())
                        }
                    };
                    let header = format!(
                        "HTTP/1.1 {status} Response\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bytes.len()
                    );
                    socket.write_all(header.as_bytes()).await.unwrap();
                    if method != "HEAD" {
                        socket.write_all(&bytes).await.unwrap();
                    }
                });
            }
        });
        Self {
            url,
            state,
            slow_started,
            release,
            task,
        }
    }

    fn publish(&self, group: &str, bytes: &[u8]) -> String {
        self.state
            .lock()
            .unwrap()
            .files
            .insert(format!("/repo/{group}/lib/1/lib-1.jar"), bytes.to_vec());
        hex::encode(Sha256::digest(bytes))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.release.notify_waiters();
        self.task.abort();
    }
}

struct Workspace {
    root: tempfile::TempDir,
    home: tempfile::TempDir,
    memory_limit: &'static str,
}

impl Workspace {
    fn new(server: &Server, fast: &str, slow: Option<&str>, remote: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut lock = "fast:lib:1=compileClasspath\n".to_string();
        let mut components = format!(
            "<component group=\"fast\" name=\"lib\" version=\"1\"><artifact name=\"lib-1.jar\"><sha256 value=\"{fast}\"/></artifact></component>"
        );
        if let Some(slow) = slow {
            lock += "slow:lib:1=otherClasspath\n";
            write!(components,
                "<component group=\"slow\" name=\"lib\" version=\"1\"><artifact name=\"lib-1.jar\"><sha256 value=\"{slow}\"/></artifact></component>"
            ).unwrap();
        }
        std::fs::write(root.path().join("gradle.lockfile"), lock).unwrap();
        std::fs::create_dir(root.path().join("gradle")).unwrap();
        std::fs::write(root.path().join("gradle/verification-metadata.xml"), format!("<verification-metadata><components>{components}</components></verification-metadata>")).unwrap();
        std::fs::write(root.path().join("consumer.star"), CONSUMER).unwrap();
        let mut manifest = format!(
            r#"load("consumer.star", "consume")

modules(paths = ["consumer.star"])

gradle_dependencies(
    name = "deps",
    srcs = ["gradle.lockfile", "gradle/verification-metadata.xml"],
    repositories = ["{}/repo"],
)

consume(name = "app", deps = ["./deps.configuration.compileClasspath"])
"#,
            server.url
        );
        if slow.is_some() {
            manifest += "\nload('consumer.star', 'consume')\nconsume(name = 'other', deps = ['./deps.configuration.otherClasspath'])\n";
            manifest += "\nload('consumer.star', 'aggregate')\naggregate(name = 'all', deps = ['./app', './other'])\n";
            let fast_id = hex::encode(Sha256::digest(b"fast:lib:1"));
            write!(manifest,
                "\nload('consumer.star', 'consume', 'unrelated')\nconsume(name = 'direct', deps = ['./deps.module-{fast_id}'])\nunrelated(name = 'unrelated')\n"
            ).unwrap();
        }
        if remote {
            write!(manifest,
                "\ninfrastructure(name = 'shared', kind = 'http_cache', url = '{}/cache')\nuse_infrastructure(cache = {{'provider': 'shared'}})\n",
                server.url
            ).unwrap();
        }
        std::fs::write(root.path().join("struo.star"), manifest).unwrap();
        Self {
            root,
            home: tempfile::tempdir().unwrap(),
            memory_limit: "2GiB",
        }
    }

    fn enable_selection(&self, slow: bool) {
        for group in if slow {
            vec!["fast", "slow"]
        } else {
            vec!["fast"]
        } {
            let source = format!(
                r#"{{"formatVersion":"1.1","component":{{"group":"{group}","module":"lib","version":"1"}},"variants":[{{"name":"runtimeElements","attributes":{{"org.gradle.usage":"java-runtime"}},"files":[{{"name":"lib-1.jar","url":"lib-1.jar"}}]}}]}}"#
            );
            let verification_path = self.root.path().join("gradle/verification-metadata.xml");
            let verification = std::fs::read_to_string(&verification_path).unwrap().replace(
                &format!("<component group=\"{group}\" name=\"lib\" version=\"1\">"),
                &format!("<component group=\"{group}\" name=\"lib\" version=\"1\"><artifact name=\"lib-1.module\"><sha256 value=\"{}\"/></artifact>", hex::encode(Sha256::digest(source.as_bytes()))),
            );
            std::fs::write(verification_path, verification).unwrap();
            std::fs::write(self.root.path().join(format!("{group}.module")), source).unwrap();
        }
        let path = self.root.path().join("struo.star");
        let manifest = std::fs::read_to_string(&path).unwrap();
        let mut attrs = String::from(
            "    lock_mode = \"update\",\n    requirements = {\"compileClasspath\": [\"fast:lib:1\"]",
        );
        if slow {
            attrs += ", \"otherClasspath\": [\"slow:lib:1\"]";
        }
        attrs += "},\n    module_metadata = {\"fast:lib:1\": \"fast.module\"";
        if slow {
            attrs += ", \"slow:lib:1\": \"slow.module\"";
        }
        attrs += "},\n    configuration_attributes = {\"compileClasspath\": {\"org.gradle.usage\": \"java-runtime\"}";
        if slow {
            attrs += ", \"otherClasspath\": {\"org.gradle.usage\": \"java-runtime\"}";
        }
        attrs += "},\n    repositories = [";
        let manifest = manifest
            .replace(
                "srcs = [\"gradle.lockfile\", \"gradle/verification-metadata.xml\"]",
                "srcs = [\"gradle.lockfile\", \"gradle/verification-metadata.xml\", \"*.module\"]",
            )
            .replace("    repositories = [", &attrs);
        let manifest = manifest.replace(
            &hex::encode(Sha256::digest(b"fast:lib:1")),
            &hex::encode(Sha256::digest(
                serde_json::json!(["fast:lib:1", ["runtimeElements"], "lib-1.jar"])
                    .to_string()
                    .as_bytes(),
            )),
        );
        std::fs::write(path, manifest).unwrap();
    }

    fn enable_acquisition(&self, server: &Server, slow: bool) {
        self.enable_selection(slow);
        for group in if slow {
            vec!["fast", "slow"]
        } else {
            vec!["fast"]
        } {
            let path = self.root.path().join(format!("{group}.module"));
            let module = std::fs::read(&path).unwrap();
            let pom = format!(
                "<project><!-- do-not-remove: published-with-gradle-metadata --><modelVersion>4.0.0</modelVersion><groupId>{group}</groupId><artifactId>lib</artifactId><version>1</version></project>"
            );
            let verification_path = self.root.path().join("gradle/verification-metadata.xml");
            let verification = std::fs::read_to_string(&verification_path).unwrap().replace(
                &format!("<component group=\"{group}\" name=\"lib\" version=\"1\">"),
                &format!("<component group=\"{group}\" name=\"lib\" version=\"1\"><artifact name=\"lib-1.pom\"><sha256 value=\"{}\"/></artifact>", hex::encode(Sha256::digest(pom.as_bytes()))),
            );
            std::fs::write(verification_path, verification).unwrap();
            let mut state = server.state.lock().unwrap();
            state
                .files
                .insert(format!("/repo/{group}/lib/1/lib-1.module"), module);
            state
                .files
                .insert(format!("/repo/{group}/lib/1/lib-1.pom"), pom.into_bytes());
            std::fs::remove_file(path).unwrap();
        }
        let path = self.root.path().join("struo.star");
        let manifest = std::fs::read_to_string(&path).unwrap().lines()
            .filter(|line| !line.starts_with("    module_metadata ="))
            .collect::<Vec<_>>().join("\n")
            .replace(", \"*.module\"", "")
            .replace("./deps.module-", "./deps.configuration.compileClasspath.module-")
            .replace("    repositories = [", "    metadata_mode = \"repository\",\n    metadata_refresh = \"fixture-v1\",\n    repositories = [");
        std::fs::write(path, manifest).unwrap();
        std::fs::write(
            self.root.path().join("gradlew"),
            "native selection must not run",
        )
        .unwrap();
        std::fs::write(
            self.root.path().join("build.gradle"),
            "throw new GradleException('native selection must not run')",
        )
        .unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .arg("-C")
            .arg(self.root.path())
            .args([
                "--format",
                "json",
                "--memory-limit",
                self.memory_limit,
                "--cpu-limit",
                "4",
            ])
            .args(args)
            .env("HOME", self.home.path())
            .env("XDG_CACHE_HOME", self.home.path().join("cache"))
            .env("XDG_CONFIG_HOME", self.home.path().join("config"))
            .env("XDG_DATA_HOME", self.home.path().join("data"))
            .env("XDG_STATE_HOME", self.home.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env_remove("STRUO_CACHE_PROVIDER")
            .env_remove("TUIST_TOKEN");
        command
    }
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
#[ignore = "requires Gradle 8.14.3, Java 17 and enforced read-only-workspace support"]
async fn automatic_gradle_java_compilation_matches_native_and_ignores_runtime_dependencies() {
    use std::io::Read;
    let server = Server::new().await;
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let java = std::env::var("JAVA_HOME").unwrap();
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap();
    let gradle_home = std::path::Path::new(&gradle)
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let tools = format!("{}/bin:{java}/bin:/usr/bin:/bin", gradle_home.display());
    std::fs::create_dir_all(root.path().join("src/main/java")).unwrap();
    std::fs::write(
        root.path().join("settings.gradle"),
        "rootProject.name = 'automatic'\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("build.gradle"),
        "plugins { id 'java-library' }\ntasks.named('compileJava') { options.release = 11 }\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("src/main/java/Main.java"),
        "public class Main { public static int answer() { return 42; } }\n",
    )
    .unwrap();
    let command = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
        command
            .current_dir(root.path())
            .args(["--format", "json", "--memory-limit", "3GiB"])
            .args(args)
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("XDG_DATA_HOME", home.path().join("data"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("JAVA_HOME", &java)
            .env("GRADLE_HOME", gradle_home)
            .env("PATH", &tools);
        command
    };
    success(&command(&["build", "compileJava"]).output().await.unwrap());
    let archive = root.path().join(".struo/out/compileJava/classes.jar");
    let classes = || {
        let mut jar = zip::ZipArchive::new(std::fs::File::open(&archive).unwrap()).unwrap();
        let mut bytes = Vec::new();
        jar.by_name("Main.class")
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        bytes
    };
    let first = classes();
    assert_eq!(&first[6..8], &[0, 55], "--release 11 must be preserved");
    let native = || {
        let mut command = Command::new(&gradle);
        command
            .current_dir(root.path())
            .args(["--no-daemon", "--console=plain", "--quiet", "compileJava"])
            .env("GRADLE_USER_HOME", home.path().join("native"))
            .env("JAVA_HOME", &java);
        command
    };
    assert_automatic_java_lock_modes(&root, &native, &command).await;
    let (jar_bytes, build) = publish_automatic_java_dependency(&root, &java, &server).await;
    let selected = assert_automatic_java_dependency_selection(
        &root, &server, &native, &command, &first, &classes,
    )
    .await;
    assert_automatic_java_offline_replay(
        &root, &server, &command, &classes, &archive, &build, &selected,
    )
    .await;
    assert_automatic_java_starters(&command).await;
    assert_native_java_does_not_extract_aars(&server, root.path(), &jar_bytes, &native, || {
        command(&["build", "compileJava"])
    })
    .await;
    assert_native_java_rejects_non_utf8_sources(root.path(), &native, || {
        command(&["build", "compileJava"])
    })
    .await;
    assert_native_java_build_package_compiles(root.path(), &native, || {
        command(&["build", "compileJava"])
    })
    .await;
    assert_native_java_literal_source_compiles(root.path(), &native, || {
        command(&["build", "compileJava"])
    })
    .await;
}

async fn assert_automatic_java_lock_modes(
    root: &tempfile::TempDir,
    native: &impl Fn() -> Command,
    command: &impl Fn(&[&str]) -> Command,
) {
    std::fs::write(root.path().join("gradle.lockfile"), "stale lock state\n").unwrap();
    success(&native().output().await.unwrap());
    success(&command(&["build", "compileJava"]).output().await.unwrap());
    std::fs::write(
        root.path().join("gradle.lockfile"),
        "empty=annotationProcessor,runtimeClasspath\n",
    )
    .unwrap();
    let unlocked_build = "plugins { id 'java-library' }\ndependencyLocking { lockAllConfigurations() }\ntasks.named('compileJava') { options.release = 11 }\n";
    std::fs::write(root.path().join("build.gradle"), unlocked_build).unwrap();
    success(&native().output().await.unwrap());
    success(&command(&["build", "compileJava"]).output().await.unwrap());
    std::fs::write(
        root.path().join("build.gradle"),
        unlocked_build.replace(
            "lockAllConfigurations()",
            "lockAllConfigurations(); lockMode = LockMode.STRICT",
        ),
    )
    .unwrap();
    assert!(!native().output().await.unwrap().status.success());
    let strict = command(&["build", "compileJava"]).output().await.unwrap();
    assert!(!strict.status.success());
    assert!(
        String::from_utf8_lossy(&strict.stderr).contains("gradle_configuration_unlocked"),
        "{}",
        String::from_utf8_lossy(&strict.stderr)
    );
    std::fs::write(
        root.path().join("gradle.lockfile"),
        "empty=annotationProcessor,compileClasspath\n",
    )
    .unwrap();
    success(&native().output().await.unwrap());
    success(&command(&["build", "compileJava"]).output().await.unwrap());
    std::fs::remove_file(root.path().join("gradle.lockfile")).unwrap();
}

async fn publish_automatic_java_dependency(
    root: &tempfile::TempDir,
    java: &str,
    server: &Server,
) -> (Vec<u8>, String) {
    let pom = "<project><modelVersion>4.0.0</modelVersion><groupId>fast</groupId><artifactId>lib</artifactId><version>1</version></project>";
    let dep_source = root.path().join("Api.java");
    std::fs::write(
        &dep_source,
        "package dep; public class Api { public static int value() { return 41; } }\n",
    )
    .unwrap();
    let dep_classes = root.path().join("dependency-classes");
    std::fs::create_dir(&dep_classes).unwrap();
    success(
        &Command::new(format!("{java}/bin/javac"))
            .arg("-d")
            .arg(&dep_classes)
            .arg(&dep_source)
            .output()
            .await
            .unwrap(),
    );
    let dep_jar = root.path().join("lib-1.jar");
    success(
        &Command::new(format!("{java}/bin/jar"))
            .arg("--create")
            .arg("--file")
            .arg(&dep_jar)
            .arg("-C")
            .arg(&dep_classes)
            .arg(".")
            .output()
            .await
            .unwrap(),
    );
    let jar_bytes = std::fs::read(&dep_jar).unwrap();
    {
        let mut state = server.state.lock().unwrap();
        state
            .files
            .insert("/repo/fast/lib/1/lib-1.pom".into(), pom.as_bytes().to_vec());
        state
            .files
            .insert("/repo/fast/lib/1/lib-1.jar".into(), jar_bytes.clone());
    }
    std::fs::create_dir(root.path().join("gradle")).unwrap();
    std::fs::write(root.path().join("gradle/verification-metadata.xml"), format!("<verification-metadata><configuration><verify-metadata>true</verify-metadata><verify-signatures>false</verify-signatures></configuration><components><component group=\"fast\" name=\"lib\" version=\"1\"><artifact name=\"lib-1.pom\"><sha256 value=\"{}\"/></artifact><artifact name=\"lib-1.jar\"><sha256 value=\"{}\"/></artifact></component></components></verification-metadata>", hex::encode(Sha256::digest(pom.as_bytes())), hex::encode(Sha256::digest(&jar_bytes)))).unwrap();
    let build = format!("plugins {{ id 'java-library' }}\nrepositories {{ maven {{ url = uri('{}/repo'); allowInsecureProtocol = true }} }}\ndependencies {{ implementation 'fast:lib:1'; runtimeOnly 'unneeded:missing:1' }}\ntasks.named('compileJava') {{ options.release = 11 }}\n", server.url);
    std::fs::write(root.path().join("build.gradle"), &build).unwrap();
    std::fs::write(
        root.path().join("src/main/java/Main.java"),
        "public class Main { public static int answer() { return dep.Api.value() + 1; } }\n",
    )
    .unwrap();
    (jar_bytes, build)
}

async fn assert_automatic_java_dependency_selection(
    root: &tempfile::TempDir,
    server: &Server,
    native: &impl Fn() -> Command,
    command: &impl Fn(&[&str]) -> Command,
    first: &[u8],
    classes: &impl Fn() -> Vec<u8>,
) -> Vec<u8> {
    success(&command(&["build", "compileJava"]).output().await.unwrap());
    let selected = classes();
    assert_ne!(first, selected);
    assert!(server
        .state
        .lock()
        .unwrap()
        .requests
        .iter()
        .all(|(_, path)| !path.contains("unneeded")));
    success(&native().output().await.unwrap());
    assert_eq!(
        selected,
        std::fs::read(root.path().join("build/classes/java/main/Main.class")).unwrap()
    );
    selected
}

async fn assert_automatic_java_offline_replay(
    root: &tempfile::TempDir,
    server: &Server,
    command: &impl Fn(&[&str]) -> Command,
    classes: &impl Fn() -> Vec<u8>,
    archive: &std::path::Path,
    build: &str,
    selected: &[u8],
) {
    std::fs::remove_dir_all(root.path().join(".struo/out")).unwrap();
    {
        let mut state = server.state.lock().unwrap();
        state.offline = true;
        state.requests.clear();
    }
    success(&command(&["build", "compileJava"]).output().await.unwrap());
    assert_eq!(selected, classes());
    assert!(server.state.lock().unwrap().requests.is_empty());
    let affected = command(&[
        "query",
        "affected-tests",
        "--changed-path",
        "src/main/java/Main.java",
    ])
    .output()
    .await
    .unwrap();
    assert!(!affected.status.success());
    assert!(String::from_utf8_lossy(&affected.stderr).contains("deferred_graph_incomplete"));
    assert_eq!(
        std::fs::read_to_string(root.path().join("build.gradle")).unwrap(),
        build
    );
    assert!(!root.path().join("gradle.lockfile").exists());
    std::fs::remove_file(root.path().join("src/main/java/Main.java")).unwrap();
    success(&command(&["build", "compileJava"]).output().await.unwrap());
    assert_eq!(
        zip::ZipArchive::new(std::fs::File::open(archive).unwrap())
            .unwrap()
            .len(),
        0
    );
    std::fs::write(
        root.path().join("src/main/java/Main.java"),
        "public class Main { public static int answer() { return dep.Api.value() + 1; } }\n",
    )
    .unwrap();
    success(&command(&["build", "compileJava"]).output().await.unwrap());
    assert_eq!(selected, classes());
    std::fs::remove_file(root.path().join("build.gradle")).unwrap();
    std::fs::write(root.path().join("build.gradle.kts"), format!("plugins {{ `java-library` }}\nrepositories {{ maven {{ url = uri(\"{}/repo\"); isAllowInsecureProtocol = true }} }}\ndependencies {{ implementation(\"fast:lib:1\") }}\ntasks.named<JavaCompile>(\"compileJava\") {{ options.release.set(11) }}\n", server.url)).unwrap();
    success(&command(&["build", "compileJava"]).output().await.unwrap());
    assert_eq!(selected, classes());
}

async fn assert_automatic_java_starters(command: &impl Fn(&[&str]) -> Command) {
    for kind in ["gradle_workspace", "gradle_java_compile"] {
        let schema = struo_frontend::built_in_target_kind_schema(kind).unwrap();
        let example =
            struo_frontend::load_target_kind_example(&schema, &schema.examples[0].slug).unwrap();
        let starter = tempfile::tempdir().unwrap();
        for file in example.files {
            let path = starter.path().join(&file.path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file.decoded_contents().unwrap()).unwrap();
        }
        success(
            &command(&["build", "compileJava"])
                .current_dir(starter.path())
                .output()
                .await
                .unwrap(),
        );
    }
}

async fn assert_native_java_does_not_extract_aars(
    server: &Server,
    root: &std::path::Path,
    classes: &[u8],
    native: &impl Fn() -> Command,
    struo: impl Fn() -> Command,
) {
    use std::io::Write as _;

    let mut aar = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    aar.start_file(
        "AndroidManifest.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    aar.write_all(b"<manifest package=\"dep\"/>").unwrap();
    aar.start_file("classes.jar", zip::write::SimpleFileOptions::default())
        .unwrap();
    aar.write_all(classes).unwrap();
    let aar = aar.finish().unwrap().into_inner();
    let metadata = serde_json::json!({
        "formatVersion": "1.1",
        "component": {"group": "fast", "module": "lib", "version": "1"},
        "variants": [{
            "name": "apiElements",
            "attributes": {"org.gradle.category": "library", "org.gradle.usage": "java-api", "org.gradle.jvm.version": 17, "org.gradle.dependency.bundling": "external"},
            "files": [{"name": "lib-1.aar", "url": "lib-1.aar"}]
        }]
    })
    .to_string();
    {
        let mut state = server.state.lock().unwrap();
        state.offline = false;
        state
            .files
            .insert("/repo/fast/lib/1/lib-1.aar".into(), aar.clone());
        state.files.insert(
            "/repo/fast/lib/1/lib-1.module".into(),
            metadata.as_bytes().to_vec(),
        );
    }
    std::fs::write(root.join("gradle/verification-metadata.xml"), format!("<verification-metadata><configuration><verify-metadata>true</verify-metadata><verify-signatures>false</verify-signatures></configuration><components><component group=\"fast\" name=\"lib\" version=\"1\"><artifact name=\"lib-1.module\"><sha256 value=\"{}\"/></artifact><artifact name=\"lib-1.aar\"><sha256 value=\"{}\"/></artifact></component></components></verification-metadata>", hex::encode(Sha256::digest(metadata.as_bytes())), hex::encode(Sha256::digest(&aar)))).unwrap();
    std::fs::remove_file(root.join("build.gradle.kts")).unwrap();
    std::fs::write(root.join("build.gradle"), format!("plugins {{ id 'java-library' }}\nrepositories {{ maven {{ url = uri('{}/repo'); allowInsecureProtocol = true; metadataSources {{ gradleMetadata() }} }} }}\ndependencies {{ implementation 'fast:lib:1' }}\n", server.url)).unwrap();
    let native = native().output().await.unwrap();
    assert!(!native.status.success());
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("package dep does not exist"),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    let output = struo().output().await.unwrap();
    assert!(
        !output.status.success(),
        "native Java compilation must not extract classes.jar from an AAR"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("gradle_compile_artifact_unsupported"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

async fn assert_native_java_rejects_non_utf8_sources(
    root: &std::path::Path,
    native: &impl Fn() -> Command,
    struo: impl Fn() -> Command,
) {
    std::fs::write(
        root.join("build.gradle"),
        "plugins { id 'java-library' }\ntasks.named('compileJava') { options.encoding = 'ISO-8859-1' }\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/main/java/Main.java"),
        b"public class Main { public static String message() { return \"caf\xe9\"; } }\n",
    )
    .unwrap();
    success(&native().output().await.unwrap());
    assert!(
        !std::fs::read(root.join("build/classes/java/main/Main.class"))
            .unwrap()
            .is_empty()
    );
    let output = struo().output().await.unwrap();
    assert!(
        !output.status.success(),
        "non-UTF-8 Java sources must not silently produce an empty archive"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("gradle_compile_sources_unsupported"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

async fn assert_native_java_build_package_compiles(
    root: &std::path::Path,
    native: &impl Fn() -> Command,
    struo: impl Fn() -> Command,
) {
    use std::io::Read as _;

    std::fs::write(root.join("build.gradle"), "plugins { id 'java-library' }\n").unwrap();
    std::fs::remove_file(root.join("src/main/java/Main.java")).unwrap();
    let package = root.join("src/main/java/example/build");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("Api.java"),
        "package example.build; public class Api { public static int answer() { return 42; } }\n",
    )
    .unwrap();
    success(&native().output().await.unwrap());
    success(&struo().output().await.unwrap());
    let mut archive = zip::ZipArchive::new(
        std::fs::File::open(root.join(".struo/out/compileJava/classes.jar")).unwrap(),
    )
    .unwrap();
    let mut bytes = Vec::new();
    archive
        .by_name("example/build/Api.class")
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    assert_eq!(
        bytes,
        std::fs::read(root.join("build/classes/java/main/example/build/Api.class")).unwrap()
    );
}

async fn assert_native_java_literal_source_compiles(
    root: &std::path::Path,
    native: &impl Fn() -> Command,
    struo: impl Fn() -> Command,
) {
    use std::io::Read as _;

    for (directory, package, answer) in [("example[1]", "intended", 42), ("example1", "decoy", 7)] {
        let source = root.join("src/main/java").join(directory);
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("Api.java"), format!("package {package}; public class Api {{ public static int answer() {{ return {answer}; }} }}\n")).unwrap();
    }
    std::fs::write(root.join("build.gradle"), "plugins { id 'java-library' }\ntasks.named('compileJava') { setSource(files('src/main/java/example[1]/Api.java')) }\n").unwrap();
    success(&native().output().await.unwrap());
    success(&struo().output().await.unwrap());
    let mut archive = zip::ZipArchive::new(
        std::fs::File::open(root.join(".struo/out/compileJava/classes.jar")).unwrap(),
    )
    .unwrap();
    assert!(archive.by_name("decoy/Api.class").is_err());
    assert!(archive.by_name("example/build/Api.class").is_err());
    let mut bytes = Vec::new();
    archive
        .by_name("intended/Api.class")
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    assert_eq!(
        bytes,
        std::fs::read(root.join("build/classes/java/main/intended/Api.class")).unwrap()
    );
}

#[tokio::test]
async fn gradle_aar_contents_are_discovered_without_requiring_classes_jar() {
    for (mode, classes, embedded, unsupported) in [
        ("locked", true, true, ""),
        ("repository", false, true, ""),
        ("locked", false, false, ""),
        ("locked", false, false, "res/values/strings.xml"),
        ("locked", false, false, "proguard.txt"),
        ("locked", false, false, "manifest"),
    ] {
        let bytes = aar_fixture_bytes(classes, embedded, unsupported);
        let server = Server::new().await;
        let workspace = aar_fixture_workspace(&server, mode, bytes);
        assert_aar_contents(&workspace, &server, classes, embedded, unsupported).await;
    }
}

fn aar_fixture_bytes(classes: bool, embedded: bool, unsupported: &str) -> Vec<u8> {
    use std::io::Write as _;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut files = vec![
            (
                "AndroidManifest.xml",
                "<manifest xmlns:android='http://schemas.android.com/apk/res/android' package='fixture.lib'/>",
            ),
            ("assets/message.txt", "asset content"),
            ("jni/arm64-v8a/libfixture.so", "native content"),
            ("R.txt", ""),
        ];
    if classes {
        files.push(("classes.jar", "main bytecode"));
    }
    if embedded {
        files.push(("libs/embedded.jar", "embedded bytecode"));
    }
    if unsupported == "manifest" {
        files[0].1 =
            "<manifest package='fixture.lib'><uses-permission name='sensitive'/></manifest>";
    } else if !unsupported.is_empty() {
        files.push((unsupported, "requires native Android processing"));
    }
    for (path, bytes) in files {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn aar_fixture_workspace(server: &Server, mode: &str, bytes: Vec<u8>) -> Workspace {
    let pin = hex::encode(Sha256::digest(&bytes));
    server
        .state
        .lock()
        .unwrap()
        .files
        .insert("/repo/fast/lib/1/lib-1.aar".into(), bytes);
    let workspace = Workspace::new(server, &pin, None, false);
    let verification_path = workspace
        .root
        .path()
        .join("gradle/verification-metadata.xml");
    if mode == "repository" {
        workspace.enable_acquisition(server, false);
        let path = "/repo/fast/lib/1/lib-1.module";
        let mut state = server.state.lock().unwrap();
        let previous = state.files[path].clone();
        let source = String::from_utf8(previous.clone())
            .unwrap()
            .replace("lib-1.jar", "lib-1.aar");
        state.files.insert(path.into(), source.as_bytes().to_vec());
        let verification = std::fs::read_to_string(&verification_path)
            .unwrap()
            .replace(
                &hex::encode(Sha256::digest(previous)),
                &hex::encode(Sha256::digest(source.as_bytes())),
            );
        std::fs::write(&verification_path, verification).unwrap();
    }
    let verification = std::fs::read_to_string(&verification_path)
        .unwrap()
        .replace("lib-1.jar", "lib-1.aar");
    std::fs::write(&verification_path, verification).unwrap();
    std::fs::write(workspace.root.path().join("consumer.star"), r#"
def _inspect(ctx):
    dep = ctx["deps"][0]
    for index, path in enumerate(dep["transitive_compile_jars"]):
        copy_path(path, declare_output("jar-" + str(index)), inputs = [path])
    for index, path in enumerate(dep["transitive_asset_files"]):
        copy_path(path, declare_output("asset-" + str(index)), inputs = [path])
    for index, library in enumerate(dep["transitive_android_native_libraries"]):
        copy_path(library["path"], declare_output(library["abi"] + ".so"), inputs = [library["path"]])
    return {}
consume = target_kind(deps = [dep("deps", ["java_library"])], verbs = [verb("build", ["default"]), verb("test", ["default"])], impl = _inspect)
"#).unwrap();
    workspace
}

async fn assert_aar_contents(
    workspace: &Workspace,
    server: &Server,
    classes: bool,
    embedded: bool,
    unsupported: &str,
) {
    let output = workspace.command(&["build", "app"]).output().await.unwrap();
    if !unsupported.is_empty() {
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("gradle_aar_contents_unsupported"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!workspace
            .root
            .path()
            .join(".struo/out/app/asset-0")
            .exists());
        return;
    }
    success(&output);
    let out = workspace.root.path().join(".struo/out/app");
    if classes || embedded {
        assert_eq!(
            std::fs::read(out.join("jar-0")).unwrap(),
            if classes {
                b"main bytecode".as_slice()
            } else {
                b"embedded bytecode"
            }
        );
    } else {
        assert!(!out.join("jar-0").exists());
    }
    if classes && embedded {
        assert_eq!(
            std::fs::read(out.join("jar-1")).unwrap(),
            b"embedded bytecode"
        );
    }
    assert_eq!(
        std::fs::read(out.join("asset-0")).unwrap(),
        b"asset content"
    );
    assert_eq!(
        std::fs::read(out.join("arm64-v8a.so")).unwrap(),
        b"native content"
    );
    {
        let mut state = server.state.lock().unwrap();
        state.offline = true;
        state.requests.clear();
    }
    std::fs::remove_dir_all(workspace.root.path().join(".struo/out")).unwrap();
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    assert_eq!(
        std::fs::read(out.join("asset-0")).unwrap(),
        b"asset content"
    );
    assert!(server
        .state
        .lock()
        .unwrap()
        .requests
        .iter()
        .all(|(_, path)| !path.starts_with("/repo/")));
    let affected = workspace
        .command(&[
            "query",
            "affected-tests",
            "--changed-path",
            "gradle/verification-metadata.xml",
        ])
        .output()
        .await
        .unwrap();
    success(&affected);
    let tests: serde_json::Value = serde_json::from_slice(&affected.stdout).unwrap();
    assert_eq!(
        tests
            .as_array()
            .unwrap()
            .iter()
            .map(|test| test["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["app"]
    );
    if !classes && !embedded {
        assert_aar_android_packaging(workspace).await;
    }
}

async fn assert_aar_android_packaging(workspace: &Workspace) {
    if let Ok(sdk) = std::env::var("STRUO_TEST_ANDROID_SDK") {
        std::fs::write(workspace.root.path().join("AndroidManifest.xml"), "<manifest xmlns:android='http://schemas.android.com/apk/res/android' package='fixture.app'><application/></manifest>").unwrap();
        let path = workspace.root.path().join("struo.star");
        let mut manifest = std::fs::read_to_string(&path).unwrap();
        write!(
            manifest,
            r#"
android_binary(
    name = "apk",
    srcs = ["AndroidManifest.xml"],
    deps = ["./deps.configuration.compileClasspath"],
    android_sdk = {sdk:?},
    compile_sdk = 35,
    build_tools_version = "35.0.0",
    namespace = "fixture.app",
    application_id = "fixture.app",
    signing = "none",
)
"#
        )
        .unwrap();
        std::fs::write(path, manifest).unwrap();
        success(&workspace.command(&["build", "apk"]).output().await.unwrap());
        let bridge = std::fs::File::create(workspace.root.path().join("bridge.jar")).unwrap();
        zip::ZipWriter::new(bridge).finish().unwrap();
        let path = workspace.root.path().join("struo.star");
        let manifest = std::fs::read_to_string(&path).unwrap().replace("srcs = [\"AndroidManifest.xml\"],\n    deps = [\"./deps.configuration.compileClasspath\"]", "srcs = [\"AndroidManifest.xml\"],\n    deps = [\"./bridge\"]");
        std::fs::write(path, format!("{manifest}\njava_import(name = 'bridge', deps = ['./deps.configuration.compileClasspath'], jars = ['bridge.jar'])\n")).unwrap();
        success(&workspace.command(&["build", "apk"]).output().await.unwrap());
        let file =
            std::fs::File::open(workspace.root.path().join(".struo/out/apk/unsigned.apk")).unwrap();
        let mut apk = zip::ZipArchive::new(file).unwrap();
        for (path, expected) in [
            ("assets/message.txt", "asset content"),
            ("lib/arm64-v8a/libfixture.so", "native content"),
        ] {
            let mut bytes = String::new();
            std::io::Read::read_to_string(&mut apk.by_name(path).unwrap(), &mut bytes).unwrap();
            assert_eq!(bytes, expected);
        }
    }
}

#[tokio::test]
async fn gradle_fetch_restores_from_remote_in_another_checkout_with_the_origin_offline() {
    for mode in ["locked", "declared"] {
        let server = Server::new().await;
        let pin = server.publish("fast", b"verified jar bytes");
        let first = Workspace::new(&server, &pin, None, true);
        if mode == "declared" {
            first.enable_selection(false);
        }
        success(&first.command(&["build", "app"]).output().await.unwrap());
        assert_eq!(
            std::fs::read(first.root.path().join(".struo/out/app/result")).unwrap(),
            b"verified jar bytes"
        );
        drop(first);
        {
            let mut state = server.state.lock().unwrap();
            assert!(state
                .requests
                .iter()
                .any(|(method, path)| method == "PUT" && path.starts_with("/cache/")));
            state.offline = true;
            state.requests.clear();
        }
        let second = Workspace::new(&server, &pin, None, true);
        if mode == "declared" {
            second.enable_selection(false);
        }
        success(&second.command(&["build", "app"]).output().await.unwrap());
        assert_eq!(
            std::fs::read(second.root.path().join(".struo/out/app/result")).unwrap(),
            b"verified jar bytes"
        );
        {
            let state = server.state.lock().unwrap();
            assert!(
                !state
                    .requests
                    .iter()
                    .any(|(_, path)| path.starts_with("/repo/")),
                "{:?}",
                state.requests
            );
            assert!(state
                .requests
                .iter()
                .any(|(method, path)| method == "GET" && path.starts_with("/cache/")));
        }
        let without_remote = Workspace::new(&server, &pin, None, false);
        if mode == "declared" {
            without_remote.enable_selection(false);
        }
        assert!(!without_remote
            .command(&["build", "app"])
            .output()
            .await
            .unwrap()
            .status
            .success());
    }
}

#[tokio::test]
async fn a_consumer_finishes_before_an_unrelated_locked_artifact_is_available() {
    for select in [false, true] {
        let server = Server::new().await;
        let fast = server.publish("fast", b"fast");
        let slow = server.publish("slow", b"slow");
        let workspace = Workspace::new(&server, &fast, Some(&slow), false);
        if select {
            workspace.enable_selection(true);
        }
        let mut command = workspace.command(&["build", "all"]);
        command.kill_on_drop(true);
        let build = command.output();
        tokio::pin!(build);
        let ready = async {
            server.slow_started.notified().await;
            let result = workspace.root.path().join(".struo/out/app/result");
            while !result.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            assert_eq!(std::fs::read(result).unwrap(), b"fast");
            assert!(!workspace
                .root
                .path()
                .join(".struo/out/other/result")
                .exists());
            server.release.notify_one();
        };
        let (output, ()) = tokio::time::timeout(std::time::Duration::from_secs(20), async {
            tokio::join!(build, ready)
        })
        .await
        .expect("independent consumer did not finish while the other fetch was gated");
        success(&output.unwrap());
        assert_eq!(
            std::fs::read(workspace.root.path().join(".struo/out/other/result")).unwrap(),
            b"slow"
        );
        success(
            &workspace
                .command(&["build", "direct"])
                .output()
                .await
                .unwrap(),
        );
        assert_eq!(
            std::fs::read(workspace.root.path().join(".struo/out/direct/result")).unwrap(),
            b"fast"
        );
        let output = workspace
            .command(&[
                "query",
                "affected-tests",
                "--changed-path",
                "gradle.lockfile",
            ])
            .output()
            .await
            .unwrap();
        success(&output);
        let tests: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let mut ids: Vec<_> = tests
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap())
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, ["app", "direct", "other"]);
        if select {
            let output = workspace
                .command(&["query", "affected-tests", "--changed-path", "fast.module"])
                .output()
                .await
                .unwrap();
            success(&output);
            let tests: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            let mut ids = tests
                .as_array()
                .unwrap()
                .iter()
                .map(|test| test["id"].as_str().unwrap())
                .collect::<Vec<_>>();
            ids.sort_unstable();
            assert_eq!(ids, ["app", "direct"]);
        }
    }
}

#[tokio::test]
async fn gradle_verification_rejects_changed_repository_bytes() {
    for select in [false, true] {
        let server = Server::new().await;
        server.publish("fast", b"tampered");
        let workspace = Workspace::new(
            &server,
            &hex::encode(Sha256::digest(b"trusted")),
            None,
            false,
        );
        if select {
            workspace.enable_selection(false);
        }
        let output = workspace.command(&["build", "app"]).output().await.unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("checksum"),
            "{output:?}"
        );
        assert!(!workspace.root.path().join(".struo/out/app/result").exists());
    }
}

#[tokio::test]
async fn catalog_bundle_order_survives_provider_lowering() {
    let server = Server::new().await;
    let fast = server.publish("fast", b"first alphabetically, second in classpath");
    let slow = server.publish("slow", b"first declared in classpath");
    let workspace = Workspace::new(&server, &fast, Some(&slow), false);
    workspace.enable_selection(true);
    let manifest = workspace.root.path().join("struo.star");
    let source = std::fs::read_to_string(&manifest)
        .unwrap()
        .replace(
            "\"compileClasspath\": [\"fast:lib:1\"]",
            "\"compileClasspath\": [{\"bundle\": \"ordered\"}]",
        )
        .replace(
            "\"*.module\"]",
            "\"*.module\", \"gradle/libs.versions.toml\"]",
        );
    std::fs::write(workspace.root.path().join("gradle/libs.versions.toml"), "[libraries]\nfirst = 'slow:lib:1'\nsecond = 'fast:lib:1'\n[bundles]\nordered = ['first', 'second']\n").unwrap();
    std::fs::write(manifest, source).unwrap();
    server.release.notify_one();
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
        b"first declared in classpath"
    );
}

#[tokio::test]
async fn repository_metadata_discovers_variants_without_native_gradle_and_replays_offline() {
    let server = Server::new().await;
    let pin = server.publish("fast", b"repository-selected bytes");
    let workspace = Workspace::new(&server, &pin, None, false);
    workspace.enable_acquisition(&server, false);
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
        b"repository-selected bytes"
    );
    {
        let mut state = server.state.lock().unwrap();
        assert!(state
            .requests
            .iter()
            .any(|(_, path)| std::path::Path::new(path)
                .extension()
                .is_some_and(|ext| ext == "pom")));
        assert!(state
            .requests
            .iter()
            .any(|(_, path)| std::path::Path::new(path)
                .extension()
                .is_some_and(|ext| ext == "module")));
        state.offline = true;
        state.requests.clear();
    }
    std::fs::remove_dir_all(workspace.root.path().join(".struo/out")).unwrap();
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
        b"repository-selected bytes"
    );
    assert!(server.state.lock().unwrap().requests.is_empty());
    let output = workspace
        .command(&[
            "query",
            "affected-tests",
            "--changed-path",
            "gradle/verification-metadata.xml",
        ])
        .output()
        .await
        .unwrap();
    success(&output);
    let tests: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        tests
            .as_array()
            .unwrap()
            .iter()
            .map(|test| test["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["app"]
    );
    assert!(server.state.lock().unwrap().requests.is_empty());
}

#[tokio::test]
async fn direct_metadata_response_defaults_to_online_acquisition() {
    let server = Server::new().await;
    let body = b"<project><artifactId>sample</artifactId></project>";
    server
        .state
        .lock()
        .unwrap()
        .files
        .insert("/repo/sample.pom".into(), body.to_vec());
    let workspace = Workspace {
        root: tempfile::tempdir().unwrap(),
        home: tempfile::tempdir().unwrap(),
        memory_limit: "2GiB",
    };
    std::fs::write(workspace.root.path().join("struo.star"), format!("gradle_metadata_response(name = 'metadata', url = '{}/repo/sample.pom', trust_identity = 'fixture-trust', refresh_identity = 'fixture-v1')\n", server.url)).unwrap();
    success(
        &workspace
            .command(&["build", "metadata"])
            .output()
            .await
            .unwrap(),
    );
    assert_eq!(
        std::fs::read(
            workspace
                .root
                .path()
                .join(".struo/out/metadata/response/body")
        )
        .unwrap(),
        body
    );
    assert!(server
        .state
        .lock()
        .unwrap()
        .requests
        .iter()
        .any(|(_, path)| path == "/repo/sample.pom"));
}

#[tokio::test]
async fn native_lock_proposals_fail_before_declaration_execution() {
    let workspace = Workspace {
        root: tempfile::tempdir().unwrap(),
        home: tempfile::tempdir().unwrap(),
        memory_limit: "2GiB",
    };
    let lock = "g:lib:1=compileClasspath\n";
    std::fs::write(workspace.root.path().join("gradle.lockfile"), lock).unwrap();
    std::fs::write(
        workspace.root.path().join("build.gradle"),
        "throw new GradleException('must not execute')\n",
    )
    .unwrap();
    std::fs::write(
        workspace.root.path().join("struo.star"),
        r#"gradle_dependencies(
    name = "deps",
    srcs = ["build.gradle", "gradle.lockfile"],
    configurations = ["compileClasspath"],
    gradle_home = "/unavailable-gradle",
    java_home = "/unavailable-java",
    lock_mode = "update",
    lock_proposal = True,
    metadata_mode = "native",
    metadata_refresh = "fixture-v1",
)
"#,
    )
    .unwrap();
    let output = workspace
        .command(&["build", "deps.lock-update"])
        .output()
        .await
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("gradle_native_publication_unsupported"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!workspace
        .root
        .path()
        .join(".struo/out/deps.declarations")
        .exists());
    assert!(!workspace
        .root
        .path()
        .join(".struo/out/deps.lock-update")
        .exists());
    assert_eq!(
        std::fs::read_to_string(workspace.root.path().join("gradle.lockfile")).unwrap(),
        lock
    );
}

#[tokio::test]
#[ignore = "requires Gradle 8.14.3, Java 17 and enforced read-only-workspace support"]
async fn native_dependency_locking_uses_pins_and_rejects_incomplete_state() {
    let java_home = std::env::var("JAVA_HOME").unwrap();
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap();
    let gradle_home = std::path::Path::new(&gradle)
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let server = Server::new().await;
    let fast = server.publish("fast", b"native locked artifact");
    let mut workspace = Workspace::new(&server, &fast, None, false);
    workspace.memory_limit = "3GiB";
    workspace.enable_acquisition(&server, false);
    std::fs::write(
        workspace.root.path().join("settings.gradle"),
        "rootProject.name = 'locked'\n",
    )
    .unwrap();
    std::fs::write(workspace.root.path().join("build.gradle"), format!(
        "plugins {{ id 'java-library' }}\nrepositories {{ maven {{ url = uri('{}/repo'); allowInsecureProtocol = true }} }}\ndependencyLocking {{ lockAllConfigurations(); lockMode = LockMode.STRICT }}\ndependencies {{ implementation 'fast:lib:0' }}\ntasks.register('verifyNativeLock') {{ doLast {{ assert configurations.compileClasspath.files*.name == ['lib-1.jar'] }} }}\n", server.url
    )).unwrap();
    let manifest_path = workspace.root.path().join("struo.star");
    let manifest = std::fs::read_to_string(&manifest_path).unwrap().lines()
        .filter(|line| !line.starts_with("    requirements =") && !line.starts_with("    configuration_attributes =") && !line.starts_with("    repositories ="))
        .collect::<Vec<_>>().join("\n")
        .replace("metadata_mode = \"repository\"", &format!("metadata_mode = \"native\",\n    java_home = {java_home:?},\n    gradle_home = {:?},\n    configurations = [\"compileClasspath\"]", gradle_home.to_str().unwrap()))
        .replace("lock_mode = \"update\"", "lock_mode = \"locked\"")
        .replace("srcs = [\"gradle.lockfile\", \"gradle/verification-metadata.xml\"]", "srcs = [\"build.gradle\", \"settings.gradle\", \"gradle.lockfile\", \"gradle/verification-metadata.xml\"]");
    std::fs::write(&manifest_path, &manifest).unwrap();
    let lock_path = workspace.root.path().join("gradle.lockfile");
    let lock = std::fs::read_to_string(&lock_path).unwrap();
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
        b"native locked artifact"
    );
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), lock);
    assert!(!server
        .state
        .lock()
        .unwrap()
        .requests
        .iter()
        .any(|(_, path)| path.contains("/lib/0/")));
    for (state, diagnostic) in [
        ("empty=runtimeClasspath\n", "gradle_configuration_unlocked"),
        (
            "fast:lib:1=compileClasspath\nfast:obsolete:1=compileClasspath\n",
            "gradle_lockfile_stale",
        ),
    ] {
        std::fs::write(&lock_path, state).unwrap();
        let output = workspace.command(&["build", "app"]).output().await.unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(diagnostic),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), state);
    }
    std::fs::write(&lock_path, &lock).unwrap();
    let oracle = Command::new(&gradle)
        .args(["--no-daemon", "--quiet", "--gradle-user-home"])
        .arg(workspace.home.path().join("oracle"))
        .arg("-p")
        .arg(workspace.root.path())
        .arg("verifyNativeLock")
        .env("JAVA_HOME", &java_home)
        .output()
        .await
        .unwrap();
    success(&oracle);
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), lock);
    assert_native_lock_policy_rejections(&workspace, &manifest, &lock).await;
}

async fn assert_native_lock_policy_rejections(workspace: &Workspace, manifest: &str, lock: &str) {
    let manifest_path = workspace.root.path().join("struo.star");
    let lock_path = workspace.root.path().join("gradle.lockfile");
    std::fs::write(workspace.root.path().join("custom.lockfile"), lock).unwrap();
    std::fs::write(
        &manifest_path,
        manifest
            .replace(
                "lock_mode = \"locked\"",
                "lock_mode = \"locked\",\n    lockfile = \"custom.lockfile\"",
            )
            .replace(
                "\"gradle.lockfile\",",
                "\"gradle.lockfile\", \"custom.lockfile\",",
            ),
    )
    .unwrap();
    let output = workspace.command(&["build", "app"]).output().await.unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("gradle_native_lockfile_mismatch"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::write(
        workspace.root.path().join("custom.lockfile"),
        "fast:lib:0=compileClasspath\n",
    )
    .unwrap();
    let build_path = workspace.root.path().join("build.gradle");
    let build = std::fs::read_to_string(&build_path).unwrap().replace(
        "dependencyLocking { lockAllConfigurations(); lockMode = LockMode.STRICT }",
        "configurations.compileClasspath.resolutionStrategy.activateDependencyLocking()",
    );
    std::fs::write(&build_path, format!("{build}\nconfigurations.implementation.dependencyConstraints.addLater(providers.provider {{ configurations.compileClasspath.resolutionStrategy.deactivateDependencyLocking(); project.dependencies.constraints.create('fast:lib:0') }})\n")).unwrap();
    let output = workspace.command(&["build", "app"]).output().await.unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("struo_gradle_lock_policy_unsupported"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), lock);
}

#[tokio::test]
#[ignore = "requires Gradle 8.14.3, Java 17 and enforced read-only-workspace support"]
async fn native_declarations_feed_independent_selection_from_exact_snapshots() {
    let java_home = std::env::var("JAVA_HOME").unwrap();
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap();
    let gradle_home = std::path::Path::new(&gradle)
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let server = Server::new().await;
    let fast = server.publish("fast", b"native fast");
    let slow = server.publish("slow", b"native slow");
    let mut workspace = Workspace::new(&server, &fast, Some(&slow), false);
    workspace.memory_limit = "3GiB";
    workspace.enable_acquisition(&server, true);
    let lock_path = workspace.root.path().join("gradle.lockfile");
    let old_lock = "unrelated:module:9=untouched\nempty=emptyConfiguration\n";
    std::fs::write(&lock_path, old_lock).unwrap();
    std::fs::write(
        workspace.root.path().join("settings.gradle"),
        "rootProject.name = 'native-fixture'\n",
    )
    .unwrap();
    std::fs::write(
        workspace.root.path().join("gradle/libs.versions.toml"),
        "[libraries]\nfast = 'fast:lib:0'\n",
    )
    .unwrap();
    std::fs::write(
        workspace.root.path().join("build.gradle"),
        format!(
            r"
plugins {{ id 'java-library' }}
repositories {{ maven {{ url = uri('{}/repo'); allowInsecureProtocol = true }} }}
configurations {{ otherClasspath {{
    canBeResolved = true
    canBeConsumed = false
    attributes.attribute(Usage.USAGE_ATTRIBUTE, objects.named(Usage, Usage.JAVA_RUNTIME))
}} }}
dependencies {{
    implementation libs.fast
    otherClasspath 'slow:lib:1'
    constraints {{
        implementation('fast:lib:1') {{ version {{ prefer '2'; reject '0' }} }}
        implementation 'unused:lib:99'
    }}
}}
",
            server.url
        ),
    )
    .unwrap();
    let manifest_path = workspace.root.path().join("struo.star");
    let manifest = std::fs::read_to_string(&manifest_path).unwrap().lines()
        .filter(|line| !line.starts_with("    requirements =") && !line.starts_with("    configuration_attributes =") && !line.starts_with("    repositories ="))
        .collect::<Vec<_>>().join("\n")
        .replace("metadata_mode = \"repository\"", &format!("metadata_mode = \"native\",\n    java_home = {java_home:?},\n    gradle_home = {:?},\n    configurations = [\"compileClasspath\", \"otherClasspath\"]", gradle_home.to_str().unwrap()))
        .replace("srcs = [\"gradle.lockfile\", \"gradle/verification-metadata.xml\"]", "srcs = [\"build.gradle\", \"settings.gradle\", \"gradle.lockfile\", \"gradle/verification-metadata.xml\", \"gradle/libs.versions.toml\"]");
    std::fs::write(&manifest_path, manifest).unwrap();
    assert_native_declaration_independence(&workspace, &server, old_lock).await;
    let build_source = assert_native_declaration_snapshot(&workspace, &server, old_lock).await;
    assert_native_local_repositories_and_properties(&workspace, &server, &build_source).await;
}

async fn assert_native_declaration_independence(
    workspace: &Workspace,
    server: &Server,
    old_lock: &str,
) {
    let lock_path = workspace.root.path().join("gradle.lockfile");
    let mut command = workspace.command(&["build", "all"]);
    command.kill_on_drop(true);
    let build = command.output();
    tokio::pin!(build);
    let ready = async {
        server.slow_started.notified().await;
        let path = workspace.root.path().join(".struo/out/app/result");
        while !path.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(std::fs::read(path).unwrap(), b"native fast");
        assert!(!workspace
            .root
            .path()
            .join(".struo/out/other/result")
            .exists());
        server.state.lock().unwrap().slow_released = true;
        server.release.notify_one();
    };
    tokio::time::timeout(std::time::Duration::from_secs(60), async {
        tokio::select! {
            output = &mut build => panic!("build stopped before independent readiness: {:?}", output.unwrap()),
            () = ready => {}
        }
    }).await.expect("native declarations imposed an unrelated metadata barrier");
    success(&build.await.unwrap());
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/other/result")).unwrap(),
        b"native slow"
    );
    {
        let mut state = server.state.lock().unwrap();
        assert!(
            state
                .requests
                .iter()
                .all(|(_, path)| !path.contains("/unused/")
                    && !path.contains("/fast/lib/0/")
                    && !path.contains("/fast/lib/2/")),
            "{:?}",
            state.requests
        );
        state.offline = true;
        state.requests.clear();
    }
    std::fs::remove_dir_all(workspace.root.path().join(".struo/out")).unwrap();
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
        b"native fast"
    );
    for path in [
        "build.gradle",
        "settings.gradle",
        "gradle/libs.versions.toml",
    ] {
        let output = workspace
            .command(&["query", "affected-tests", "--changed-path", path])
            .output()
            .await
            .unwrap();
        assert!(
            !output.status.success(),
            "uncached declarations were replayed"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("deferred_graph_incomplete"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), old_lock);
}

async fn assert_native_declaration_snapshot(
    workspace: &Workspace,
    server: &Server,
    old_lock: &str,
) -> String {
    let lock_path = workspace.root.path().join("gradle.lockfile");
    let build_path = workspace.root.path().join("build.gradle");
    let build_source = std::fs::read_to_string(&build_path).unwrap();
    let release_path = workspace.root.path().join("release-evaluation");
    std::fs::write(workspace.root.path().join("settings.gradle"), format!(
        "rootProject.name = 'native-fixture'\nwhile (!new File({:?}).exists()) {{ Thread.sleep(10) }}\n", release_path.to_str().unwrap()
    )).unwrap();
    std::fs::remove_dir_all(workspace.root.path().join(".struo/out")).unwrap();
    let mut command = workspace.command(&["build", "app"]);
    command.kill_on_drop(true);
    let race = command.output();
    tokio::pin!(race);
    let edit_during_evaluation = async {
        let init = workspace
            .root
            .path()
            .join(".struo/out/deps.declarations/declarations.gradle");
        while !init.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        std::fs::write(
            &build_path,
            build_source.replace("implementation libs.fast", "implementation 'slow:lib:1'"),
        )
        .unwrap();
        std::fs::write(&release_path, "release").unwrap();
    };
    tokio::time::timeout(std::time::Duration::from_secs(60), async {
        tokio::select! {
            output = &mut race => panic!("build stopped before source mutation: {:?}", output.unwrap()),
            () = edit_during_evaluation => {}
        }
    }).await.expect("native declaration gate was not reached");
    success(&race.await.unwrap());
    std::fs::write(&build_path, &build_source).unwrap();
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
        b"native fast",
        "build evaluated live edited declarations"
    );
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), old_lock);
    assert!(server.state.lock().unwrap().requests.is_empty());
    build_source
}

async fn assert_native_local_repositories_and_properties(
    workspace: &Workspace,
    server: &Server,
    build_source: &str,
) {
    let build_path = workspace.root.path().join("build.gradle");
    let manifest_path = workspace.root.path().join("struo.star");
    {
        let state = server.state.lock().unwrap();
        for (path, bytes) in &state.files {
            let destination = workspace.root.path().join(path.trim_start_matches('/'));
            std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
            std::fs::write(destination, bytes).unwrap();
        }
    }
    std::fs::write(
        &build_path,
        build_source.replace(&format!("{}/repo", server.url), "repo"),
    )
    .unwrap();
    std::fs::remove_dir_all(workspace.root.path().join(".struo/out")).unwrap();
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
        b"native fast"
    );
    assert!(server.state.lock().unwrap().requests.is_empty());
    let property_build = build_source
        .replace(&format!("{}/repo", server.url), "repo")
        .replace(
            "implementation libs.fast",
            "implementation \"${findProperty('selectedGroup') ?: 'fast'}:lib:1\"",
        );
    std::fs::write(&build_path, &property_build).unwrap();
    std::fs::write(
        workspace.root.path().join("gradle.properties"),
        "selectedGroup=slow\n",
    )
    .unwrap();
    let manifest = std::fs::read_to_string(&manifest_path).unwrap();
    std::fs::write(
        &manifest_path,
        manifest.replace(
            "srcs = [\"build.gradle\"",
            "srcs = [\"gradle.properties\", \"build.gradle\"",
        ),
    )
    .unwrap();
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
        b"native slow"
    );
    std::fs::remove_file(workspace.root.path().join("gradle.properties")).unwrap();
    std::fs::write(&manifest_path, &manifest).unwrap();
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
        b"native fast",
        "removed declaration inputs survived in the staged project"
    );
    std::fs::write(
        &build_path,
        property_build.replace("uri('repo')", "uri('../repo')"),
    )
    .unwrap();
    let output = workspace.command(&["build", "app"]).output().await.unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("struo_gradle_repository_unsupported"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!workspace.root.path().join(".gradle").exists());
    assert!(!workspace.root.path().join("build").exists());
}

#[tokio::test]
async fn repository_acquisition_starts_a_consumer_while_other_metadata_is_unavailable() {
    let server = Server::new().await;
    let fast = server.publish("fast", b"fast");
    let slow = server.publish("slow", b"slow");
    let workspace = Workspace::new(&server, &fast, Some(&slow), false);
    workspace.enable_acquisition(&server, true);
    let mut command = workspace.command(&["build", "all"]);
    command.kill_on_drop(true);
    let build = command.output();
    tokio::pin!(build);
    let ready = async {
        server.slow_started.notified().await;
        let path = workspace.root.path().join(".struo/out/app/result");
        while !path.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(std::fs::read(path).unwrap(), b"fast");
        assert!(!workspace
            .root
            .path()
            .join(".struo/out/other/result")
            .exists());
        let mut state = server.state.lock().unwrap();
        assert!(state
            .requests
            .iter()
            .any(|(_, path)| path == "/repo/slow/lib/1/lib-1.pom"));
        state.files.remove("/repo/slow/lib/1/lib-1.pom");
        drop(state);
        server.release.notify_one();
    };
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        tokio::select! {
            output = &mut build => panic!("build stopped before independent consumer readiness: {:?}", output.unwrap()),
            () = ready => {}
        }
    }).await.expect("consumer waited for unrelated unresolved metadata");
    let output = build.await.unwrap();
    assert!(
        !output.status.success(),
        "the unrelated descriptor was deliberately removed"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("gradle_metadata_missing"),
        "{output:?}"
    );
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
        b"fast"
    );
}

#[tokio::test]
async fn repository_selection_waits_for_late_diamond_conflicts_before_publishing_artifacts() {
    let server = Server::new().await;
    let pin = server.publish("fast", b"root;");
    let workspace = Workspace::new(&server, &pin, None, false);
    workspace.enable_acquisition(&server, false);
    let mut verification = String::from("<verification-metadata><components>");
    for (group, name, version, deps, jar) in [
        (
            "fast",
            "lib",
            "1",
            vec![("g", "shared", "1"), ("g", "right", "1")],
            b"root;".as_slice(),
        ),
        (
            "g",
            "right",
            "1",
            vec![("g", "shared", "2")],
            b"right;".as_slice(),
        ),
        (
            "g",
            "shared",
            "1",
            vec![("g", "evicted", "1")],
            b"wrong;".as_slice(),
        ),
        ("g", "shared", "2", vec![], b"winner;".as_slice()),
    ] {
        let module = serde_json::json!({"formatVersion": "1.1", "component": {"group": group, "module": name, "version": version}, "variants": [{"name": "runtimeElements", "attributes": {"org.gradle.usage": "java-runtime"}, "dependencies": deps.iter().map(|(g,n,v)| serde_json::json!({"group": g,"module": n,"version":{"requires":v}})).collect::<Vec<_>>(), "files": [{"name": format!("{name}-{version}.jar"), "url":format!("{name}-{version}.jar")}]}]}).to_string();
        write!(verification,
            "<component group=\"{group}\" name=\"{name}\" version=\"{version}\"><artifact name=\"{name}-{version}.module\"><sha256 value=\"{}\"/></artifact><artifact name=\"{name}-{version}.jar\"><sha256 value=\"{}\"/></artifact></component>",
            hex::encode(Sha256::digest(module.as_bytes())),
            hex::encode(Sha256::digest(jar))
        ).unwrap();
        let base = format!("/repo/{group}/{name}/{version}/{name}-{version}");
        let mut state = server.state.lock().unwrap();
        state
            .files
            .insert(base.clone() + ".module", module.into_bytes());
        state.files.insert(base + ".jar", jar.to_vec());
    }
    verification += "</components></verification-metadata>";
    std::fs::write(
        workspace
            .root
            .path()
            .join("gradle/verification-metadata.xml"),
        verification,
    )
    .unwrap();
    let path = workspace.root.path().join("struo.star");
    let manifest = std::fs::read_to_string(&path).unwrap().replace(
        &format!("repositories = [\"{}/repo\"]", server.url),
        &format!(
            "repositories = [{{\"url\": \"{}/repo\", \"metadata_sources\": [\"gradleMetadata\"]}}]",
            server.url
        ),
    );
    std::fs::write(path, manifest).unwrap();
    let consumer = CONSUMER.replace(
        "argv = [\"/bin/cp\", jars[0], out],",
        "argv = [\"/bin/cat\"] + jars,\n        stdout = out,",
    );
    std::fs::write(workspace.root.path().join("consumer.star"), consumer).unwrap();
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
        b"root;winner;right;"
    );
    let state = server.state.lock().unwrap();
    assert!(state
        .requests
        .iter()
        .any(|(_, path)| path == "/repo/g/shared/1/shared-1.module"));
    assert!(state
        .requests
        .iter()
        .any(|(_, path)| path == "/repo/g/shared/2/shared-2.module"));
    assert!(!state
        .requests
        .iter()
        .any(|(_, path)| path == "/repo/g/shared/1/shared-1.jar"
            || path.starts_with("/repo/g/evicted/")));
}

#[tokio::test]
async fn repository_configurations_can_share_the_same_selected_variant() {
    for reverse in [false, true] {
        let server = Server::new().await;
        let pin = server.publish("fast", b"shared artifact");
        let workspace = Workspace::new(&server, &pin, None, false);
        workspace.enable_acquisition(&server, false);
        let path = workspace.root.path().join("struo.star");
        let mut manifest = std::fs::read_to_string(&path).unwrap()
            .replace("requirements = {\"compileClasspath\": [\"fast:lib:1\"]}", "requirements = {\"compileClasspath\": [\"fast:lib:1\"], \"otherClasspath\": [\"fast:lib:1\"]}")
            .replace("configuration_attributes = {\"compileClasspath\": {\"org.gradle.usage\": \"java-runtime\"}}", "configuration_attributes = {\"compileClasspath\": {\"org.gradle.usage\": \"java-runtime\"}, \"otherClasspath\": {\"org.gradle.usage\": \"java-runtime\"}}");
        if reverse {
            manifest = manifest.replace(
                "metadata_mode =",
                "configurations = [\"otherClasspath\", \"compileClasspath\"],\n    metadata_mode =",
            );
        }
        manifest += r"
load('consumer.star', 'aggregate', 'consume')
consume(name = 'other', deps = ['./deps.configuration.otherClasspath'])
aggregate(name = 'all', deps = ['./app', './other'])
";
        std::fs::write(path, manifest).unwrap();
        success(&workspace.command(&["build", "all"]).output().await.unwrap());
        for consumer in ["app", "other"] {
            assert_eq!(
                std::fs::read(
                    workspace
                        .root
                        .path()
                        .join(format!(".struo/out/{consumer}/result"))
                )
                .unwrap(),
                b"shared artifact"
            );
        }
    }
}

#[tokio::test]
async fn repository_metadata_rejects_remote_caches_without_conditional_creation() {
    let server = Server::new().await;
    let pin = server.publish("fast", b"verified");
    let workspace = Workspace::new(&server, &pin, None, true);
    workspace.enable_acquisition(&server, false);
    let output = workspace.command(&["build", "app"]).output().await.unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("atomic conditional creation"),
        "{output:?}"
    );
    assert!(!workspace.root.path().join(".struo/out/app/result").exists());
}

#[tokio::test]
async fn repository_metadata_restores_across_checkouts_from_a_conditional_store() {
    let server = Server::new().await;
    let pin = server.publish("fast", b"verified shared artifact");
    let store = tempfile::tempdir().unwrap();
    for cold in [false, true] {
        let workspace = Workspace::new(&server, &pin, None, false);
        workspace.enable_acquisition(&server, false);
        let path = workspace.root.path().join("struo.star");
        let mut manifest = std::fs::read_to_string(&path).unwrap();
        write!(manifest,
            "\ninfrastructure(name = 'shared', kind = 'object_store', url = 'file://{}')\nuse_infrastructure(cache = {{'provider': 'shared'}})\n",
            store.path().display()
        ).unwrap();
        std::fs::write(path, manifest).unwrap();
        if cold {
            let mut state = server.state.lock().unwrap();
            state.offline = true;
            state.requests.clear();
        }
        success(&workspace.command(&["build", "app"]).output().await.unwrap());
        assert_eq!(
            std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
            b"verified shared artifact"
        );
        if cold {
            assert!(
                server.state.lock().unwrap().requests.is_empty(),
                "cold checkout contacted the offline origin"
            );
        }
    }
    let local_only = Workspace::new(&server, &pin, None, false);
    local_only.enable_acquisition(&server, false);
    assert!(!local_only
        .command(&["build", "app"])
        .env("STRUO_CACHE_PROVIDER", "local")
        .output()
        .await
        .unwrap()
        .status
        .success());
    assert!(!local_only
        .root
        .path()
        .join(".struo/out/app/result")
        .exists());
}

#[tokio::test]
async fn repository_pom_acquisition_resolves_parent_and_imported_bom_without_fetching_their_jars() {
    let server = Server::new().await;
    let pin = server.publish("fast", b"root artifact");
    let workspace = Workspace::new(&server, &pin, None, false);
    workspace.enable_acquisition(&server, false);
    let path = workspace.root.path().join("struo.star");
    let manifest = std::fs::read_to_string(&path).unwrap().replace(
        "\"org.gradle.usage\": \"java-runtime\"",
        "\"org.gradle.usage\": \"java-runtime\", \"org.gradle.category\": \"library\", \"org.gradle.jvm.version\": 17, \"org.gradle.libraryelements\": \"jar\", \"org.gradle.dependency.bundling\": \"external\", \"org.gradle.jvm.environment\": \"standard-jvm\"",
    );
    std::fs::write(path, manifest).unwrap();
    let poms = [
        (
            "fast",
            "lib",
            "1",
            "<parent><groupId>g</groupId><artifactId>parent</artifactId><version>1</version></parent><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId></dependency></dependencies>",
        ),
        (
            "g",
            "parent",
            "1",
            "<packaging>pom</packaging><dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>bom</artifactId><version>1</version><type>pom</type><scope>import</scope></dependency></dependencies></dependencyManagement>",
        ),
        (
            "g",
            "bom",
            "1",
            "<packaging>pom</packaging><dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>2</version></dependency></dependencies></dependencyManagement>",
        ),
        ("g", "shared", "2", ""),
    ];
    let mut components = format!(
        "<component group=\"fast\" name=\"lib\" version=\"1\"><artifact name=\"lib-1.jar\"><sha256 value=\"{pin}\"/></artifact></component>"
    );
    for (group, name, version, model) in poms {
        let pom = format!(
            "<project><modelVersion>4.0.0</modelVersion><groupId>{group}</groupId><artifactId>{name}</artifactId><version>{version}</version>{model}</project>"
        );
        write!(components,
            "<component group=\"{group}\" name=\"{name}\" version=\"{version}\"><artifact name=\"{name}-{version}.pom\"><sha256 value=\"{}\"/></artifact></component>",
            hex::encode(Sha256::digest(pom.as_bytes()))
        ).unwrap();
        server.state.lock().unwrap().files.insert(
            format!("/repo/{group}/{name}/{version}/{name}-{version}.pom"),
            pom.into_bytes(),
        );
    }
    let shared = b"managed artifact";
    write!(components,
        "<component group=\"g\" name=\"shared\" version=\"2\"><artifact name=\"shared-2.jar\"><sha256 value=\"{}\"/></artifact></component>",
        hex::encode(Sha256::digest(shared))
    ).unwrap();
    server
        .state
        .lock()
        .unwrap()
        .files
        .insert("/repo/g/shared/2/shared-2.jar".into(), shared.to_vec());
    std::fs::write(
        workspace
            .root
            .path()
            .join("gradle/verification-metadata.xml"),
        format!(
            "<verification-metadata><components>{components}</components></verification-metadata>"
        ),
    )
    .unwrap();
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    assert_eq!(
        std::fs::read(workspace.root.path().join(".struo/out/app/result")).unwrap(),
        b"root artifact"
    );
    let state = server.state.lock().unwrap();
    assert!(state
        .requests
        .iter()
        .any(|(_, path)| path == "/repo/g/shared/2/shared-2.jar"));
    assert!(
        !state
            .requests
            .iter()
            .any(|(_, path)| std::path::Path::new(path)
                .extension()
                .is_some_and(|ext| ext == "module")
                || path.ends_with("parent-1.jar")
                || path.ends_with("bom-1.jar")),
        "{:?}",
        state.requests
    );
}

#[tokio::test]
async fn repository_lock_proposal_preserves_native_state_and_rejects_stale_selection_inputs() {
    let server = Server::new().await;
    let pin = server.publish("fast", b"verified");
    let workspace = Workspace::new(&server, &pin, None, false);
    workspace.enable_acquisition(&server, false);
    let lock_path = workspace.root.path().join("gradle.lockfile");
    let before = "unrelated:module:9=untouched\nempty=emptyConfiguration\n";
    std::fs::write(&lock_path, before).unwrap();
    let manifest_path = workspace.root.path().join("struo.star");
    let manifest = std::fs::read_to_string(&manifest_path).unwrap().replace(
        "metadata_mode =",
        "lock_proposal = True,\n    metadata_mode =",
    );
    std::fs::write(&manifest_path, &manifest).unwrap();
    success(
        &workspace
            .command(&["build", "deps.lock-update"])
            .output()
            .await
            .unwrap(),
    );
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), before);
    let root = workspace.root.path().join(".struo/out/deps.lock-update");
    let proposal = root.join("proposal.json");
    let args = [
        "edit",
        "sources",
        "--file",
        proposal.to_str().unwrap(),
        "--outputs",
        root.to_str().unwrap(),
    ];
    let mut check = args.to_vec();
    check.push("--check");
    success(&workspace.command(&check).output().await.unwrap());
    std::fs::write(&manifest_path, format!("{manifest}\n# concurrent edit\n")).unwrap();
    assert!(!workspace
        .command(&args)
        .output()
        .await
        .unwrap()
        .status
        .success());
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), before);
    std::fs::write(&manifest_path, manifest).unwrap();
    success(&workspace.command(&args).output().await.unwrap());
    let updated = std::fs::read_to_string(lock_path).unwrap();
    assert!(
        updated.contains("fast:lib:1=compileClasspath\n"),
        "{updated}"
    );
    assert!(
        updated.contains("unrelated:module:9=untouched\n"),
        "{updated}"
    );
    assert!(updated.contains("empty=emptyConfiguration\n"), "{updated}");
}

#[tokio::test]
async fn repository_lock_creation_requires_absence_and_explicit_apply() {
    let server = Server::new().await;
    let pin = server.publish("fast", b"verified");
    let workspace = Workspace::new(&server, &pin, None, false);
    workspace.enable_acquisition(&server, false);
    let lock_path = workspace.root.path().join("gradle.lockfile");
    std::fs::remove_file(&lock_path).unwrap();
    let manifest_path = workspace.root.path().join("struo.star");
    let manifest = std::fs::read_to_string(&manifest_path)
        .unwrap()
        .replace("\"gradle.lockfile\", ", "")
        .replace(
            "metadata_mode =",
            "lock_proposal = True,\n    metadata_mode =",
        );
    std::fs::write(&manifest_path, manifest).unwrap();
    success(
        &workspace
            .command(&["build", "deps.lock-update"])
            .output()
            .await
            .unwrap(),
    );
    assert!(!lock_path.exists());
    let root = workspace.root.path().join(".struo/out/deps.lock-update");
    let proposal = root.join("proposal.json");
    let args = [
        "edit",
        "sources",
        "--file",
        proposal.to_str().unwrap(),
        "--outputs",
        root.to_str().unwrap(),
    ];
    std::fs::write(&lock_path, "concurrent:module:9=compileClasspath\n").unwrap();
    assert!(!workspace
        .command(&args)
        .output()
        .await
        .unwrap()
        .status
        .success());
    assert_eq!(
        std::fs::read_to_string(&lock_path).unwrap(),
        "concurrent:module:9=compileClasspath\n"
    );
    std::fs::remove_file(&lock_path).unwrap();
    let mut check = args.to_vec();
    check.push("--check");
    success(&workspace.command(&check).output().await.unwrap());
    assert!(!lock_path.exists());
    success(&workspace.command(&args).output().await.unwrap());
    assert!(std::fs::read_to_string(&lock_path)
        .unwrap()
        .contains("fast:lib:1=compileClasspath\n"));
}

#[tokio::test]
async fn obsolete_lock_configurations_are_removed_only_by_guarded_explicit_apply() {
    let workspace = Workspace {
        root: tempfile::tempdir().unwrap(),
        home: tempfile::tempdir().unwrap(),
        memory_limit: "2GiB",
    };
    let lock = workspace.root.path().join("gradle.lockfile");
    let before = "g:old:1=obsolete\nempty=unused\n";
    std::fs::write(&lock, before).unwrap();
    let manifest_path = workspace.root.path().join("struo.star");
    let manifest = "gradle_dependencies(name = 'deps', srcs = ['gradle.lockfile'], lock_mode = 'update', lock_proposal = True, remove_configurations = ['obsolete'])\n";
    std::fs::write(&manifest_path, manifest).unwrap();
    success(
        &workspace
            .command(&["build", "deps.lock-update"])
            .output()
            .await
            .unwrap(),
    );
    assert_eq!(std::fs::read_to_string(&lock).unwrap(), before);
    let outputs = workspace.root.path().join(".struo/out/deps.lock-update");
    let proposal = outputs.join("proposal.json");
    let args = [
        "edit",
        "sources",
        "--file",
        proposal.to_str().unwrap(),
        "--outputs",
        outputs.to_str().unwrap(),
    ];
    success(&workspace.command(&args).output().await.unwrap());
    assert_eq!(
        std::fs::read_to_string(&lock)
            .unwrap()
            .lines()
            .filter(|line| !line.starts_with('#'))
            .collect::<Vec<_>>(),
        ["empty=unused"]
    );
    std::fs::write(
        &manifest_path,
        manifest.replace("['obsolete']", "['unused']"),
    )
    .unwrap();
    success(
        &workspace
            .command(&["build", "deps.lock-update"])
            .output()
            .await
            .unwrap(),
    );
    let mut check = args.to_vec();
    check.push("--check");
    success(&workspace.command(&check).output().await.unwrap());
    assert!(lock.exists());
    let last = std::fs::read_to_string(&lock).unwrap();
    std::fs::write(&lock, format!("{last}g:concurrent:2=new\n")).unwrap();
    assert!(!workspace
        .command(&args)
        .output()
        .await
        .unwrap()
        .status
        .success());
    assert!(std::fs::read_to_string(&lock)
        .unwrap()
        .contains("g:concurrent:2=new"));
    std::fs::write(&lock, last).unwrap();
    success(&workspace.command(&args).output().await.unwrap());
    assert!(!lock.exists());
}

#[tokio::test]
async fn verification_pins_and_lock_publish_together_without_implicit_trust_enrollment() {
    let server = Server::new().await;
    let pin = server.publish("fast", b"verified");
    let workspace = Workspace::new(&server, &pin, None, false);
    workspace.enable_acquisition(&server, false);
    let verification_path = workspace
        .root
        .path()
        .join("gradle/verification-metadata.xml");
    let before = std::fs::read_to_string(&verification_path)
        .unwrap()
        .replace(
            &format!("<artifact name=\"lib-1.jar\"><sha256 value=\"{pin}\"/></artifact>"),
            "",
        );
    std::fs::write(&verification_path, &before).unwrap();
    let lock_path = workspace.root.path().join("gradle.lockfile");
    let before_lock = std::fs::read_to_string(&lock_path).unwrap();
    let manifest_path = workspace.root.path().join("struo.star");
    let original_manifest = std::fs::read_to_string(&manifest_path).unwrap();
    std::fs::write(
        &manifest_path,
        original_manifest.replace(
            "metadata_mode =",
            "lock_proposal = True,\n    metadata_mode =",
        ),
    )
    .unwrap();
    assert!(!workspace
        .command(&["build", "deps.lock-update"])
        .output()
        .await
        .unwrap()
        .status
        .success());
    let manifest = original_manifest.replace("metadata_mode =", &format!("lock_proposal = True,\n    verification_additions = {{'fast:lib:1': {{'lib-1.jar': {{'sha256': '{pin}'}}}}}},\n    metadata_mode ="));
    std::fs::write(&manifest_path, manifest).unwrap();
    for (invalid, code) in [
        (before.replace("<verification-metadata>", "<verification-metadata><configuration><verify-metadata>false</verify-metadata><verify-metadata>true</verify-metadata></configuration>"), "gradle_verification_metadata_invalid"),
        (before.replace("<verification-metadata>", "<verification-metadata><configuration><verify-signatures>false</verify-signatures><verify-signatures>true</verify-signatures></configuration>"), "gradle_verification_metadata_invalid"),
        (before.replace("<verification-metadata>", "<verification-metadata><configuration><verify-metadata>false</verify-metadata></configuration><configuration><verify-metadata>true</verify-metadata></configuration>"), "gradle_verification_metadata_invalid"),
        (before.replace("</component>", &format!("<artifact name=\"lib-1.jar\"><sha256 value=\"{}\"/></artifact></component>", pin.to_uppercase())), "gradle_checksum_policy_unsupported"),
    ] {
        std::fs::write(&verification_path, &invalid).unwrap();
        let output = workspace.command(&["build", "deps.lock-update"]).output().await.unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(code), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(std::fs::read_to_string(&verification_path).unwrap(), invalid);
        assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), before_lock);
    }
    std::fs::write(&verification_path, &before).unwrap();
    success(
        &workspace
            .command(&["build", "deps.lock-update"])
            .output()
            .await
            .unwrap(),
    );
    assert_eq!(std::fs::read_to_string(&verification_path).unwrap(), before);
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), before_lock);
    let outputs = workspace.root.path().join(".struo/out/deps.lock-update");
    let proposal = outputs.join("proposal.json");
    let args = [
        "edit",
        "sources",
        "--file",
        proposal.to_str().unwrap(),
        "--outputs",
        outputs.to_str().unwrap(),
    ];
    std::fs::write(
        &verification_path,
        format!("{before}\n<!-- concurrent trust edit -->"),
    )
    .unwrap();
    assert!(!workspace
        .command(&args)
        .output()
        .await
        .unwrap()
        .status
        .success());
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), before_lock);
    std::fs::write(&verification_path, &before).unwrap();
    let mut check = args.to_vec();
    check.push("--check");
    success(&workspace.command(&check).output().await.unwrap());
    assert_eq!(std::fs::read_to_string(&verification_path).unwrap(), before);
    success(&workspace.command(&args).output().await.unwrap());
    assert!(std::fs::read_to_string(&verification_path)
        .unwrap()
        .contains(&pin));
    assert!(std::fs::read_to_string(&lock_path)
        .unwrap()
        .contains("fast:lib:1=compileClasspath"));
}

#[tokio::test]
async fn verification_creation_guards_absence_before_joint_lock_publication() {
    let server = Server::new().await;
    let pin = server.publish("fast", b"verified");
    let workspace = Workspace::new(&server, &pin, None, false);
    workspace.enable_acquisition(&server, false);
    let verification_path = workspace
        .root
        .path()
        .join("gradle/verification-metadata.xml");
    std::fs::remove_file(&verification_path).unwrap();
    let lock_path = workspace.root.path().join("gradle.lockfile");
    let before_lock = std::fs::read_to_string(&lock_path).unwrap();
    let additions = {
        let state = server.state.lock().unwrap();
        ["pom", "module", "jar"]
            .map(|extension| {
                let filename = format!("lib-1.{extension}");
                let bytes = &state.files[&format!("/repo/fast/lib/1/{filename}")];
                format!(
                    "'{filename}': {{'sha256': '{}'}}",
                    hex::encode(Sha256::digest(bytes))
                )
            })
            .join(", ")
    };
    let manifest_path = workspace.root.path().join("struo.star");
    let manifest = std::fs::read_to_string(&manifest_path).unwrap()
        .replace(", \"gradle/verification-metadata.xml\"", "")
        .replace("metadata_mode =", &format!("lock_proposal = True,\n    verification_additions = {{'fast:lib:1': {{{additions}}}}},\n    metadata_mode ="));
    std::fs::write(&manifest_path, manifest).unwrap();
    success(
        &workspace
            .command(&["build", "deps.lock-update"])
            .output()
            .await
            .unwrap(),
    );
    assert!(!verification_path.exists());
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), before_lock);
    let outputs = workspace.root.path().join(".struo/out/deps.lock-update");
    let proposal = outputs.join("proposal.json");
    let args = [
        "edit",
        "sources",
        "--file",
        proposal.to_str().unwrap(),
        "--outputs",
        outputs.to_str().unwrap(),
    ];
    std::fs::write(
        &verification_path,
        "concurrent native verification creation",
    )
    .unwrap();
    assert!(!workspace
        .command(&args)
        .output()
        .await
        .unwrap()
        .status
        .success());
    assert_eq!(
        std::fs::read_to_string(&verification_path).unwrap(),
        "concurrent native verification creation"
    );
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), before_lock);
    std::fs::remove_file(&verification_path).unwrap();
    let mut check = args.to_vec();
    check.push("--check");
    success(&workspace.command(&check).output().await.unwrap());
    assert!(!verification_path.exists());
    success(&workspace.command(&args).output().await.unwrap());
    let source = std::fs::read_to_string(&verification_path).unwrap();
    assert!(source.contains(&pin));
    assert!(source.contains("lib-1.pom"));
    assert!(source.contains("lib-1.module"));
    assert!(std::fs::read_to_string(&lock_path)
        .unwrap()
        .contains("fast:lib:1=compileClasspath"));
}

#[tokio::test]
async fn repository_cache_only_reuses_observations_but_never_refreshes_on_a_miss() {
    let server = Server::new().await;
    let pin = server.publish("fast", b"verified");
    let workspace = Workspace::new(&server, &pin, None, false);
    workspace.enable_acquisition(&server, false);
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    let path = workspace.root.path().join("struo.star");
    let manifest = std::fs::read_to_string(&path).unwrap().replace(
        "metadata_mode =",
        "metadata_cache_only = True,\n    metadata_mode =",
    );
    std::fs::write(&path, &manifest).unwrap();
    {
        let mut state = server.state.lock().unwrap();
        state.offline = true;
        state.requests.clear();
    }
    success(&workspace.command(&["build", "app"]).output().await.unwrap());
    assert!(server.state.lock().unwrap().requests.is_empty());
    let refreshed = manifest.replace("fixture-v1", "fixture-v2");
    std::fs::write(&path, &refreshed).unwrap();
    assert!(!workspace
        .command(&["build", "app"])
        .output()
        .await
        .unwrap()
        .status
        .success());
    assert!(server.state.lock().unwrap().requests.is_empty());
    std::fs::write(
        &path,
        refreshed.replace("metadata_cache_only = True", "metadata_cache_only = False"),
    )
    .unwrap();
    assert!(!workspace
        .command(&["build", "app"])
        .output()
        .await
        .unwrap()
        .status
        .success());
    assert!(!server.state.lock().unwrap().requests.is_empty());
}
