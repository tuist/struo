use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use base64::Engine as _;
use sha2::Digest as _;

pub fn archive(directory: &Path, destination: &Path) -> String {
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut tar = tar::Builder::new(gzip);
    let mut entries = walkdir::WalkDir::new(directory)
        .into_iter()
        .map(Result::unwrap)
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| a.path().cmp(b.path()));
    for entry in entries {
        let relative = entry.path().strip_prefix(directory).unwrap();
        if entry.file_type().is_file() {
            let contents = std::fs::read(entry.path()).unwrap();
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(
                if std::fs::metadata(entry.path())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o111
                    == 0
                {
                    0o644
                } else {
                    0o755
                },
            );
            header.set_cksum();
            tar.append_data(
                &mut header,
                Path::new("package").join(relative),
                contents.as_slice(),
            )
            .unwrap();
        }
    }
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    let integrity = format!(
        "sha512-{}",
        base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(&bytes))
    );
    std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
    std::fs::write(destination, bytes).unwrap();
    integrity
}

pub fn seal_npm_tree(root: &Path) {
    let mut packages = serde_json::Map::new();
    let mut dependencies = serde_json::Map::new();
    let modules = root.join("node_modules");
    let mut manifests = walkdir::WalkDir::new(&modules)
        .into_iter()
        .map(Result::unwrap)
        .filter(|entry| entry.file_name() == "package.json")
        .map(walkdir::DirEntry::into_path)
        .collect::<Vec<_>>();
    manifests.sort();
    for (index, manifest) in manifests.iter().enumerate() {
        let directory = manifest.parent().unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(manifest).unwrap()).unwrap();
        let relative = directory.strip_prefix(root).unwrap().to_str().unwrap();
        let archive_path = format!("archives/package-{index}.tgz");
        let integrity = archive(directory, &root.join(&archive_path));
        let mut entry = value.as_object().unwrap().clone();
        entry.insert("resolved".into(), format!("file:{archive_path}").into());
        entry.insert("integrity".into(), integrity.into());
        if ["preinstall", "install", "postinstall"].iter().any(|hook| {
            value["scripts"][*hook]
                .as_str()
                .is_some_and(|script| !script.is_empty())
        }) {
            entry.insert("hasInstallScript".into(), true.into());
        }
        packages.insert(relative.into(), entry.into());
        if !relative
            .trim_start_matches("node_modules/")
            .contains("/node_modules/")
        {
            dependencies.insert(
                value["name"].as_str().unwrap().into(),
                value["version"].clone(),
            );
        }
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("package.json")).unwrap()).unwrap();
    manifest["dependencies"] = dependencies.into();
    packages.insert(String::new(), manifest.clone());
    std::fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    std::fs::write(
        root.join("package-lock.json"),
        serde_json::json!({"lockfileVersion":3,"packages":packages}).to_string(),
    )
    .unwrap();
    std::fs::remove_dir_all(modules).unwrap();
}
