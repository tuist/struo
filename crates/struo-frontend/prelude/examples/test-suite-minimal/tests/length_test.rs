use hello::greeting;

#[test]
fn greeting_has_five_letters() {
    assert_eq!(greeting().len(), 5);
}
