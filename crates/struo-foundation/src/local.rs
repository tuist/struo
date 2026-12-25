use std::path::Path;
#[cfg(not(target_os = "macos"))]
use std::process::Stdio;

use tokio::process::Command;

pub mod isolation {
    /// The Seatbelt rules for a denied action. Every network operation is
    /// denied, loopback included, and then `AF_UNIX` sockets are allowed back so
    /// local inter-process communication keeps working. The system DNS resolver
    /// is reached over a Unix socket and would resolve names on the action's
    /// behalf, so it stays denied. Executors that supervise commands on remote
    /// macOS workers apply the same rules there.
    pub const DENY_NETWORK_RULES: &str = concat!(
        " (deny network*)",
        " (allow network* (local unix-socket))",
        " (allow network* (remote unix-socket))",
        " (deny network-outbound (remote unix-socket (path-literal \"/private/var/run/mDNSResponder\")))",
    );
}

pub mod process_group;
pub mod read_only;
pub mod supervise;
pub mod tools;

use self::process_group::GroupChild;
use crate::NetworkPolicy;

pub fn spawn(
    command: &mut Command,
    network: NetworkPolicy,
    stdout: Option<&std::fs::File>,
    stderr: Option<&std::fs::File>,
    workspace: &Path,
    lease_scope: Option<&crate::local_state::LeaseInheritance>,
    jobserver: Option<&crate::resources::JobserverClient>,
) -> std::io::Result<GroupChild> {
    let leases = match lease_scope {
        Some(crate::local_state::LeaseInheritance::Scoped(family)) => {
            crate::local_state::inheritance_scoped(workspace, family.as_ref())?
        }
        Some(crate::local_state::LeaseInheritance::AllActive) | None => {
            crate::local_state::inheritance(workspace)?
        }
    };
    #[cfg(target_os = "macos")]
    {
        let _ = network;
        // Avoid running libSystem fork handlers in a multithreaded process.
        GroupChild::spawn_native_with_leases(
            command.as_std(),
            stdout,
            stderr,
            &leases,
            jobserver.map(crate::resources::JobserverClient::raw_fd),
        )?
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "local execution requires posix_spawn working-directory support",
            )
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        #[cfg(all(feature = "linux-posix-spawn", target_os = "linux", target_env = "gnu"))]
        if !network.is_denied() {
            if let Some(child) = GroupChild::spawn_native_with_leases(
                command.as_std(),
                stdout,
                stderr,
                &leases,
                jobserver.map(crate::resources::JobserverClient::raw_fd),
            )? {
                return Ok(child);
            }
        }
        let _ = network;
        crate::local_state::attach(command, leases);
        #[cfg(unix)]
        if let Some(client) = jobserver {
            client.inherit_on_exec(command);
        }
        #[cfg(not(unix))]
        let _ = jobserver;
        let stdio = |file: Option<&std::fs::File>| {
            file.map_or_else(
                || Ok(Stdio::piped()),
                |file| file.try_clone().map(Stdio::from),
            )
        };
        command.stdout(stdio(stdout)?);
        command.stderr(stdio(stderr)?);
        GroupChild::spawn(command)
    }
}
