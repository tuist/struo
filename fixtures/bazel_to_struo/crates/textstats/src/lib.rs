//! Word statistics shared by the wordstats binary.

mod words;

pub use words::words;

use std::collections::BTreeMap;

/// Counts every word in `text`, case-insensitively.
pub fn frequencies(text: &str) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for word in words(text) {
        *counts.entry(word).or_insert(0) += 1;
    }
    counts
}

/// Returns the `n` most frequent words, ties broken alphabetically.
pub fn top_words(text: &str, n: usize) -> Vec<(String, usize)> {
    let mut ranked: Vec<_> = frequencies(text).into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked.truncate(n);
    ranked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_case_insensitively() {
        let counts = frequencies("Build build BUILD cache");
        assert_eq!(counts["build"], 3);
        assert_eq!(counts["cache"], 1);
    }

    #[test]
    fn breaks_ties_alphabetically() {
        assert_eq!(
            top_words("b a c a b", 2),
            vec![("a".to_string(), 2), ("b".to_string(), 2)]
        );
    }
}
