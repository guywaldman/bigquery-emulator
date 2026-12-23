#[cfg(feature = "std")]
use alloc::sync::Arc;

#[cfg(feature = "std")]
std::thread_local! {
    static CALLBACK: core::cell::RefCell<Option<Arc<dyn Fn() -> bool + Send + Sync>>> = core::cell::RefCell::new(None);
}

#[cfg(feature = "std")]
pub fn with_cancellation<R>(
    callback: Arc<dyn Fn() -> bool + Send + Sync>,
    operation: impl FnOnce() -> R,
) -> R {
    struct Restore(Option<Arc<dyn Fn() -> bool + Send + Sync>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CALLBACK.with(|slot| *slot.borrow_mut() = self.0.take());
        }
    }
    let previous = CALLBACK.with(|slot| slot.borrow_mut().replace(callback));
    let _restore = Restore(previous);
    operation()
}

#[inline]
pub(crate) fn check() -> Result<(), &'static str> {
    #[cfg(feature = "std")]
    if CALLBACK.with(|slot| slot.borrow().as_ref().is_some_and(|callback| callback())) {
        return Err("query cancelled");
    }
    Ok(())
}
