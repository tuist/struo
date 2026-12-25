use std::mem::size_of;
use std::sync::Arc;

use struo_foundation::{ResourcePermit, ResourcePool};

use super::{LoadingData, LoadingInputs, LoadingMembership, ADMISSION_BYTES};
use crate::Result;

#[derive(Debug)]
pub(super) struct Memory {
    resources: Arc<ResourcePool>,
    permit: ResourcePermit,
    bytes: u64,
}

impl Memory {
    pub(super) fn reserve() -> Result<Self> {
        Ok(Self {
            resources: crate::analysis::analysis_resource_pool(),
            permit: super::reserve()?,
            bytes: ADMISSION_BYTES,
        })
    }

    pub(super) fn belongs_to(&self, resources: &Arc<ResourcePool>) -> bool {
        self.permit.belongs_to(resources)
    }

    pub(super) fn expand(&mut self) -> Result<()> {
        if self.bytes < ADMISSION_BYTES {
            let permit = self
                .resources
                .try_reserve_memory(ADMISSION_BYTES)
                .ok_or_else(|| {
                    super::changed("insufficient memory to mutate retained loading inputs")
                })?;
            self.permit = permit;
            self.bytes = ADMISSION_BYTES;
        }
        Ok(())
    }
}

impl LoadingInputs {
    pub(crate) fn compact(&self) {
        let Some(memory) = &self.0.admission else {
            return;
        };
        let bytes = retained_bytes(&self.0);
        let mut memory = memory.lock().expect("loading memory lock");
        if bytes < memory.bytes {
            // The old charge remains live until the replacement is admitted.
            if let Some(permit) = memory.resources.try_reserve_memory(bytes) {
                memory.permit = permit;
                memory.bytes = bytes;
            }
        }
    }
}

fn text(value: &String) -> u64 {
    (value.capacity() as u64).saturating_add(64)
}

fn texts(values: &Vec<String>) -> u64 {
    let backing = (values.capacity() as u64)
        .saturating_mul(size_of::<String>() as u64)
        .saturating_add(64);
    values
        .iter()
        .fold(backing, |bytes, value| bytes.saturating_add(text(value)))
}

fn retained_bytes(data: &LoadingData) -> u64 {
    // Charge a whole BTree node per entry, allowing sixteen slots and edges
    // (std's nodes have eleven slots), plus allocation and Arc bookkeeping.
    let node = (16 * (size_of::<(String, Option<String>)>() + size_of::<usize>()) + 128) as u64;
    let mut bytes = (size_of::<LoadingData>() as u64).saturating_add(1024);
    for (path, digest) in &data.files {
        bytes = bytes.saturating_add(node).saturating_add(text(path));
        if let Some(digest) = digest {
            bytes = bytes.saturating_add(text(digest));
        }
    }
    for path in data.paths.keys() {
        bytes = bytes.saturating_add(node).saturating_add(text(path));
    }
    bytes = bytes.saturating_add(
        (data.membership.capacity() as u64).saturating_mul(size_of::<LoadingMembership>() as u64),
    );
    for membership in &data.membership {
        let (strings, lists): (&[&String], &[&Vec<String>]) = match membership {
            LoadingMembership::Modules { root, paths } => (&[root], &[paths]),
            LoadingMembership::ResolverFiles {
                root,
                package,
                include,
                exclude,
                paths,
            } => (&[root, package], &[include, exclude, paths]),
            LoadingMembership::NativeProjects {
                root,
                projects,
                exclude,
                schemas,
                matches,
            } => (&[root, schemas, matches], &[projects, exclude]),
        };
        for value in strings {
            bytes = bytes.saturating_add(text(value));
        }
        for values in lists {
            bytes = bytes.saturating_add(texts(values));
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn validated_records_keep_unused_string_and_vector_capacity_charged() {
        let pool = Arc::new(ResourcePool::new(struo_foundation::ResourceLimits::new(
            1,
            384 << 20,
        )));
        crate::analysis::with_analysis_resources_blocking(pool.clone(), || {
            let temp = tempfile::tempdir().unwrap();
            let text = |value: &str| {
                let mut allocated = String::with_capacity(1 << 20);
                allocated.push_str(value);
                allocated
            };
            let paths = || Vec::<String>::with_capacity(super::super::MAX_ENTRIES);
            let mut data = LoadingData {
                admission: Some(Mutex::new(Memory::reserve().unwrap())),
                ..LoadingData::default()
            };
            let root = temp.path().to_str().unwrap();
            data.files.insert(text(&format!("{root}/missing")), None);
            data.paths.insert(text(&format!("{root}/absent")), false);
            data.membership = vec![
                LoadingMembership::Modules {
                    root: text(root),
                    paths: paths(),
                },
                LoadingMembership::ResolverFiles {
                    root: text(root),
                    package: text(""),
                    include: paths(),
                    exclude: paths(),
                    paths: paths(),
                },
                LoadingMembership::NativeProjects {
                    root: text(root),
                    projects: paths(),
                    exclude: paths(),
                    schemas: text("[]"),
                    matches: text("[]"),
                },
            ];
            let backing =
                8 * (1_u64 << 20) + 6 * (super::super::MAX_ENTRIES * size_of::<String>()) as u64;
            let loading = LoadingInputs(Arc::new(data));
            loading.validate_current().unwrap();
            assert!(pool
                .try_reserve_memory(pool.limits().memory_bytes - backing + 4096)
                .is_none());
            assert!(pool
                .try_reserve_memory(pool.limits().memory_bytes - backing - (1 << 20))
                .is_some());
            drop(loading);
            assert!(pool
                .try_reserve_memory(pool.limits().memory_bytes - 1024)
                .is_some());
        });
    }
}
