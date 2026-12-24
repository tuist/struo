//! What an execution provider can run, checked before an action is placed.
//!
//! Some adapters fit an oversized request to what they have: Tuist gives it
//! the largest VM the account holds, and Docker clamps it to the daemon. A
//! caller that must not run on less than it asked for checks these limits
//! first and places the action elsewhere when they fall short.

use struo_cas::CacheProvider;

use crate::{Executor, RemoteExecution, ResourceRequest, Result};

const GIB: u64 = 1024 * 1024 * 1024;

/// An operating system and architecture, in one spelling for every
/// provider: `linux/aarch64`, `linux/x86_64`, `macos/aarch64`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Platform {
    pub os: String,
    pub arch: String,
}

impl Platform {
    /// Accept the common aliases: `darwin` is `macos`, `arm64` is
    /// `aarch64`, and `amd64` is `x86_64`.
    pub fn new(os: &str, arch: &str) -> Self {
        let os = os.trim().to_ascii_lowercase();
        let arch = arch.trim().to_ascii_lowercase();
        Self {
            os: match os.as_str() {
                "darwin" | "osx" => "macos".into(),
                _ => os,
            },
            arch: match arch.as_str() {
                "arm64" => "aarch64".into(),
                "amd64" | "x64" => "x86_64".into(),
                _ => arch,
            },
        }
    }

    /// Parse `os/arch`.
    pub fn parse(value: &str) -> Option<Self> {
        let (os, arch) = value.split_once('/')?;
        (!os.trim().is_empty() && !arch.trim().is_empty()).then(|| Self::new(os, arch))
    }

    /// The platform this process runs on.
    pub fn host() -> Self {
        Self::new(std::env::consts::OS, std::env::consts::ARCH)
    }
}

impl std::fmt::Display for Platform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.os, self.arch)
    }
}

/// Largest action an execution provider runs, and where. `None` means the
/// provider declares nothing on that axis, so its size is unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExecutorLimits {
    pub max_cpu_slots: Option<usize>,
    pub max_memory_bytes: Option<u64>,
    pub max_timeout_ms: Option<u64>,
    /// Platforms the provider runs natively or through emulation it
    /// declared. An action that names a platform is never placed on a
    /// provider that declares none.
    pub platforms: Option<Vec<Platform>>,
}

impl ExecutorLimits {
    /// Why `request` with `timeout_ms` on `platform` does not fit, or `None`
    /// when it does.
    ///
    /// A request for more than one CPU or for a set amount of memory does
    /// not fit a provider that declares no limit on that axis, because it
    /// may run the action on a smaller machine, unless `accept_undeclared`.
    pub fn rejection(
        &self,
        request: &ResourceRequest,
        timeout_ms: Option<u64>,
        platform: Option<&Platform>,
        accept_undeclared: bool,
    ) -> Option<String> {
        let mut reasons = Vec::new();
        if let Some(platform) = platform {
            match &self.platforms {
                None => reasons.push(format!("{platform} requested, no platform declared")),
                Some(platforms) if !platforms.contains(platform) => {
                    let offered = platforms
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>();
                    reasons.push(format!(
                        "{platform} requested, runs {}",
                        if offered.is_empty() {
                            "none".into()
                        } else {
                            offered.join(", ")
                        }
                    ));
                }
                Some(_) => {}
            }
        }
        match self.max_cpu_slots {
            Some(max) if request.cpu_slots > max => reasons.push(format!(
                "{} CPUs requested, at most {max}",
                request.cpu_slots
            )),
            None if request.cpu_slots > 1 && !accept_undeclared => reasons.push(format!(
                "{} CPUs requested, machine size not declared",
                request.cpu_slots
            )),
            _ => {}
        }
        match self.max_memory_bytes {
            Some(max) if request.memory_bytes > max => reasons.push(format!(
                "{} bytes of memory requested, at most {max}",
                request.memory_bytes
            )),
            None if request.memory_bytes > 0 && !accept_undeclared => reasons.push(format!(
                "{} bytes of memory requested, machine size not declared",
                request.memory_bytes
            )),
            _ => {}
        }
        if let (Some(max), Some(timeout)) = (self.max_timeout_ms, timeout_ms) {
            if timeout > max {
                reasons.push(format!("{timeout} ms timeout requested, at most {max}"));
            }
        }
        (!reasons.is_empty()).then(|| reasons.join("; "))
    }
}

/// Limits that need no network call, so placement can reject a provider
/// before connecting to it.
pub fn static_executor_limits(remote: &RemoteExecution) -> Result<ExecutorLimits> {
    Ok(match Executor::from_binding(remote)? {
        Executor::Local => ExecutorLimits {
            platforms: Some(vec![Platform::host()]),
            ..ExecutorLimits::default()
        },
        Executor::Tuist => ExecutorLimits {
            max_timeout_ms: Some(tuist_limits::MAX_TIMEOUT_MS),
            platforms: Some(vec![Platform::new("linux", "x86_64")]),
            ..ExecutorLimits::default()
        },
        // Other adapters run whatever their image or service provides, so only
        // the project can say what that is.
        _ => ExecutorLimits {
            platforms: declared_platform(remote).map(|platform| vec![platform]),
            ..ExecutorLimits::default()
        },
    })
}

/// The platform the binding's `platform` property names, with the `OSFamily`
/// and `Arch` keys that REAPI defines for this.
fn declared_platform(remote: &RemoteExecution) -> Option<Platform> {
    let properties = remote.properties.get("platform")?.as_object()?;
    let lookup = |name: &str| {
        properties
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .and_then(|(_, value)| value.as_str())
    };
    Some(Platform::new(lookup("OSFamily")?, lookup("Arch")?))
}

/// Everything the provider reports, including limits read from its service.
pub async fn executor_limits(
    remote: &RemoteExecution,
    cache: &CacheProvider,
) -> Result<ExecutorLimits> {
    let limits = static_executor_limits(remote)?;
    Ok(match Executor::from_binding(remote)? {
        Executor::Tuist => {
            let CacheProvider::Tuist(tuist) = cache else {
                return Err(crate::Error::RemoteProviderConfig {
                    provider: remote.provider.clone(),
                    message: "Tuist remote execution needs the Tuist cache".into(),
                });
            };
            let largest_gb =
                tuist_limits::largest_vm_gb(tuist.execution().await?.max_concurrency());
            ExecutorLimits {
                max_cpu_slots: Some(usize::try_from(largest_gb / 2).unwrap_or(usize::MAX)),
                max_memory_bytes: Some(largest_gb * GIB),
                ..limits
            }
        }
        Executor::Docker => {
            let (host, platform) = super::sandboxes(Executor::Docker)?.docker_limits().await?;
            ExecutorLimits {
                max_cpu_slots: Some(host.cpu_slots),
                max_memory_bytes: Some(host.memory_bytes),
                platforms: platform.map(|platform| vec![platform]),
                ..limits
            }
        }
        _ => limits,
    })
}

/// Tuist worker limits, shared with its adapter.
pub(super) mod tuist_limits {
    /// Tuist workers refuse actions that declare a longer timeout.
    pub(in crate::remote) const MAX_TIMEOUT_MS: u64 = 10 * 60 * 1000;
    /// VM sizes workers offer, smallest first. Each has two vCPUs per 4 GB.
    pub(in crate::remote) const VM_MEMORY_SIZES_GB: [u64; 3] = [4, 8, 16];

    /// The largest VM an account whose concurrency is `max_concurrency` holds:
    /// one VM of `gb` takes `gb / 4` of it.
    pub(in crate::remote) fn largest_vm_gb(max_concurrency: usize) -> u64 {
        VM_MEMORY_SIZES_GB
            .iter()
            .copied()
            .rfind(|gb| usize::try_from(gb / 4).is_ok_and(|vms| vms <= max_concurrency))
            .unwrap_or(VM_MEMORY_SIZES_GB[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(cpus: usize, memory_bytes: u64) -> ResourceRequest {
        ResourceRequest {
            cpu_slots: cpus,
            memory_bytes,
            ..ResourceRequest::default()
        }
    }

    #[test]
    fn rejects_each_axis_past_its_limit_and_accepts_the_boundary() {
        let limits = ExecutorLimits {
            max_cpu_slots: Some(8),
            max_memory_bytes: Some(16 * GIB),
            max_timeout_ms: Some(600_000),
            platforms: None,
        };
        assert_eq!(
            limits.rejection(&request(8, 16 * GIB), Some(600_000), None, false),
            None
        );
        let reason = limits
            .rejection(&request(9, 16 * GIB + 1), Some(600_001), None, false)
            .unwrap();
        assert!(reason.contains("9 CPUs"), "{reason}");
        assert!(reason.contains("memory"), "{reason}");
        assert!(reason.contains("600001 ms"), "{reason}");
        assert_eq!(limits.rejection(&request(1, 0), None, None, false), None);
    }

    #[test]
    fn undeclared_size_takes_only_the_default_request_unless_accepted() {
        let unknown = ExecutorLimits::default();
        assert_eq!(unknown.rejection(&request(1, 0), None, None, false), None);
        let cpus = unknown
            .rejection(&request(2, 0), None, None, false)
            .unwrap();
        assert!(cpus.contains("not declared"), "{cpus}");
        assert!(unknown
            .rejection(&request(1, 1), None, None, false)
            .is_some());
        assert_eq!(
            unknown.rejection(&request(512, u64::MAX), None, None, true),
            None
        );
    }

    #[test]
    fn tuist_refuses_long_timeouts_without_connecting() {
        let mut remote = RemoteExecution::provider("ci");
        remote.executor = Some("tuist".into());
        remote.environment = Some("sha-0123456".into());
        let limits = static_executor_limits(&remote).unwrap();
        assert!(limits
            .rejection(&request(1, 0), Some(20 * 60_000), None, false)
            .is_some());
        assert_eq!(limits.rejection(&request(1, 0), None, None, false), None);
        let mut generic = RemoteExecution::provider("fleet");
        generic.executor = Some("reapi".into());
        assert_eq!(
            static_executor_limits(&generic).unwrap(),
            ExecutorLimits::default()
        );
        // Any provider can say what its machines are.
        for executor in ["reapi", "e2b"] {
            generic.executor = Some(executor.into());
            generic.properties.insert(
                "platform".into(),
                serde_json::json!({"OSFamily": "linux", "Arch": "aarch64"}),
            );
            assert_eq!(
                static_executor_limits(&generic).unwrap().platforms,
                Some(vec![Platform::new("linux", "aarch64")]),
                "{executor}"
            );
        }
    }
}
