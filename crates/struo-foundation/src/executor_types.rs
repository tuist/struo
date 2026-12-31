use crate::{Error, RemoteExecution, ResourceRequest, Result};

/// The capacity an executor consumes, not its execution-platform identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResourceDomain {
    Host,
    /// Outstanding client requests. The service owns physical worker admission.
    Remote,
}

/// A resolved execution adapter. Aliases and tenancy remain in `RemoteExecution`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Executor {
    Local,
    Microsandbox,
    E2b,
    Daytona,
    Boat,
    LangSmith,
    Together,
    Northflank,
    Cloudflare,
    Sprites,
    Tensorlake,
    OpenSandbox,
    Vercel,
    Runloop,
    Blaxel,
    Docker,
    /// A Tuist project's Remote Execution API service.
    Tuist,
    /// Single-use Tuist macOS sandboxes whose commands Struo supervises.
    TuistSandbox,
    /// A generic Remote Execution API service, such as a Bazel fleet.
    Reapi,
}

impl Executor {
    pub fn unsupported(self, requirement: &'static str) -> Error {
        Error::UnsupportedExecutorRequirement {
            executor: self.name().to_string(),
            requirement,
        }
    }

    #[allow(clippy::too_many_lines)]
    pub fn from_binding(binding: &RemoteExecution) -> Result<Self> {
        let executor = match binding.executor.as_deref().unwrap_or(&binding.provider) {
            "local" if binding.environment.is_none() => Ok(Self::Local),
            "local" => Err(Error::RemoteProviderConfig {
                provider: binding.provider.clone(),
                message: "local execution cannot supply an image or template; select an executor that provides the requested environment".to_string(),
            }),
            "microsandbox" => Ok(Self::Microsandbox),
            "e2b" => Ok(Self::E2b),
            "daytona" => Ok(Self::Daytona),
            "boat" => Ok(Self::Boat),
            "langsmith" => Ok(Self::LangSmith),
            "together" => Ok(Self::Together),
            "northflank" => Ok(Self::Northflank),
            "cloudflare" => Ok(Self::Cloudflare),
            "sprites" => Ok(Self::Sprites),
            "tensorlake" => Ok(Self::Tensorlake),
            "opensandbox" => Ok(Self::OpenSandbox),
            "vercel" => Ok(Self::Vercel),
            "runloop" => Ok(Self::Runloop),
            "blaxel" => Ok(Self::Blaxel),
            "docker" => Ok(Self::Docker),
            "tuist" => Ok(Self::Tuist),
            "tuist-sandbox" => Ok(Self::TuistSandbox),
            "reapi" => Ok(Self::Reapi),
            adapter => Err(Error::UnsupportedRemoteProvider {
                provider: adapter.to_string(),
            }),
        }?;
        if !matches!(
            executor,
            Self::Tuist | Self::TuistSandbox | Self::Northflank | Self::Vercel
        ) && (binding.account.is_some() || binding.project.is_some())
        {
            return Err(executor.unsupported("explicit account/project execution scoping"));
        }
        if executor == Self::LangSmith
            && binding
                .environment
                .as_deref()
                .is_none_or(|snapshot| snapshot.trim().is_empty())
        {
            return Err(Error::RemoteProviderConfig {
                provider: binding.provider.clone(),
                message: "LangSmith requires an explicit prepared snapshot in environment".into(),
            });
        }
        if executor == Self::Northflank
            && (binding
                .environment
                .as_deref()
                .is_none_or(|image| image.trim().is_empty())
                || binding
                    .project
                    .as_deref()
                    .is_none_or(|project| project.trim().is_empty())
                || binding
                    .properties
                    .get("deployment_plan")
                    .and_then(serde_json::Value::as_str)
                    .is_none_or(|plan| plan.trim().is_empty()))
        {
            return Err(Error::RemoteProviderConfig {
                provider: binding.provider.clone(),
                message:
                    "Northflank requires an explicit image, project, and properties.deployment_plan"
                        .into(),
            });
        }
        if executor == Self::Sprites && binding.environment.is_some() {
            return Err(executor.unsupported("custom Sprite images or templates"));
        }
        if executor == Self::Tensorlake
            && (binding
                .environment
                .as_deref()
                .is_none_or(|value| value.trim().is_empty())
                || binding
                    .properties
                    .get("namespace")
                    .and_then(serde_json::Value::as_str)
                    .is_none_or(|value| value.trim().is_empty())
                || binding
                    .properties
                    .get("environment_kind")
                    .is_some_and(|value| !matches!(value.as_str(), Some("image" | "snapshot"))))
        {
            return Err(Error::RemoteProviderConfig {
                provider: binding.provider.clone(),
                message: "Tensorlake requires an explicit environment, properties.namespace, and environment_kind of image or snapshot".into(),
            });
        }
        if executor == Self::Docker
            && !binding.environment.as_deref().is_some_and(|image| {
                image.strip_prefix("sha256:").is_some_and(|digest| {
                    digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
            })
        {
            return Err(Error::RemoteProviderConfig {
                provider: binding.provider.clone(),
                message: "Docker requires an explicit immutable sha256:<64 hex digits> image ID in environment; warm the image first, then resolve it with: docker image inspect --format '{{.Id}}' IMAGE".into(),
            });
        }
        if executor == Self::Tuist
            && binding
                .environment
                .as_deref()
                .is_none_or(|image| image.trim().is_empty())
        {
            return Err(Error::RemoteProviderConfig {
                provider: binding.provider.clone(),
                message: "Tuist remote execution has no worker image; Struo binds the image the project's execution service advertises when `struo build --remote` starts, or set `execution_image` on a `kind = \"tuist\"` infrastructure in the root struo.star to pin one, such as sha-<commit>".into(),
            });
        }
        Self::validate_default_environment(binding, executor, |name| {
            std::env::var_os(name).is_some_and(|value| !value.is_empty())
        })?;
        Ok(executor)
    }

    fn validate_default_environment(
        binding: &RemoteExecution,
        executor: Self,
        overridden: impl Fn(&str) -> bool,
    ) -> Result<()> {
        let variable = match executor {
            Self::E2b => Some("STRUO_E2B_TEMPLATE"),
            Self::Microsandbox => Some("STRUO_MICROSANDBOX_IMAGE"),
            Self::Local
            | Self::Daytona
            | Self::Boat
            | Self::LangSmith
            | Self::Together
            | Self::Northflank
            | Self::Cloudflare
            | Self::Sprites
            | Self::Tensorlake
            | Self::OpenSandbox
            | Self::Vercel
            | Self::Runloop
            | Self::Blaxel
            | Self::Docker
            | Self::Tuist
            | Self::TuistSandbox
            | Self::Reapi => None,
        };
        if binding.environment.is_none() && variable.is_some_and(overridden) {
            return Err(Error::RemoteProviderConfig {
                provider: binding.provider.clone(),
                message: "declare an explicit environment in the execution binding when overriding the provider default".into(),
            });
        }
        Ok(())
    }

    pub fn resource_domain(self) -> ResourceDomain {
        match self {
            Self::Local | Self::Microsandbox | Self::Docker => ResourceDomain::Host,
            Self::E2b
            | Self::Daytona
            | Self::Boat
            | Self::LangSmith
            | Self::Together
            | Self::Northflank
            | Self::Cloudflare
            | Self::Sprites
            | Self::Tensorlake
            | Self::OpenSandbox
            | Self::Vercel
            | Self::Runloop
            | Self::Blaxel
            | Self::Tuist
            | Self::TuistSandbox
            | Self::Reapi => ResourceDomain::Remote,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Microsandbox => "microsandbox",
            Self::E2b => "e2b",
            Self::Daytona => "daytona",
            Self::Boat => "boat",
            Self::LangSmith => "langsmith",
            Self::Together => "together",
            Self::Northflank => "northflank",
            Self::Cloudflare => "cloudflare",
            Self::Sprites => "sprites",
            Self::Tensorlake => "tensorlake",
            Self::OpenSandbox => "opensandbox",
            Self::Vercel => "vercel",
            Self::Runloop => "runloop",
            Self::Blaxel => "blaxel",
            Self::Docker => "docker",
            Self::Tuist => "tuist",
            Self::TuistSandbox => "tuist-sandbox",
            Self::Reapi => "reapi",
        }
    }

    /// Whether Struo's own process supervises the command, so it can run
    /// the toolchain guard around it and read the guard's verdict.
    pub fn supervises_commands(self) -> bool {
        matches!(self, Self::Local | Self::TuistSandbox)
    }
}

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
            platforms: Some(vec![tuist_platform(remote)]),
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
    Some(Platform::new(
        platform_property(remote, "OSFamily")?,
        platform_property(remote, "Arch")?,
    ))
}

fn platform_property<'a>(remote: &'a RemoteExecution, name: &str) -> Option<&'a str> {
    remote
        .properties
        .get("platform")?
        .as_object()?
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .and_then(|(_, value)| value.as_str())
}

/// The platform the binding asks for, with what it leaves out taken from
/// `default`.
pub fn requested_platform(remote: &RemoteExecution, default: &Platform) -> Platform {
    Platform::new(
        platform_property(remote, "OSFamily").unwrap_or(&default.os),
        platform_property(remote, "Arch").unwrap_or(&default.arch),
    )
}

/// The platform a Tuist action runs on: Linux unless the binding asks for
/// macOS, each with the one architecture Tuist has for it.
pub fn tuist_platform(remote: &RemoteExecution) -> Platform {
    let linux = Platform::new("linux", "x86_64");
    let requested = requested_platform(remote, &linux);
    if requested.os == "macos" && platform_property(remote, "Arch").is_none() {
        Platform::new("macos", "aarch64")
    } else {
        requested
    }
}

/// Tuist worker limits, shared with its adapter.
pub mod tuist_limits {
    /// Tuist workers refuse actions that declare a longer timeout.
    pub const MAX_TIMEOUT_MS: u64 = 10 * 60 * 1000;
    /// VM sizes workers offer, smallest first. Each has two vCPUs per 4 GB.
    pub const VM_MEMORY_SIZES_GB: [u64; 3] = [4, 8, 16];

    /// The largest VM an account whose concurrency is `max_concurrency` holds:
    /// one VM of `gb` takes `gb / 4` of it.
    pub fn largest_vm_gb(max_concurrency: usize) -> u64 {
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

    const GIB: u64 = 1024 * 1024 * 1024;

    fn request(cpus: usize, memory_bytes: u64) -> ResourceRequest {
        ResourceRequest {
            cpu_slots: cpus,
            memory_bytes,
            ..ResourceRequest::default()
        }
    }

    #[test]
    fn adapter_resolution_uses_the_binding_not_the_alias() {
        let mut binding = RemoteExecution::provider("test-fleet");
        binding.executor = Some("e2b".to_string());
        assert_eq!(Executor::from_binding(&binding).unwrap(), Executor::E2b);
    }

    #[test]
    fn virtual_machines_share_the_host_domain() {
        assert_eq!(Executor::Local.resource_domain(), ResourceDomain::Host);
        assert_eq!(
            Executor::Microsandbox.resource_domain(),
            ResourceDomain::Host
        );
        assert_eq!(Executor::E2b.resource_domain(), ResourceDomain::Remote);
        assert_eq!(Executor::Daytona.resource_domain(), ResourceDomain::Remote);
        assert_eq!(Executor::Boat.resource_domain(), ResourceDomain::Remote);
        assert_eq!(Executor::Vercel.resource_domain(), ResourceDomain::Remote);
        let mut binding = RemoteExecution::provider("vercel");
        binding.account = Some("team-a".into());
        binding.project = Some("project-a".into());
        assert_eq!(Executor::from_binding(&binding).unwrap(), Executor::Vercel);
        assert_eq!(Executor::Together.resource_domain(), ResourceDomain::Remote);
        assert_eq!(
            Executor::Cloudflare.resource_domain(),
            ResourceDomain::Remote
        );
        assert_eq!(
            Executor::OpenSandbox.resource_domain(),
            ResourceDomain::Remote
        );
        assert_eq!(Executor::Runloop.resource_domain(), ResourceDomain::Remote);
    }

    #[test]
    fn unenforced_tenant_requirements_fail_closed() {
        for adapter in [
            "local",
            "microsandbox",
            "e2b",
            "daytona",
            "boat",
            "together",
            "cloudflare",
            "opensandbox",
            "runloop",
        ] {
            for project in [false, true] {
                let mut binding = RemoteExecution::provider(adapter);
                if project {
                    binding.project = Some("required-project".into());
                } else {
                    binding.account = Some("required-account".into());
                }
                assert!(matches!(
                    Executor::from_binding(&binding),
                    Err(Error::UnsupportedExecutorRequirement { .. })
                ));
            }
        }
    }

    #[test]
    fn implicit_provider_overrides_cannot_reuse_an_unbound_environment() {
        let mut binding = RemoteExecution::provider("e2b");
        assert!(Executor::validate_default_environment(&binding, Executor::E2b, |_| true).is_err());
        binding.environment = Some("bound-template".into());
        assert!(Executor::validate_default_environment(&binding, Executor::E2b, |_| true).is_ok());
        let local = RemoteExecution::provider("local");
        assert!(
            Executor::validate_default_environment(&local, Executor::Local, |_| panic!(
                "native execution has no image"
            ))
            .is_ok()
        );
    }

    #[test]
    fn tuist_execution_requires_a_pinned_image() {
        let mut binding = RemoteExecution::provider("tuist");
        binding.account = Some("acme".into());
        binding.project = Some("app".into());
        assert!(matches!(
            Executor::from_binding(&binding),
            Err(Error::RemoteProviderConfig { .. })
        ));
        binding.environment = Some("sha-0123abc".into());
        assert_eq!(Executor::from_binding(&binding).unwrap(), Executor::Tuist);
    }

    #[test]
    fn unknown_adapters_fail_closed() {
        for name in ["unknown", "kura", ""] {
            assert!(matches!(
                Executor::from_binding(&RemoteExecution::provider(name)),
                Err(Error::UnsupportedRemoteProvider { .. })
            ));
        }
    }

    #[test]
    fn northflank_requires_scoped_configuration_and_roundtrips_at_runtime() {
        let mut binding = RemoteExecution::provider("tests");
        binding.executor = Some("northflank".into());
        assert!(Executor::from_binding(&binding).is_err());
        binding.environment = Some("node:22".into());
        binding.project = Some("project".into());
        assert!(Executor::from_binding(&binding).is_err());
        binding.account = Some("team".into());
        binding
            .properties
            .insert("deployment_plan".into(), "nf-compute-200".into());
        let encoded = serde_json::to_vec(&binding).unwrap();
        let decoded: RemoteExecution = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, binding);
        assert_eq!(
            Executor::from_binding(&decoded).unwrap(),
            Executor::Northflank
        );
        assert_eq!(
            Executor::Northflank.resource_domain(),
            ResourceDomain::Remote
        );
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
    fn exec_properties_replace_the_providers_platform() {
        let mut remote = RemoteExecution::provider("fleet");
        remote.properties.insert(
            "platform".into(),
            serde_json::json!({"OSFamily": "linux", "Arch": "x86_64", "pool": "default"}),
        );
        for (declared, expected) in [
            (
                vec![("OSFamily", "Darwin")],
                serde_json::json!({"OSFamily": "Darwin", "pool": "default"}),
            ),
            (
                vec![("osfamily", "Darwin"), ("Arch", "arm64")],
                serde_json::json!({"osfamily": "Darwin", "Arch": "arm64", "pool": "default"}),
            ),
            (
                vec![("OSFamily", "Linux"), ("pool", "large")],
                serde_json::json!({"OSFamily": "Linux", "Arch": "x86_64", "pool": "large"}),
            ),
        ] {
            let declared = declared
                .into_iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect();
            assert_eq!(
                remote.with_exec_properties(&declared).properties["platform"],
                expected
            );
        }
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
