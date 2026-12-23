//! Turns a tool's resolved executable and the subpaths its toolchain kind
//! exposes into read-only sandbox paths. Nothing here names a toolchain: the
//! kind declares `expose` in Starlark, and this only follows the files.

use std::io;
use std::path::{Path, PathBuf};

/// Install roots shared by unrelated software. Exposing a subpath of one,
/// such as `/usr/local/lib`, would show every other tool installed there.
const SHARED_ROOTS: &[&str] = &["/", "/usr/local", "/opt", "/opt/homebrew", "/opt/local"];

/// The paths a sandbox needs to run `executable`, a tool resolved from the
/// host `PATH` or a `toolchain(...)` root.
///
/// The executable is resolved through symbolic links to its real file. Its
/// install root is the directory above the one holding it, such as the
/// sysroot for `<sysroot>/bin/rustc`. With an empty `expose`, only the
/// executable is returned. Otherwise each existing subpath of the install
/// root is returned, and one that resolves outside the root is refused.
///
/// A tool installed under a system path the sandbox already shows, such as
/// `/usr/bin`, needs nothing more. A tool whose install root is shared by
/// unrelated software, such as `/usr/local`, is refused when it exposes
/// subpaths, with a repair.
pub fn toolchain_sandbox_paths(executable: &Path, expose: &[String]) -> io::Result<Vec<PathBuf>> {
    let real = executable.canonicalize()?;
    if visible_system_path(&real) {
        return Ok(Vec::new());
    }
    // A link to a binary with another name, such as a version manager's
    // shim, runs a multiplexer that picks the tool from user configuration.
    // Its directory is the manager's, not the tool's install root.
    if real.file_name() != executable.file_name() {
        return Err(refused(format!(
            "`{}` is a shim for `{}`; resolve it to the tool's real executable first",
            executable.display(),
            real.display()
        )));
    }
    if expose.is_empty() {
        return Ok(vec![real]);
    }
    let root = real
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| refused(format!("`{}` has no install root", real.display())))?;
    if SHARED_ROOTS.iter().any(|shared| root == Path::new(shared)) {
        return Err(refused(format!(
            "`{}` is installed in `{}`, which other software shares; install the tool in its own directory or declare it as a `toolchain(...)` root",
            executable.display(),
            root.display()
        )));
    }
    let mut paths = Vec::new();
    for subpath in expose {
        let relative = Path::new(subpath);
        if relative.is_absolute()
            || relative
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return Err(refused(format!(
                "exposed path `{subpath}` must be a relative subpath of the install root, such as `bin`"
            )));
        }
        let path = match root.join(relative).canonicalize() {
            Ok(path) => path,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if !path.starts_with(root) {
            return Err(refused(format!(
                "exposed path `{subpath}` of `{}` resolves to `{}`, outside the install root",
                root.display(),
                path.display()
            )));
        }
        paths.push(path);
    }
    if !paths.iter().any(|path| real.starts_with(path)) {
        paths.push(real);
    }
    Ok(paths)
}

fn visible_system_path(path: &Path) -> bool {
    !super::HIDDEN_SYSTEM_PATHS
        .iter()
        .any(|hidden| path.starts_with(hidden))
        && super::system_paths()
            .iter()
            .filter_map(|system| Path::new(system).canonicalize().ok())
            .any(|system| path.starts_with(system))
}

fn refused(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install(root: &Path) -> PathBuf {
        for dir in ["bin", "lib/rustlib", "etc"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("bin/tool"), "").unwrap();
        std::fs::write(root.join("etc/credentials.toml"), "token").unwrap();
        root.join("bin/tool")
    }

    #[test]
    fn exposes_only_declared_subpaths_of_the_real_install_root() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("toolchains/stable");
        let executable = install(&root);
        let shims = directory.path().join("shims");
        std::fs::create_dir(&shims).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&executable, shims.join("tool")).unwrap();
        #[cfg(not(unix))]
        let shims = root.join("bin");
        let root = root.canonicalize().unwrap();

        let expose = ["bin".to_string(), "lib".to_string(), "share".to_string()];
        let paths = toolchain_sandbox_paths(&shims.join("tool"), &expose).unwrap();
        assert_eq!(paths, [root.join("bin"), root.join("lib")]);
        assert!(!paths.iter().any(|path| path.ends_with("etc")));

        let paths = toolchain_sandbox_paths(&shims.join("tool"), &[]).unwrap();
        assert_eq!(paths, [root.join("bin/tool")]);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_exposed_paths_that_leave_the_install_root() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("tool");
        let executable = install(&root);
        let home = directory.path().join("home");
        std::fs::create_dir(&home).unwrap();
        std::os::unix::fs::symlink(&home, root.join("lib/home")).unwrap();
        for expose in ["../home", "/etc", "lib/home"] {
            let error = toolchain_sandbox_paths(&executable, &[expose.to_string()]).unwrap_err();
            assert_eq!(
                error.kind(),
                io::ErrorKind::PermissionDenied,
                "{expose}: {error}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_shim_that_names_another_binary() {
        let directory = tempfile::tempdir().unwrap();
        let manager = directory.path().join("local/bin/manager");
        std::fs::create_dir_all(manager.parent().unwrap()).unwrap();
        std::fs::write(&manager, "").unwrap();
        let shims = directory.path().join("shims");
        std::fs::create_dir(&shims).unwrap();
        std::os::unix::fs::symlink(&manager, shims.join("rustc")).unwrap();
        let error = toolchain_sandbox_paths(&shims.join("rustc"), &["bin".into()]).unwrap_err();
        assert!(error.to_string().contains("is a shim"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn system_tools_need_no_extra_paths() {
        let paths = toolchain_sandbox_paths(Path::new("/bin/sh"), &["lib".into()]).unwrap();
        assert!(paths.is_empty(), "{paths:?}");
    }
}
