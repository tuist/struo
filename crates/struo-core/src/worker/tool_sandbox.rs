use std::collections::BTreeMap;
#[cfg(unix)]
use std::io;
#[cfg(unix)]
use std::path::Path;

#[cfg(unix)]
use crate::local::tools;
use crate::remote::PreparedCommand;

const VERB: &str = "__struo-tool-sandbox-v3";
pub(crate) const MANAGED: &str = "/run/struo-tool-sandbox";

// Keep the action environment out of the launcher and any provider shell.
// In particular, a loader variable must not take effect before confinement.
pub(crate) fn wrap(
    command: &PreparedCommand<'_>,
    managed: bool,
    image_runtime: bool,
    network: crate::NetworkPolicy,
) -> (Vec<String>, BTreeMap<String, String>) {
    let mut argv = vec![
        if managed {
            MANAGED
        } else {
            "/usr/local/bin/struo"
        }
        .into(),
        VERB.into(),
        command
            .cwd
            .map_or(".", crate::WorkspacePath::as_str)
            .to_owned(),
        serde_json::to_string(&(
            network,
            image_runtime,
            command.env.keys().collect::<Vec<_>>(),
        ))
        .unwrap(),
    ];
    argv.extend_from_slice(command.argv);
    let env = command
        .env
        .values()
        .enumerate()
        .map(|(i, value)| (format!("STRUO_CHILD_{i}"), value.clone()))
        .collect();
    (argv, env)
}

#[doc(hidden)]
pub fn maybe_run_helper() -> Option<i32> {
    if std::env::args_os().nth(1)?.to_str()? != VERB {
        return None;
    }
    #[cfg(unix)]
    if let Err(error) = run() {
        eprintln!("remote tool isolation failed: {error}");
    }
    Some(126)
}

#[cfg(unix)]
fn run() -> io::Result<()> {
    use std::os::unix::process::CommandExt;

    let args = std::env::args().skip(2).collect::<Vec<_>>();
    let [cwd, names, program, rest @ ..] = args.as_slice() else {
        return Err(io::Error::other("missing isolated command"));
    };
    let current = std::env::current_dir()?;
    let mut root = current.as_path();
    for component in Path::new(cwd).components().rev() {
        if component == std::path::Component::CurDir {
            continue;
        }
        if root.file_name() != Some(component.as_os_str()) {
            return Err(io::Error::other(
                "worker working directory does not match the action",
            ));
        }
        root = root
            .parent()
            .ok_or_else(|| io::Error::other("missing action root"))?;
    }
    if root.parent().is_none() {
        return Err(io::Error::other("worker requires a private action root"));
    }
    let mut env = BTreeMap::new();
    let (network, image_runtime, names): (crate::NetworkPolicy, bool, Vec<String>) =
        serde_json::from_str(names)?;
    for (i, name) in names.into_iter().enumerate() {
        let value = std::env::var(format!("STRUO_CHILD_{i}"))
            .map_err(|_| io::Error::other("missing action environment value"))?;
        env.insert(name, value);
    }
    let mut helpers = env
        .remove(tools::POLICY)
        .ok_or_else(|| io::Error::other("missing tool policy"))?;
    if image_runtime {
        let mut files: tools::ToolPolicy = serde_json::from_str(&helpers)?;
        let entry = if tools::runs_mounted_input(&files, program) {
            "/bin/sh"
        } else {
            program
        };
        for path in tools::tool_runtime_files(entry, None)? {
            if !Path::new(&path).starts_with(root) && !files.contains_key(&path) {
                let digest = crate::file_sha256_hex(Path::new(&path))?;
                files.insert(path, tools::ToolGrant::Host(digest));
            }
        }
        helpers = serde_json::to_string(&files)?;
    }
    let command = tools::command(root, program, rest, &helpers, network, &mut env)?;
    let mut command = command.into_std();
    command.env_clear();
    command.envs(env);
    Err(command.exec())
}
