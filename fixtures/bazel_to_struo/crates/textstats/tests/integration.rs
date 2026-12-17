#[test]
fn ranks_a_paragraph() {
    let text = "the cache hit, the cache miss, the build";
    let top = textstats::top_words(text, 3);
    assert_eq!(
        top,
        vec![
            ("the".to_string(), 3),
            ("cache".to_string(), 2),
            ("build".to_string(), 1),
        ]
    );
}

#[test]
fn empty_text_has_no_words() {
    assert!(textstats::top_words("  ...  ", 5).is_empty());
}
