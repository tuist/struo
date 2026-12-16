use std::collections::BTreeSet;
use std::hint::black_box;
use std::ops::Bound::{Included, Unbounded};
use std::path::{Path, PathBuf};
use std::time::Instant;

include!("path-ancestor-function.rs");

fn original(paths: &BTreeSet<PathBuf>, candidate: &Path) -> bool {
    candidate.ancestors().any(|parent| paths.contains(parent))
}

fn next(state: &mut u64, limit: usize) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state as usize) % limit
}

fn main() {
    let names = ["a", "ab", "a-", "b", "z", ".", "..", "A", "0", ".cache"];
    let mut random = 0x123456789abcdef_u64;
    let mut cases = 0;
    for trial in 0..4000 {
        let mut paths = BTreeSet::new();
        for _ in 0..next(&mut random, 48) {
            let mut path = PathBuf::from("/");
            for _ in 0..1 + next(&mut random, 6) {
                path.push(names[next(&mut random, names.len())]);
            }
            if path != Path::new("/") || trial % 100 == 0 {
                paths.insert(path);
            }
        }
        for query in 0..64 {
            let mut candidate = if query % 2 == 0 && !paths.is_empty() {
                paths.iter().nth(next(&mut random, paths.len())).unwrap().clone()
            } else {
                PathBuf::from("/")
            };
            for _ in 0..next(&mut random, 9) {
                candidate.push(names[next(&mut random, names.len())]);
            }
            assert_eq!(has_ancestor(&paths, &candidate), original(&paths, &candidate), "{paths:?}: {candidate:?}");
            cases += 1;
        }
    }
    println!("{{\"validation_cases\":{cases},\"correct\":true}}");
    if std::env::args().any(|arg| arg == "--validate-only") {
        return;
    }

    let base = Path::new("/home/user/workspace/repo/.struo/benchmarks/checkout/.struo/out");
    let mut paths: BTreeSet<_> = (0..8000).map(|i| base.join(format!("target-{i:05}/artifact.bin"))).collect();
    paths.insert(base.join("ancestor"));
    paths.insert(base.join("ancestor/earlier/leaf"));
    let queries: Vec<_> = (0..160000).map(|i| match i % 4 {
        0 => base.join(format!("target-{:05}/artifact.bin/child", i % 8000)),
        1 => base.join(format!("target-{:05}/sibling.bin", i % 8000)),
        2 => base.join("ancestor/later/child"),
        _ => base.join(format!("unrelated-{:05}/output/file", i % 8000)),
    }).collect();
    let expected = queries.iter().filter(|path| original(&paths, path)).count();
    assert_eq!(expected, 80000);
    for round in 0..9 {
        for patched in if round % 2 == 0 { [false, true] } else { [true, false] } {
            let started = Instant::now();
            let count = queries.iter().filter(|path| {
                if patched { has_ancestor(black_box(&paths), black_box(path)) }
                else { original(black_box(&paths), black_box(path)) }
            }).count();
            let seconds = started.elapsed().as_secs_f64();
            assert_eq!(count, expected);
            println!("{{\"round\":{round},\"patched\":{patched},\"seconds\":{seconds},\"queries\":160000,\"correct\":true}}");
        }
    }
}
