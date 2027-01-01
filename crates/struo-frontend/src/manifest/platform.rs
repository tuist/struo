pub(super) fn select_tokens_for(os: &str, arch: &str) -> Vec<String> {
    match (os, arch) {
        ("macos", "aarch64") => vec!["macos-arm64", "macos-aarch64", "macos", "arm64", "aarch64"],
        ("macos", "x86_64") => vec!["macos-x86_64", "macos", "x86_64"],
        ("linux", "aarch64") => vec!["linux-arm64", "linux-aarch64", "linux", "arm64", "aarch64"],
        ("linux", "x86_64") => vec!["linux-x86_64", "linux", "x86_64"],
        ("windows", "aarch64") => vec![
            "windows-arm64",
            "windows-aarch64",
            "windows",
            "arm64",
            "aarch64",
        ],
        ("windows", "x86_64") => vec!["windows-x86_64", "windows", "x86_64"],
        ("macos", _) => vec!["macos"],
        ("linux", _) => vec!["linux"],
        ("windows", _) => vec!["windows"],
        _ => Vec::new(),
    }
    .into_iter()
    .map(str::to_string)
    .collect()
}

pub(super) fn normalize_os(value: &str) -> String {
    match value {
        "darwin" | "mac" | "macosx" => "macos".to_string(),
        other => other.to_string(),
    }
}

pub(super) fn normalize_arch(value: &str) -> String {
    match value {
        "arm64" => "aarch64".to_string(),
        "amd64" => "x86_64".to_string(),
        other => other.to_string(),
    }
}
