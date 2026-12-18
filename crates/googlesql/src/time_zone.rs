#[cfg(feature = "std")]
std::thread_local! {
    static ZONE: core::cell::RefCell<Option<alloc::string::String>> = const { core::cell::RefCell::new(None) };
}

#[cfg(feature = "std")]
pub fn with_time_zone<R>(zone: &str, operation: impl FnOnce() -> R) -> R {
    struct Restore(Option<alloc::string::String>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ZONE.with(|value| *value.borrow_mut() = self.0.take());
        }
    }
    let previous = ZONE.with(|value| value.borrow_mut().replace(zone.into()));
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
    current().map(|zone| alloc::format!("'{}'", zone.replace('\'', "''")))
}
