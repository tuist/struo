use std::io::Write;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use struo_core::{ResourcePermit, ResourcePool};

mod admission;
pub use admission::usable_memory;
pub use admission::DiscoveryAdmission;

pub const MAX_SNAPSHOT_BYTES: u64 = 64 * 1024 * 1024;

pub struct BoundedWriter<W> {
    pub inner: W,
    pub remaining: u64,
}

impl<W: Write> Write for BoundedWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() as u64 > self.remaining {
            return Err(std::io::Error::other(
                "internal test snapshot exceeds size limit",
            ));
        }
        let written = self.inner.write(bytes)?;
        self.remaining -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

// Reserved before the size is known, so every test worker pays it. The writer
// streams into a buffer whose doubling capacity stays below twice the limit.
const CAPTURE_MEMORY_BYTES: u64 = MAX_SNAPSHOT_BYTES * 2;

#[derive(Debug, Clone, Default)]
pub struct DiscoveryHandoff(Arc<Option<Retained>>);

#[derive(Debug)]
struct Retained {
    raw: Box<RawValue>,
    _raw_memory: ResourcePermit,
    resources: Arc<ResourcePool>,
    memory: Mutex<Memory>,
}

#[derive(Debug, Default)]
struct Memory {
    decoded: Vec<ResourcePermit>,
    sealed: Option<u64>,
}

fn reserve(bytes: u64) -> Result<ResourcePermit> {
    struo_frontend::analysis::analysis_resource_pool()
        .try_reserve_memory(bytes)
        .context("insufficient memory budget for invocation test discovery")
}

impl Retained {
    fn new(raw: Box<RawValue>) -> Result<Self> {
        anyhow::ensure!(
            raw.get().len() as u64 <= MAX_SNAPSHOT_BYTES,
            "internal test snapshot exceeds size limit"
        );
        let memory = reserve(raw.get().len() as u64 * 2)?;
        Ok(Self {
            raw,
            _raw_memory: memory,
            resources: struo_frontend::analysis::analysis_resource_pool(),
            memory: Mutex::default(),
        })
    }
}

impl DiscoveryHandoff {
    #[cfg(test)]
    pub fn capture<T: Serialize>(value: impl FnOnce() -> Result<T>) -> Result<Self> {
        Self::capture_with(|writer| Ok(serde_json::to_writer(writer, &value()?)?))
    }

    pub fn capture_with(
        value: impl FnOnce(&mut dyn std::io::Write) -> Result<()>,
    ) -> Result<Self> {
        let _memory = reserve(CAPTURE_MEMORY_BYTES)?;
        let mut bytes = Vec::new();
        value(&mut BoundedWriter {
            inner: &mut bytes,
            remaining: MAX_SNAPSHOT_BYTES,
        })
        .context("capturing invocation test discovery")?;
        let raw = RawValue::from_string(String::from_utf8(bytes)?)?;
        Ok(Self(Arc::new(Some(Retained::new(raw)?))))
    }

    pub fn restore<T: DeserializeOwned>(&self) -> Result<Option<T>> {
        let Some(retained) = self.0.as_ref() else {
            return Ok(None);
        };
        let mut state = retained.memory.lock().expect("discovery memory lock");
        anyhow::ensure!(
            state.sealed.is_none(),
            "invocation discovery was already imported for execution"
        );
        let memory = retained
            .resources
            .try_reserve_memory(retained.raw.get().len() as u64 * 16)
            .context("insufficient memory budget for invocation test discovery")?;
        let value = serde_json::from_str(retained.raw.get())
            .context("reading invocation test discovery")?;
        state.decoded.push(memory);
        Ok(Some(value))
    }

    pub fn is_present(&self) -> bool {
        self.0.is_some()
    }
}

impl Serialize for DiscoveryHandoff {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0
            .as_ref()
            .as_ref()
            .map(|retained| &retained.raw)
            .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Retained {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let _memory = reserve(CAPTURE_MEMORY_BYTES).map_err(serde::de::Error::custom)?;
        let raw = Box::<RawValue>::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

impl<'de> Deserialize<'de> for DiscoveryHandoff {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self(Arc::new(Option::<Retained>::deserialize(
            deserializer,
        )?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use struo_core::{ResourceLimits, ResourcePool};

    #[test]
    fn capture_admits_before_cloning_and_rejects_insufficient_memory() {
        let resources = Arc::new(ResourcePool::new(ResourceLimits::new(1, 1024)));
        struo_frontend::analysis::with_analysis_resources_blocking(resources, || {
            assert!(DiscoveryHandoff::capture(|| -> Result<String> {
                panic!("cloned discovery before admission")
            })
            .is_err());
            assert!(serde_json::from_str::<DiscoveryHandoff>("{}").is_err());
        });
    }

    #[test]
    fn large_workspace_discovery_reaches_a_worker_with_modest_memory() {
        let resources = Arc::new(ResourcePool::new(ResourceLimits::new(1, 256 << 20)));
        struo_frontend::analysis::with_analysis_resources_blocking(resources, || {
            let graph = "x".repeat(20 << 20);
            let snapshot = super::super::Configuration {
                discovery: DiscoveryHandoff::capture(|| Ok(&graph)).unwrap(),
                ..Default::default()
            }
            .snapshot()
            .unwrap();
            let worker = super::super::Configuration::read(snapshot.path()).unwrap();
            assert_eq!(
                worker
                    .discovery
                    .0
                    .as_ref()
                    .as_ref()
                    .unwrap()
                    .raw
                    .get()
                    .len(),
                graph.len() + 2
            );
        });
    }

    #[test]
    fn decoded_and_serialized_state_keep_their_reservations_until_last_owner_drops() {
        let limit = 256 * 1024 * 1024;
        let resources = Arc::new(ResourcePool::new(ResourceLimits::new(1, limit)));
        struo_frontend::analysis::with_analysis_resources_blocking(resources.clone(), || {
            let handoff = DiscoveryHandoff::capture(|| Ok("x".repeat(64 * 1024))).unwrap();
            let pressure = resources.try_reserve_memory(limit - 512 * 1024).unwrap();
            assert!(handoff.restore::<String>().is_err());
            drop(pressure);
            let restored: String = handoff.restore().unwrap().unwrap();
            let owner = handoff.clone();
            drop(handoff);
            assert!(resources.try_reserve_memory(limit - 512 * 1024).is_none());
            drop(restored);
            drop(owner);
            assert!(resources.try_reserve_memory(limit - 512 * 1024).is_some());
        });
    }
}
