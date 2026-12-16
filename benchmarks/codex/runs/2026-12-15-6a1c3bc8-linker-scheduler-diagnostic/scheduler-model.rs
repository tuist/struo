use std::collections::{HashMap, HashSet};
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use rustc_hash::FxHashMap;

fn main() {
    let definitions: Vec<String> = (0..1200).map(|n| format!("definition/manifest-{n}.toml")).collect();
    let targets: Vec<String> = (0..2000).map(|n| format!("workspace/target-{n}")).collect();
    let reachable: HashSet<String> = definitions.iter().chain(&targets).cloned().collect();
    let outcomes: HashMap<String, ()> = definitions.iter().step_by(3).cloned().map(|name| (name, ())).chain([("unreachable".into(), ())]).collect();
    for round in 0..13 {
        for fused in if round % 2 == 0 { [false, true] } else { [true, false] } {
            let mut dependents: FxHashMap<String, Vec<Arc<str>>> = reachable.iter().map(|name| (name.clone(), Vec::new())).collect();
            let mut remaining_deps = FxHashMap::default();
            let unselected = "unreachable".to_owned();
            let started = Instant::now();
            for target in &targets {
                let label: Arc<str> = Arc::from(target.as_str());
                let mut count = 0;
                if fused {
                    for dep in definitions.iter().chain([&unselected]) {
                        let Some(dependents) = dependents.get_mut(dep) else { continue; };
                        count += usize::from(!outcomes.contains_key(dep));
                        dependents.push(Arc::clone(&label));
                    }
                } else {
                    for dep in definitions.iter().chain([&unselected]).filter(|dep| reachable.contains(*dep)) {
                        count += usize::from(!outcomes.contains_key(dep));
                        dependents.get_mut(dep).unwrap().push(Arc::clone(&label));
                    }
                }
                remaining_deps.insert(target.clone(), count);
            }
            let elapsed = started.elapsed().as_secs_f64();
            assert!(remaining_deps.values().all(|count| *count == 800));
            assert_eq!(remaining_deps.len(), 2000);
            assert!(!dependents.contains_key("unreachable"));
            for name in &definitions {
                let parents = &dependents[name];
                assert_eq!(parents.len(), targets.len());
                assert!(parents.iter().zip(&targets).all(|(actual, expected)| actual.as_ref() == expected));
            }
            assert!(targets.iter().all(|name| dependents[name].is_empty()));
            black_box(dependents);
            println!("{{\"round\":{round},\"fused\":{fused},\"seconds\":{elapsed},\"edges\":2400000,\"correct\":true}}");
        }
    }
}
