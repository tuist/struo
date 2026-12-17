/// Splits `text` into lowercase words, dropping punctuation.
pub fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|word| word.trim_matches('\'').to_lowercase())
        .filter(|word| !word.is_empty())
}

#[cfg(test)]
mod tests {
    #[test]
    fn drops_punctuation() {
        let words: Vec<_> = super::words("Hello, world! It's 'fine'.").collect();
        assert_eq!(words, ["hello", "world", "it's", "fine"]);
    }
}
