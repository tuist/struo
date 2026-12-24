use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::time::UNIX_EPOCH;

use anyhow::Result;
use struo_cas::Digest;
use struo_core::LocalStateTransaction;
use struo_frontend::analysis::DeclaredLocalState;

type Inputs = BTreeMap<String, (Digest, u64)>;

pub(super) fn validate(
    workspace: &Path,
    state: &DeclaredLocalState,
    transaction: &LocalStateTransaction,
) -> Result<()> {
    if state.timestamp_inputs.is_empty() {
        return Ok(());
    }
    let mut current = Inputs::new();
    for path in &state.timestamp_inputs {
        let absolute = workspace.join(path);
        let digest = struo_core::digest_source_path(workspace, path)?;
        let modified = std::fs::metadata(absolute)?
            .modified()?
            .duration_since(UNIX_EPOCH)?
            .as_secs();
        current.insert(path.clone(), (digest, modified));
    }
    let record = workspace.join(&state.path).join(".struo-inputs.json");
    let previous = match std::fs::File::open(&record) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
            serde_json::from_slice::<Inputs>(&bytes).ok()
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let reusable = previous.as_ref().is_some_and(|previous| {
        previous.len() == current.len()
            && current.iter().all(|(path, (digest, modified))| {
                previous
                    .get(path)
                    .is_some_and(|(old_digest, old_modified)| {
                        digest == old_digest || modified > old_modified
                    })
            })
    });
    if !reusable {
        transaction.reset()?;
        tracing::debug!(
            state = state.path,
            "reset timestamp-dependent compiler state"
        );
    }
    let mut file = tempfile::NamedTempFile::new_in(record.parent().unwrap())?;
    file.write_all(&serde_json::to_vec(&current)?)?;
    file.as_file().sync_all()?;
    file.persist(record)?;
    Ok(())
}
