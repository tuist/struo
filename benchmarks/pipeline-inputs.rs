// From the repo root: rustc -O --edition 2024 benchmarks/pipeline-inputs.rs -o /tmp/pipeline-inputs
// Verify overlap equivalence: /tmp/pipeline-inputs verify
// Compare one batch: hyperfine '/tmp/pipeline-inputs scan' '/tmp/pipeline-inputs dedup' '/tmp/pipeline-inputs index'
#[allow(dead_code)]
#[path = "../crates/struo-cli/src/commands/graph/analysis/pipeline/output_index.rs"]
mod output_index;

use std::collections::{BTreeSet, HashSet};
use std::hint::black_box;
use std::path::Path;

use output_index::OutputIndex;

fn scan<'a>(inputs: impl Iterator<Item = &'a str>, outputs: &'a [&str]) -> BTreeSet<&'a str> {
    inputs
        .flat_map(|input| {
            outputs.iter().copied().filter(move |output| {
                let (input, output) = (Path::new(input), Path::new(output));
                input.starts_with(output) || output.starts_with(input)
            })
        })
        .collect()
}

fn indexed<'a>(inputs: HashSet<&'a str>, index: &'a OutputIndex<&str>) -> BTreeSet<&'a str> {
    inputs
        .into_iter()
        .flat_map(|input| index.overlapping(Path::new(input)).copied())
        .collect()
}

fn main() {
    const BATCH_SIZE: usize = 16;
    let mut headers = (0..2_997)
        .map(|i| format!("Sources/Headers/Group{}/Header{i}.h", i % 20))
        .collect::<Vec<_>>();
    headers.extend([
        "Build/Producer/library.a".into(),
        "Build/Producer/Tree/child.h".into(),
        "Build/Producer/GeneratedHeaders".into(),
    ]);
    let inputs = || {
        (0..BATCH_SIZE)
            .flat_map(|_| &headers)
            .map(|input| black_box(input.as_str()))
    };
    let mut outputs = (0..397)
        .map(|i| format!("Build/Producer/Objects/{i}.o"))
        .collect::<Vec<_>>();
    outputs.extend([
        "Build/Producer/library.a".into(),
        "Build/Producer/Tree".into(),
        "Build/Producer/GeneratedHeaders/generated.h".into(),
    ]);
    let outputs = outputs.iter().map(String::as_str).collect::<Vec<_>>();
    let mut index = OutputIndex::default();
    for &output in &outputs {
        index.insert(Path::new(output), output);
    }

    let matches = match std::env::args().nth(1).as_deref() {
        Some("scan") => scan(inputs(), &outputs),
        Some("dedup") => scan(inputs().collect::<HashSet<_>>().into_iter(), &outputs),
        Some("index") => indexed(inputs().collect(), &index),
        Some("verify") => {
            let expected = scan(inputs(), &outputs);
            assert_eq!(
                scan(inputs().collect::<HashSet<_>>().into_iter(), &outputs),
                expected
            );
            assert_eq!(indexed(inputs().collect(), &index), expected);
            assert_eq!(expected.len(), 3);
            expected
        }
        _ => panic!("expected scan, dedup, index or verify"),
    };
    black_box(matches);
}
