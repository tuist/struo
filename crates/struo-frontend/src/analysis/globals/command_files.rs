use std::collections::BTreeMap;
use std::io::Write;

use anyhow::{ensure, Context, Result};

const ROOT: &str = "{{struo.command_files}}";

pub(in crate::analysis) fn validate(files: &BTreeMap<String, String>) -> Result<()> {
    ensure!(
        files.len() <= 4096,
        "private command files exceed 4096 entries"
    );
    let mut bytes = 0usize;
    for (name, contents) in files {
        bytes = bytes
            .saturating_add(name.len())
            .saturating_add(contents.len());
        ensure!(
            bytes <= 16 * 1024 * 1024,
            "private command files exceed 16 MiB"
        );
        let path = struo_foundation::WorkspacePath::try_from(name.as_str())?;
        ensure!(
            !name.is_empty() && path.as_str() == name,
            "private command file must name a canonical relative file path"
        );
    }
    Ok(())
}

pub(in crate::analysis) fn with_files<T>(
    files: &BTreeMap<String, String>,
    argv: &[String],
    env: &BTreeMap<String, String>,
    run: impl FnOnce(&[String], &BTreeMap<String, String>) -> Result<T>,
) -> Result<T> {
    if files.is_empty() && !env.values().chain(argv).any(|value| value.contains(ROOT)) {
        return run(argv, env);
    }
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let root = builder.tempdir()?;
    let canonical = root.path().canonicalize()?;
    let root_text = canonical
        .to_str()
        .context("private command file root must be UTF-8")?;
    for (name, contents) in files {
        let path = canonical.join(name);
        std::fs::create_dir_all(path.parent().unwrap())?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)?.write_all(contents.as_bytes())?;
    }
    let env = env
        .iter()
        .map(|(key, value)| (key.clone(), value.replace(ROOT, root_text)))
        .collect();
    let argv = argv
        .iter()
        .map(|arg| arg.replace(ROOT, root_text))
        .collect::<Vec<_>>();
    let result = run(&argv, &env);
    drop(root);
    result
}
