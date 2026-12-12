#![cfg(unix)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[test]
#[allow(clippy::too_many_lines)]
fn mix_metadata_retains_generations_rotates_trust_and_repairs_failed_authentication() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let fixture = Command::new("elixir")
        .args(["-e", r##"
Mix.start()
Mix.Local.append_archives()
[root] = System.argv()
keys = for index <- 1..2 do
  private = :public_key.generate_key({:rsa, 2048, 65537})
  public = {:RSAPublicKey, elem(private, 2), elem(private, 3)}
  for version <- ["1.0.0", "2.0.0", "3.0.0"] do
    release = %{version: version, inner_checksum: :binary.copy(<<index>>, 32), outer_checksum: :binary.copy(<<index + 1>>, 32), dependencies: []}
    record = :mix_hex_registry.build_package(%{repository: "hexpm", name: "fixture", releases: [release]}, private)
    File.write!(Path.join(root, "#{index}-#{version}.record"), record)
  end
  :public_key.pem_encode([:public_key.pem_entry_encode(:RSAPublicKey, public)])
end
File.write!(Path.join(root, "keys.json"), :json.encode(keys))
"##, "--"])
        .arg(root.path()).output().unwrap();
    assert!(
        fixture.status.success(),
        "{}",
        String::from_utf8_lossy(&fixture.stderr)
    );
    let keys: Vec<String> =
        serde_json::from_slice(&std::fs::read(root.path().join("keys.json")).unwrap()).unwrap();
    let body = Arc::new(Mutex::new(
        std::fs::read(root.path().join("1-1.0.0.record")).unwrap(),
    ));
    let requests = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicBool::new(false));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let server_body = body.clone();
    let server_requests = requests.clone();
    let server_finished = finished.clone();
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !server_finished.load(Ordering::Acquire) && Instant::now() < deadline {
            let (mut stream, _) = match listener.accept() {
                Ok(connection) => connection,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(error) => panic!("registry accept failed: {error}"),
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = [0; 4096];
            if stream.read(&mut request).unwrap() == 0 {
                continue;
            }
            server_requests.fetch_add(1, Ordering::AcqRel);
            let bytes = server_body.lock().unwrap().clone();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            stream.write_all(&bytes).unwrap();
        }
    });
    let build = |target: &str, generation: &str, key: &str| {
        std::fs::write(root.path().join("struo.toml"), format!(
            "[[target]]\nname = {target:?}\nkind = \"mix_hex_metadata\"\n[target.attrs]\npackage = \"fixture\"\nurl = \"http://{address}\"\npublic_key = {key:?}\nrefresh_identity = {generation:?}\n"
        )).unwrap();
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(root.path())
            .args(["build", target])
            .env("XDG_CACHE_HOME", cache.path().join("cache"))
            .env("XDG_STATE_HOME", cache.path().join("state"))
            .env("STRUO_CHANGE_TRACKER", "0")
            .env("STRUO_CACHE_PROVIDER", "local")
            .output()
            .unwrap()
    };
    let expect_version = |target: &str, version: &str| {
        let metadata: serde_json::Value = serde_json::from_slice(
            &std::fs::read(
                root.path()
                    .join(format!(".struo/out/{target}/metadata.json")),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            metadata["hexpm/fixture"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            [version]
        );
    };
    let first = build("registry", "initial", &keys[0]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    expect_version("registry", "1.0.0");
    assert_eq!(requests.load(Ordering::Acquire), 1);

    *body.lock().unwrap() = std::fs::read(root.path().join("1-2.0.0.record")).unwrap();
    let retained = build("registry", "initial", &keys[0]);
    assert!(
        retained.status.success(),
        "{}",
        String::from_utf8_lossy(&retained.stderr)
    );
    expect_version("registry", "1.0.0");
    assert_eq!(requests.load(Ordering::Acquire), 1);

    let refreshed = build("registry", "second", &keys[0]);
    assert!(
        refreshed.status.success(),
        "{}",
        String::from_utf8_lossy(&refreshed.stderr)
    );
    expect_version("registry", "2.0.0");
    assert_eq!(requests.load(Ordering::Acquire), 2);

    *body.lock().unwrap() = std::fs::read(root.path().join("2-3.0.0.record")).unwrap();
    let rejected = build("registry", "bad", &keys[0]);
    assert!(!rejected.status.success(), "wrong signature accepted");
    let diagnostic = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        diagnostic.contains("metadata_refresh") && diagnostic.contains("signature"),
        "{diagnostic}"
    );
    assert_eq!(requests.load(Ordering::Acquire), 3);

    *body.lock().unwrap() = std::fs::read(root.path().join("1-2.0.0.record")).unwrap();
    let still_rejected = build("registry", "bad", &keys[0]);
    assert!(
        !still_rejected.status.success(),
        "failed generation silently refreshed"
    );
    assert_eq!(requests.load(Ordering::Acquire), 3);
    let recovered = build("registry", "recovered", &keys[0]);
    assert!(
        recovered.status.success(),
        "{}",
        String::from_utf8_lossy(&recovered.stderr)
    );
    expect_version("registry", "2.0.0");
    assert_eq!(requests.load(Ordering::Acquire), 4);

    *body.lock().unwrap() = std::fs::read(root.path().join("2-3.0.0.record")).unwrap();
    let rotated = build("registry", "recovered", &keys[1]);
    assert!(
        rotated.status.success(),
        "{}",
        String::from_utf8_lossy(&rotated.stderr)
    );
    expect_version("registry", "3.0.0");
    assert_eq!(requests.load(Ordering::Acquire), 5);

    *body.lock().unwrap() = std::fs::read(root.path().join("1-2.0.0.record")).unwrap();
    let renamed = build("registry-copy", "initial", &keys[0]);
    assert!(
        renamed.status.success(),
        "{}",
        String::from_utf8_lossy(&renamed.stderr)
    );
    expect_version("registry-copy", "1.0.0");
    assert_eq!(requests.load(Ordering::Acquire), 5);
    finished.store(true, Ordering::Release);
    server.join().unwrap();
}
