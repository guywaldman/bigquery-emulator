#![cfg(feature = "std")]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[test]
fn cancellation_interrupts_translation_and_restores_scope() {
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let sql = format!("SELECT {} = 1", "1 + ".repeat(10000));
    let result = googlesql::with_cancellation(
        Arc::new(move || calls.fetch_add(1, Ordering::Relaxed) >= 20),
        || googlesql::translate("p", None, &sql),
    );
    assert_eq!(result, Err("query cancelled"));
    assert!(count.load(Ordering::Relaxed) >= 20);
    assert!(googlesql::translate("p", None, "SELECT 1").is_ok());
}

#[test]
fn nested_cancellation_scope_restores_outer_callback() {
    googlesql::with_cancellation(Arc::new(|| true), || {
        assert!(
            googlesql::with_cancellation(Arc::new(|| false), || googlesql::translate(
                "p", None, "SELECT 1"
            ))
            .is_ok()
        );
        assert_eq!(
            googlesql::translate("p", None, "SELECT 1"),
            Err("query cancelled")
        );
    });
    assert!(googlesql::translate("p", None, "SELECT 1").is_ok());
}

#[test]
fn scope_is_restored_after_panic() {
    let _ = std::panic::catch_unwind(|| {
        googlesql::with_cancellation(Arc::new(|| true), || panic!("test"));
    });
    assert!(googlesql::translate("p", None, "SELECT 1").is_ok());
}
