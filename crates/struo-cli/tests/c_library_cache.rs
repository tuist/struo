#![cfg(unix)]

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

fn write_manifest(root: &Path, archive_policy: &str) {
    let runs = root.join("archive-runs");
    fs::write(
        root.join("struo.star"),
        format!(
            r#"c_library(
    name = "mixed",
    srcs = ["*.c", "*.cpp"],
    hdrs = ["value.h"],
    copts = ["-g0"],
    env = {{"ARCHIVE_RUNS": "{}"}},
    {archive_policy}
)
"#,
            runs.display()
        ),
    )
    .unwrap();
}

fn assert_library(root: &Path, archive: &Path, expected: i32) {
    let executable = root.join("probe");
    assert!(Command::new("c++")
        .arg(root.join("probe.cc"))
        .arg(archive)
        .arg("-o")
        .arg(&executable)
        .status()
        .unwrap()
        .success());
    assert_eq!(
        Command::new(executable).status().unwrap().code(),
        Some(expected)
    );
}

fn assert_build(root: &Path, path: &OsStr) {
    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .current_dir(root)
        .args(["build", "mixed", "--format", "json"])
        .env("PATH", path)
        .env("HOME", root.join("home"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .env("STRUO_CHANGE_TRACKER", "0")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn c_archive_follows_object_bytes_not_compile_keys() {
    let real_ar = Command::new("sh")
        .args(["-c", "command -v ar"])
        .output()
        .unwrap();
    if !real_ar.status.success()
        || ["cc", "c++"].iter().any(|tool| {
            !Command::new(tool)
                .arg("--version")
                .output()
                .is_ok_and(|out| out.status.success())
        })
    {
        return;
    }
    let real_ar = std::str::from_utf8(&real_ar.stdout).unwrap().trim();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let archiver = root.join("ar");
    let runs = root.join("archive-runs");
    fs::write(
        &archiver,
        format!("#!/bin/sh\nprintf 'archive\n' >> \"$ARCHIVE_RUNS\"\nexec \"{real_ar}\" \"$@\"\n"),
    )
    .unwrap();
    fs::set_permissions(&archiver, fs::Permissions::from_mode(0o755)).unwrap();
    write_manifest(root, "deterministic_archive = True");
    let path = std::env::join_paths(
        std::iter::once(root.to_path_buf())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let c = root.join("c.c");
    let cpp = root.join("cpp.cpp");
    let header = root.join("value.h");
    let archive = root.join(".struo/out/mixed/libmixed.a");
    let c_source = "#include \"value.h\"\nint from_c(void) { return VALUE; }\n";
    fs::write(&c, c_source).unwrap();
    fs::write(&cpp, "extern \"C\" int from_cpp() { return 5; }\n").unwrap();
    fs::write(&header, "#define VALUE 7\n").unwrap();
    fs::write(
        root.join("probe.cc"),
        "extern \"C\" int from_c(), from_cpp();\nint main() { return from_c() + from_cpp(); }\n",
    )
    .unwrap();

    let build = || assert_build(root, &path);
    let archive_runs = || fs::read_to_string(&runs).unwrap().lines().count();

    build();
    assert_eq!(archive_runs(), 1);
    assert_library(root, &archive, 12);

    fs::write(&c, format!("{c_source}/* comment-only edit */\n")).unwrap();
    fs::remove_file(&archive).unwrap();
    build();
    assert_eq!(
        archive_runs(),
        1,
        "byte-identical objects must reuse the archive"
    );
    assert_library(root, &archive, 12);

    let mtime = fs::metadata(&header).unwrap().modified().unwrap();
    fs::write(&header, "#define VALUE 8\n").unwrap();
    fs::File::open(&header)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(mtime))
        .unwrap();
    build();
    assert_eq!(
        archive_runs(),
        2,
        "changed object bytes must rebuild the archive"
    );
    assert_library(root, &archive, 13);

    fs::remove_file(&cpp).unwrap();
    build();
    assert_eq!(archive_runs(), 3);
    let members = Command::new("ar").arg("t").arg(&archive).output().unwrap();
    assert!(members.status.success());
    let members = String::from_utf8(members.stdout).unwrap();
    assert!(members.contains("c.c.o"));
    assert!(!members.contains("cpp.cpp.o"));

    fs::write(
        &archiver,
        format!("#!/bin/sh\n/bin/cat c.c > provenance\nexec \"{real_ar}\" \"$@\"\n"),
    )
    .unwrap();
    write_manifest(root, "");
    build();
    let edited = format!("{c_source}/* custom archiver sees this edit */\n");
    fs::write(&c, &edited).unwrap();
    build();
    assert_eq!(fs::read_to_string(root.join("provenance")).unwrap(), edited);
}
