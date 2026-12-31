use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use crate::WorkspacePath;

/// Whether a command action may use the network.
///
/// `Unrestricted` matches the unconstrained execution environment actions and
/// scripts have always had, so adding the field never breaks an existing
/// action. `Deny` declares that the action must not use the network, and the
/// executor refuses execution when enforcement is unavailable. Internet
/// sockets, including loopback, are denied; local Unix-domain IPC remains
/// available. The default stays unrestricted for compatibility.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkPolicy {
    #[default]
    Unrestricted,
    Deny,
    BindOnly,
}

impl NetworkPolicy {
    /// True when unchanged from the default, so serialization can skip it
    /// and leave existing action digests stable.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// True when the action declares it must not use the network.
    #[must_use]
    pub fn is_denied(&self) -> bool {
        matches!(self, Self::Deny | Self::BindOnly)
    }
}

impl FromStr for NetworkPolicy {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "unrestricted" => Ok(Self::Unrestricted),
            "deny" => Ok(Self::Deny),
            "bind-only" => Ok(Self::BindOnly),
            _ => Err(format!(
                "expected `unrestricted`, `deny`, or `bind-only`, got `{raw}`"
            )),
        }
    }
}

/// Hash algorithm of a download's [`Integrity`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IntegrityAlgorithm {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
    Blake3,
}

impl IntegrityAlgorithm {
    fn hex_len(self) -> usize {
        match self {
            Self::Sha1 => 40,
            Self::Sha256 | Self::Blake3 => 64,
            Self::Sha384 => 96,
            Self::Sha512 => 128,
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Sha1 => "sha1",
            Self::Sha256 => "sha256",
            Self::Sha384 => "sha384",
            Self::Sha512 => "sha512",
            Self::Blake3 => "blake3",
        }
    }
}

/// The digest a downloaded file must have, as lowercase hex.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Integrity {
    pub algorithm: IntegrityAlgorithm,
    pub hex: String,
}

impl Integrity {
    /// An integrity from an algorithm name and a hexadecimal digest.
    pub fn new(algorithm: &str, hex: &str) -> std::result::Result<Self, String> {
        let algorithm = match algorithm {
            "sha1" => IntegrityAlgorithm::Sha1,
            "sha256" => IntegrityAlgorithm::Sha256,
            "sha384" => IntegrityAlgorithm::Sha384,
            "sha512" => IntegrityAlgorithm::Sha512,
            "blake3" => IntegrityAlgorithm::Blake3,
            other => {
                return Err(format!(
                    "unsupported integrity algorithm `{other}`; expected sha1, sha256, sha384, sha512, or blake3"
                ));
            }
        };
        if hex.len() != algorithm.hex_len() || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!(
                "{} integrity must be exactly {} hexadecimal characters",
                algorithm.name(),
                algorithm.hex_len()
            ));
        }
        Ok(Self {
            algorithm,
            hex: hex.to_ascii_lowercase(),
        })
    }

    /// An integrity from a Subresource Integrity string such as
    /// `sha512-<base64>`. When it lists several hashes, the strongest one
    /// Struo supports is used. Distinct alternatives for that algorithm
    /// are rejected until the action can represent them.
    pub fn from_sri(sri: &str) -> std::result::Result<Self, String> {
        use base64::Engine as _;
        let mut strongest: Option<Self> = None;
        let mut candidates = Vec::new();
        for token in sri.split_whitespace() {
            let (algorithm, encoded) = token
                .split_once('-')
                .ok_or_else(|| format!("integrity `{sri}` is not `<algorithm>-<base64>`"))?;
            if !matches!(algorithm, "sha1" | "sha256" | "sha384" | "sha512") {
                continue;
            }
            let encoded = encoded.split('?').next().unwrap_or_default();
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|error| format!("integrity `{sri}` is not valid base64: {error}"))?;
            let candidate = Self::new(algorithm, &hex::encode(bytes))?;
            candidates.push(candidate.clone());
            if strongest
                .as_ref()
                .is_none_or(|current| candidate.algorithm.hex_len() > current.algorithm.hex_len())
            {
                strongest = Some(candidate);
            }
        }
        let strongest = strongest.ok_or_else(|| {
            format!("integrity `{sri}` names no sha1, sha256, sha384, or sha512 hash")
        })?;
        if candidates.iter().any(|candidate| {
            candidate.algorithm == strongest.algorithm && candidate.hex != strongest.hex
        }) {
            return Err("integrity alternatives for the strongest algorithm are not supported; use one content pin".into());
        }
        Ok(strongest)
    }
}

/// Archive format a download expands.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExtractFormat {
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarZst,
    NarXz,
    /// A NAR in any supported compression, or none. A download's integrity
    /// pins the uncompressed NAR, so recompressing it changes nothing.
    Nar,
}

/// Where a `files` copy puts each source: the destination directory joined
/// with the source's path below `strip_prefix`.
pub fn copy_files_destinations(
    sources: &[WorkspacePath],
    destination: &WorkspacePath,
    strip_prefix: &WorkspacePath,
) -> std::result::Result<Vec<WorkspacePath>, String> {
    sources
        .iter()
        .map(|source| {
            let relative = source.strip_prefix(strip_prefix).ok_or_else(|| {
                format!(
                    "source `{}` is not inside strip_prefix `{}`",
                    source.as_str(),
                    strip_prefix.as_str()
                )
            })?;
            destination
                .join(relative)
                .map_err(|error| error.to_string())
        })
        .collect()
}

pub fn validate_download_executables(
    extract: Option<ExtractFormat>,
    executables: &[String],
) -> std::result::Result<(), String> {
    for name in executables {
        let path = Path::new(name);
        if name.is_empty()
            || !path
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(format!(
                "download executables must be paths below the destination, got `{name}`"
            ));
        }
        if extract.is_none() && path.components().count() != 1 {
            return Err(format!(
                "a download without extract names its file, got the path `{name}`"
            ));
        }
    }
    if extract.is_none() && executables.len() > 1 {
        return Err("a download without extract holds one executable".into());
    }
    Ok(())
}

pub fn file_sha256_hex(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = sha2::Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match file.read(&mut buf)? {
            0 => return Ok(hex::encode(hasher.finalize())),
            read => hasher.update(&buf[..read]),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
/// Where an action runs when it is not run locally.
pub struct RemoteExecution {
    /// Named infrastructure configuration used for placement and logs.
    pub provider: String,
    /// Executor adapter. When absent, the provider name identifies the adapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executor: Option<String>,
    /// Provider environment reference requested for this action. A mutable
    /// image name or template label does not establish immutable identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// Account the remote work is billed and scoped to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Project the remote work is scoped to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Selected execution capabilities interpreted by target kinds.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, serde_json::Value>,
}

impl RemoteExecution {
    /// Target `provider` with every other field left at its default.
    pub fn provider(provider: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            executor: None,
            environment: None,
            account: None,
            project: None,
            properties: BTreeMap::new(),
        }
    }

    /// This binding for a target that declares `exec_properties`: they
    /// replace the `platform` properties of the same name, so the service
    /// places that target's commands on a machine that has them all. The
    /// provider's `Arch` describes its own system, so another `OSFamily`
    /// drops it.
    #[must_use]
    pub fn with_exec_properties(&self, exec_properties: &BTreeMap<String, String>) -> Self {
        let mut binding = self.clone();
        if exec_properties.is_empty() {
            return binding;
        }
        let mut platform = match binding.properties.remove("platform") {
            Some(serde_json::Value::Object(platform)) => platform,
            _ => serde_json::Map::new(),
        };
        for (name, value) in exec_properties {
            platform.retain(|known, _| !known.eq_ignore_ascii_case(name));
            platform.insert(name.clone(), value.clone().into());
        }
        let declares = |property: &str| {
            exec_properties
                .keys()
                .any(|name| name.eq_ignore_ascii_case(property))
        };
        binding
            .properties
            .insert("platform".into(), platform.into());
        let unknown = crate::Platform::new("", "");
        if !declares("Arch")
            && crate::requested_platform(&binding, &unknown).os
                != crate::requested_platform(self, &unknown).os
        {
            if let Some(platform) = binding
                .properties
                .get_mut("platform")
                .and_then(serde_json::Value::as_object_mut)
            {
                platform.retain(|known, _| !known.eq_ignore_ascii_case("Arch"));
            }
        }
        binding
    }
}

/// How a command uses a machine that outlives it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MachineUse {
    /// Names the machine within one run.
    pub name: String,
    /// Start the machine from this image before the command. Without it, the
    /// machine must already be running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Size of the writable disk of a machine this command starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_mib: Option<u32>,
    /// The guest user that runs the command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Stop and remove the machine after the command.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stop: bool,
}
