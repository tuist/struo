use greeting::greeting;

#[test]
fn greets_with_the_answer_from_c() {
    assert!(greeting("parity").starts_with("Hello, parity! The answer is 42"));
}
