//! The allocator's free pages handed back to the system on the core's events
//! (docs/spec/storage/arenas.md, Returned).

/// The core's last field, so its drop runs after every other field's and hands back the pages
/// they freed.
#[derive(Default)]
pub(crate) struct Pages {
    /// The last maintenance unit owed another.
    maintaining: bool,
}

impl Pages {
    /// Whether a maintenance pass ended: a unit that owed another, then one that owes none.
    pub(crate) fn maintained(&mut self, owes: bool) -> bool {
        let ended = self.maintaining && !owes;
        self.maintaining = owes;
        ended
    }
}

impl crate::Core {
    /// Hands back the engine's empty spans, then the host allocator's free pages.
    pub(crate) fn release_pages(&self) {
        if let Some(handlers) = &self.handlers {
            handlers.release();
        }
        release();
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        release();
    }
}

#[cfg(target_vendor = "apple")]
pub(crate) fn release() {
    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    }
    // SAFETY: a null zone asks libmalloc to examine every zone, and a goal of 0 asks for all it
    // can; the call takes no pointer of ours.
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) fn release() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    // SAFETY: glibc's `malloc_trim` takes a byte count and no pointer.
    unsafe { malloc_trim(0) };
}

#[cfg(target_os = "android")]
pub(crate) fn release() {
    /// bionic's `M_PURGE`: scudo (Android 11 on) and jemalloc (Android 10) release their free
    /// pages; earlier releases answer 0 and keep them.
    const M_PURGE: i32 = -101;
    unsafe extern "C" {
        fn mallopt(param: i32, value: i32) -> i32;
    }
    // SAFETY: bionic's `mallopt` takes two integers and no pointer.
    unsafe { mallopt(M_PURGE, 0) };
}

#[cfg(not(any(
    target_vendor = "apple",
    target_os = "android",
    all(target_os = "linux", target_env = "gnu")
)))]
pub(crate) const fn release() {}
