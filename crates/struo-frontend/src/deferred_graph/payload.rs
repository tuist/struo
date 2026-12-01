pub(super) fn argument_bytes(value: &serde_json::Value, limit: usize) -> anyhow::Result<usize> {
    let mut remaining = limit;
    let mut charge = |bytes| -> anyhow::Result<()> {
        remaining = remaining.checked_sub(bytes).ok_or_else(|| {
            anyhow::anyhow!("deferred graph continuation argument budget exceeded")
        })?;
        Ok(())
    };
    charge(512)?;
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            serde_json::Value::String(text) => charge(text.len())?,
            serde_json::Value::Array(values) => {
                charge(values.len().saturating_mul(512))?;
                pending.extend(values);
            }
            serde_json::Value::Object(values) => {
                for key in values.keys() {
                    charge(512_usize.saturating_add(key.len()))?;
                }
                pending.extend(values.values());
            }
            _ => {}
        }
    }
    Ok(limit - remaining)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cumulative_snapshots_share_one_continuation_budget() {
        let mut args = serde_json::json!({"files": {}, "entries": []});
        for index in 0..3 {
            args["files"][format!("metadata-{index}")] = "x".repeat(200).into();
            args["entries"]
                .as_array_mut()
                .unwrap()
                .push(format!("source-{index}.txt").into());
            let result = argument_bytes(&args, 4096);
            assert_eq!(result.is_ok(), index < 2);
        }
    }

    #[test]
    fn container_entries_and_utf8_text_are_charged_at_the_boundary() {
        let args = serde_json::json!({"é": [null, "🦀"]});
        assert_eq!(argument_bytes(&args, 2054).unwrap(), 2054);
        assert!(argument_bytes(&args, 2053).is_err());
        let entries = serde_json::Value::Array(vec![serde_json::Value::Null; 100]);
        assert!(argument_bytes(&entries, 1024).is_err());
    }

    #[test]
    fn singleton_objects_include_minimum_container_allocation_headroom() {
        let args = serde_json::Value::Array(vec![serde_json::json!({"": null}); 8]);
        assert!(argument_bytes(&args, 8192).is_err());
        assert_eq!(argument_bytes(&args, 8704).unwrap(), 8704);
    }
}
