use super::*;

/// The file chosen for each of `platforms`, or the diagnostic message.
fn select(names: &str, platforms: &str, patterns: &str, known: &str) -> Result<String, String> {
    let words =
        |text: &str| serde_json::to_string(&text.split_whitespace().collect::<Vec<_>>()).unwrap();
    let (names, platforms, known) = (words(names), words(platforms), words(known));
    eval_prelude_source_to_repr(format!(
        "{}\nchosen = _select_release_assets({names}, {platforms}, {patterns}, {known})\nresult = \" \".join([platform + \"=\" + choice[\"name\"] for platform, choice in chosen.items()])",
        all_prelude_source()
    ))
}

const PROTOC: &str = "protobuf-37.1.bazel.tar.gz protobuf-37.1.zip protoc-37.1-linux-aarch_64.zip protoc-37.1-linux-ppcle_64.zip protoc-37.1-linux-x86_32.zip protoc-37.1-linux-x86_64.zip protoc-37.1-osx-aarch_64.zip protoc-37.1-osx-universal_binary.zip protoc-37.1-win32.zip protoc-37.1-win64.zip tool_integrity.bzl";
const BAT: &str = "bat-v0.27.0-aarch64-unknown-linux-gnu.tar.gz bat-v0.27.0-aarch64-unknown-linux-musl.tar.gz bat-v0.27.0-arm-unknown-linux-gnueabihf.tar.gz bat-v0.27.0-i686-pc-windows-msvc.zip bat-v0.27.0-x86_64-apple-darwin.tar.gz bat-v0.27.0-x86_64-pc-windows-gnu.zip bat-v0.27.0-x86_64-pc-windows-msvc.zip bat-v0.27.0-x86_64-unknown-linux-gnu.tar.gz bat-v0.27.0-x86_64-unknown-linux-musl.tar.gz bat_0.27.0_amd64.deb";
const JQ: &str = "jq-1.8.2.tar.gz jq-linux-amd64 jq-linux-arm64 jq-linux-armhf jq-linux-i386 jq-linux64 jq-macos-arm64 jq-osx-amd64 jq-win64.exe jq-windows-amd64.exe jq-windows-i386.exe sha256sum.txt";

#[test]
fn a_release_file_is_chosen_by_the_platform_in_its_name() {
    for (names, known, expected) in [
        // `win32` is not a 64-bit build, and `universal_binary` runs on Intel.
        (PROTOC, "protobuf protoc 37 1", "linux-arm64=protoc-37.1-linux-aarch_64.zip linux-x86_64=protoc-37.1-linux-x86_64.zip macos-arm64=protoc-37.1-osx-aarch_64.zip macos-x86_64=protoc-37.1-osx-universal_binary.zip windows-x86_64=protoc-37.1-win64.zip"),
        // glibc and MSVC builds come before musl and MinGW ones, packages for
        // a system's own installer never count, and ARM macOS has no build.
        (BAT, "bat v0 27 0", "linux-arm64=bat-v0.27.0-aarch64-unknown-linux-gnu.tar.gz linux-x86_64=bat-v0.27.0-x86_64-unknown-linux-gnu.tar.gz macos-x86_64=bat-v0.27.0-x86_64-apple-darwin.tar.gz windows-x86_64=bat-v0.27.0-x86_64-pc-windows-msvc.zip"),
        // Plain programs, where an exact architecture beats `linux64`.
        (JQ, "jq 1 8 2", "linux-arm64=jq-linux-arm64 linux-x86_64=jq-linux-amd64 macos-arm64=jq-macos-arm64 macos-x86_64=jq-osx-amd64 windows-x86_64=jq-windows-amd64.exe"),
    ] {
        let chosen = select(
            names,
            "linux-arm64 linux-x86_64 macos-arm64 macos-x86_64 windows-arm64 windows-x86_64",
            "{}",
            known,
        );
        assert_eq!(chosen.unwrap(), expected);
    }
}

#[test]
fn a_file_for_every_system_counts_only_when_no_file_names_one() {
    assert_eq!(
        select(
            "detekt-cli-1.23.8.zip detekt-cli-1.23.8.zip.asc",
            "linux-arm64 windows-x86_64",
            "{}",
            "detekt cli 1 23 8"
        )
        .unwrap(),
        "linux-arm64=detekt-cli-1.23.8.zip windows-x86_64=detekt-cli-1.23.8.zip"
    );
    assert_eq!(
        select(
            "lint-1.0.zip lint-1.0-linux-x86_64.zip",
            "linux-x86_64 macos-arm64",
            "{}",
            "lint 1 0"
        )
        .unwrap(),
        "linux-x86_64=lint-1.0-linux-x86_64.zip"
    );
}

#[test]
fn files_that_differ_in_more_than_the_platform_need_a_pattern() {
    let names = "py-3.13-linux-x86_64-debug.tar.gz py-3.13-linux-x86_64-stripped.tar.gz py-3.14-linux-x86_64-stripped.tar.gz";
    let error = select(names, "linux-x86_64", "{}", "py").unwrap_err();
    assert!(error.contains("several files for linux-x86_64"), "{error}");
    assert_eq!(
        select(
            names,
            "linux-x86_64",
            r#"{"*": "py-3.14-*-stripped.tar.gz"}"#,
            "py"
        )
        .unwrap(),
        "linux-x86_64=py-3.14-linux-x86_64-stripped.tar.gz"
    );
    let error = select(
        names,
        "linux-x86_64",
        r#"{"linux-x86_64": "py-*-stripped.tar.gz"}"#,
        "py",
    )
    .unwrap_err();
    assert!(error.contains("matches 2 files"), "{error}");
}

#[test]
fn an_archive_layout_finds_each_program() {
    let layout = |entries: &str, name: &str, os: &str| {
        eval_prelude_source_to_repr(format!(
            "{}\nlayout = _release_layout({entries}, [{name:?}], {os:?}, [])\nresult = repr(layout)",
            all_prelude_source()
        ))
        .unwrap()
    };
    // A wrapping directory goes, `bin` stays, and a program named after its
    // platform is found when none has the exact name.
    for (entries, name, os, expected) in [
        (
            r#"["gh_2/LICENSE", "gh_2/bin/gh", "gh_2/share/gh"]"#,
            "gh",
            "linux",
            r#"{"strip_components": 1, "executables": ["bin/gh"]}"#,
        ),
        (
            r#"["bin/gh.exe"]"#,
            "gh",
            "windows",
            r#"{"strip_components": 0, "executables": ["bin/gh.exe"]}"#,
        ),
        (
            r#"["yq_linux_amd64", "install-man-page.sh"]"#,
            "yq",
            "linux",
            r#"{"strip_components": 0, "executables": ["yq_linux_amd64"]}"#,
        ),
        // An archive for every system has a shell script next to these.
        (
            r#"["m-3/bin/mvn", "m-3/bin/mvn.cmd"]"#,
            "mvn",
            "windows",
            r#"{"strip_components": 1, "executables": ["bin/mvn.cmd"]}"#,
        ),
        (
            r#"["README.md"]"#,
            "yq",
            "linux",
            r#"{"missing": "yq", "paths": ["README.md"]}"#,
        ),
    ] {
        assert_eq!(layout(entries, name, os), expected);
    }
}

#[test]
fn a_download_link_that_cannot_work_is_refused_before_locking() {
    let spec = |version: &str, urls: &str| {
        eval_prelude_source_to_repr(format!(
            "{}\nspec = _http_release_spec({{\"label\": {{\"name\": \"tool\"}}, \"attr\": {{\"version\": {version:?}, \"urls\": {urls}}}}})\nresult = \" \".join([platform + \"=\" + file[\"url\"] for platform, file in spec[\"files\"].items() if platform != \"windows-arm64\"])",
            all_prelude_source()
        ))
    };
    // A platform's own address wins over the one for every system.
    assert_eq!(
        spec(
            "2",
            r#"{"macos-arm64": "https://a.dev/{version}/mac.zip", "*": "https://a.dev/{version}/any.zip"}"#
        )
        .unwrap(),
        "linux-arm64=https://a.dev/2/any.zip linux-x86_64=https://a.dev/2/any.zip macos-arm64=https://a.dev/2/mac.zip macos-x86_64=https://a.dev/2/any.zip windows-x86_64=https://a.dev/2/any.zip"
    );
    for (version, urls, message) in [
        ("latest", r#"{"*": "https://a.dev/t"}"#, "is not a version"),
        ("2", "{}", "has no address"),
        (
            "2",
            r#"{"linux-x64": "https://a.dev/t"}"#,
            "Unknown platform `linux-x64`",
        ),
        ("2", r#"{"*": "https://a.dev/{os}/t"}"#, "is not an address"),
        ("2", r#"{"*": "ftp://a.dev/t"}"#, "is not an address"),
        (
            "2",
            r#"{"macos-arm64": "https://a.dev/t.dmg"}"#,
            "cannot unpack `t.dmg`",
        ),
    ] {
        let error = spec(version, urls).unwrap_err();
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn a_published_checksum_is_found_in_each_common_format() {
    let (one, two) = ("a".repeat(64), "B".repeat(64));
    let long = "c".repeat(128);
    let find = |text: &str| {
        eval_prelude_source_to_repr(format!(
            "{}\nresult = _json_encode(_published_checksum({text:?}, \"https://a.dev/SUMS\", \"https://a.dev/linux/arm64/t.zip\", \"t.zip\"))",
            all_prelude_source()
        ))
    };
    let sha256 = |hex: &str| format!(r#"{{"sha256":"{}"}}"#, hex.to_lowercase());
    for (text, expected) in [
        (format!("{one}\n"), sha256(&one)),
        (format!("{one}  -\n"), sha256(&one)),
        (long.clone(), format!(r#"{{"sha512":"{long}"}}"#)),
        // The name has to match in full.
        (
            format!("{one}  t.zip.sig\r\n{two} *./t.zip\r\n"),
            sha256(&two),
        ),
        (
            format!("SHA256 (other.zip) = {one}\nSHA256 (t.zip) = {two}\n"),
            sha256(&two),
        ),
        (
            format!("{one}  linux/amd64/t.zip\n{two}  linux/arm64/t.zip\n"),
            sha256(&two),
        ),
    ] {
        assert_eq!(find(&text).unwrap().replace(' ', ""), expected, "{text}");
    }
    for (text, message) in [
        (format!("{one}  other.zip\n"), "This one names: other.zip"),
        ("<html>not found</html>".to_owned(), "has no SHA-256"),
        (
            format!("{one}  a/t.zip\n{two}  b/t.zip\n"),
            "several checksums",
        ),
    ] {
        let error = find(&text).unwrap_err();
        assert!(error.contains(message), "{error}");
    }
}
