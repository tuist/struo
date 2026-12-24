use std::collections::{BTreeMap, BTreeSet};

const MAX_JOURNAL_PATHS: usize = 16_384;

#[derive(Default)]
pub(super) struct Journal {
    generation: u64,
    valid_since: u64,
    paths: BTreeMap<String, u64>,
    generations: BTreeSet<(u64, String)>,
}

pub(super) fn push_record(journal: &mut Journal, generation: u64, paths: Option<BTreeSet<String>>) {
    if generation != journal.generation.saturating_add(1) {
        journal.paths.clear();
        journal.generations.clear();
        journal.valid_since = generation.saturating_sub(1);
    }
    journal.generation = generation;
    let Some(paths) = paths else {
        journal.paths.clear();
        journal.generations.clear();
        journal.valid_since = generation;
        return;
    };
    for path in paths {
        // A path changed in a queried window exactly when its latest change
        // follows the window's start. Repeated writes need no event history.
        if let Some(previous) = journal.paths.insert(path.clone(), generation) {
            journal.generations.remove(&(previous, path.clone()));
        }
        journal.generations.insert((generation, path));
        if journal.paths.len() > MAX_JOURNAL_PATHS {
            let (oldest, path) = journal.generations.pop_first().unwrap();
            journal.paths.remove(&path);
            journal.valid_since = journal.valid_since.max(oldest);
        }
    }
}

pub(super) fn changes_since(
    journal: &Journal,
    since_generation: u64,
    current_generation: u64,
) -> Option<Vec<String>> {
    if current_generation != journal.generation
        || since_generation > current_generation
        || since_generation < journal.valid_since
    {
        return None;
    }
    Some(
        journal
            .paths
            .iter()
            .filter(|(_, generation)| **generation > since_generation)
            .map(|(path, _)| path.clone())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_build_events_preserve_earlier_source_changes() {
        let mut journal = Journal::default();
        push_record(&mut journal, 1, Some(BTreeSet::from(["src/a".to_owned()])));
        for generation in 2..=20_000 {
            push_record(
                &mut journal,
                generation,
                Some(BTreeSet::from(["native/build/cache".to_owned()])),
            );
        }
        assert_eq!(
            changes_since(&journal, 0, 20_000),
            Some(vec!["native/build/cache".to_owned(), "src/a".to_owned()])
        );
        assert_eq!(
            changes_since(&journal, 19_999, 20_000),
            Some(vec!["native/build/cache".to_owned()])
        );
    }

    #[test]
    fn complete_ranges_reject_gaps_and_unknown_events() {
        let mut journal = Journal::default();
        push_record(&mut journal, 3, Some(BTreeSet::from(["src/a".to_owned()])));
        push_record(
            &mut journal,
            4,
            Some(BTreeSet::from(["src/a".to_owned(), "src/b".to_owned()])),
        );
        assert_eq!(
            changes_since(&journal, 2, 4),
            Some(vec!["src/a".to_owned(), "src/b".to_owned()])
        );
        assert_eq!(changes_since(&journal, 4, 4), Some(Vec::new()));
        assert_eq!(changes_since(&journal, 1, 4), None);
        assert_eq!(changes_since(&journal, 5, 4), None);
        assert_eq!(changes_since(&journal, 4, 5), None);
        push_record(&mut journal, 5, None);
        push_record(&mut journal, 6, Some(BTreeSet::from(["src/c".to_owned()])));
        assert_eq!(changes_since(&journal, 4, 6), None);
        assert_eq!(
            changes_since(&journal, 5, 6),
            Some(vec!["src/c".to_owned()])
        );
        push_record(&mut journal, 8, Some(BTreeSet::from(["src/d".to_owned()])));
        assert_eq!(changes_since(&journal, 6, 8), None);
        assert_eq!(
            changes_since(&journal, 7, 8),
            Some(vec!["src/d".to_owned()])
        );
    }

    #[test]
    fn distinct_path_limit_invalidates_only_windows_that_lost_history() {
        let mut journal = Journal::default();
        let paths = (0..MAX_JOURNAL_PATHS)
            .map(|index| format!("path/{index}"))
            .collect::<BTreeSet<_>>();
        push_record(&mut journal, 1, Some(paths.clone()));
        assert_eq!(
            changes_since(&journal, 0, 1),
            Some(paths.into_iter().collect())
        );
        push_record(&mut journal, 2, Some(BTreeSet::from(["path/0".to_owned()])));
        push_record(
            &mut journal,
            3,
            Some(BTreeSet::from(["overflow".to_owned()])),
        );
        assert_eq!(changes_since(&journal, 0, 3), None);
        assert_eq!(
            changes_since(&journal, 1, 3),
            Some(vec!["overflow".to_owned(), "path/0".to_owned()])
        );
        assert_eq!(
            changes_since(&journal, 2, 3),
            Some(vec!["overflow".to_owned()])
        );
        assert_eq!(changes_since(&journal, 3, 3), Some(Vec::new()));
        push_record(&mut journal, 4, Some(BTreeSet::from(["next".to_owned()])));
        assert_eq!(
            changes_since(&journal, 1, 4),
            Some(vec![
                "next".to_owned(),
                "overflow".to_owned(),
                "path/0".to_owned()
            ])
        );
        assert_eq!(changes_since(&journal, 3, 4), Some(vec!["next".to_owned()]));
    }
}
