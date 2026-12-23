#[cfg(feature = "std")]
std::thread_local! {
    static ZONE: core::cell::RefCell<Option<alloc::string::String>> = const { core::cell::RefCell::new(None) };
}

#[cfg(feature = "std")]
pub fn with_time_zone<R>(zone: &str, operation: impl FnOnce() -> R) -> R {
    with_sql(alloc::format!("'{}'", zone.replace('\'', "''")), operation)
}

#[cfg(feature = "std")]
pub fn with_session_time_zone<R>(operation: impl FnOnce() -> R) -> R {
    with_sql(
        "coalesce(getvariable('__bq_time_zone'), 'UTC')".into(),
        operation,
    )
}

#[cfg(feature = "std")]
fn with_sql<R>(sql: alloc::string::String, operation: impl FnOnce() -> R) -> R {
    struct Restore(Option<alloc::string::String>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ZONE.with(|value| *value.borrow_mut() = self.0.take());
        }
    }
    let previous = ZONE.with(|value| value.borrow_mut().replace(sql));
    let _restore = Restore(previous);
    operation()
}

pub(crate) fn current() -> Option<alloc::string::String> {
    #[cfg(feature = "std")]
    {
        ZONE.with(|value| value.borrow().clone())
    }
    #[cfg(not(feature = "std"))]
    {
        None
    }
}

pub(crate) fn sql() -> Option<alloc::string::String> {
    current()
}
