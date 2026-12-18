#[test]
fn nested_reducers_do_not_expand_exponentially() {
    let mut value = "x".to_owned();
    for _ in 0..6 {
        value = format!("ARRAY_REDUCE([1], 0, (a,x)->a+{value})");
    }
    let sql = format!("SELECT ARRAY_REDUCE([1], 0, (a,x)->a+{value})");
    let (translated, _) = googlesql::translate("p", None, &sql).unwrap();
    assert!(
        translated.len() < 25_000,
        "translated length: {}",
        translated.len()
    );
}
