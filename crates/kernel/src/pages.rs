//! docs/spec/runtime/kernel.yaml, Trimmed; docs/spec/storage/arenas.md, Returned

/// docs/spec/runtime/kernel.yaml, Trimmed
#[derive(Default)]
pub(crate) struct Pages {
    /// docs/spec/runtime/kernel.yaml, Trimmed
    maintaining: bool,
}

impl Pages {
    /// docs/spec/runtime/kernel.yaml, Trimmed
    pub(crate) fn maintained(&mut self, owes: bool) -> bool {
        let ended = self.maintaining && !owes;
        self.maintaining = owes;
        ended
    }
}

impl crate::open::Open {
    /// docs/spec/search/vector.yaml, Pressure
    pub(crate) fn pressed(&self) {
        self.store.pressed();
        self.release_pages();
    }

    /// docs/spec/runtime/kernel.yaml, Trimmed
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
    // SAFETY: docs/spec/runtime/kernel.yaml, Trimmed
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) fn release() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    // SAFETY: docs/spec/runtime/kernel.yaml, Trimmed
    unsafe { malloc_trim(0) };
}

#[cfg(target_os = "android")]
pub(crate) fn release() {
    /// docs/spec/runtime/kernel.yaml, Trimmed
    const M_PURGE: i32 = -101;
    unsafe extern "C" {
        fn mallopt(param: i32, value: i32) -> i32;
    }
    // SAFETY: docs/spec/runtime/kernel.yaml, Trimmed
    unsafe { mallopt(M_PURGE, 0) };
}

#[cfg(not(any(
    target_vendor = "apple",
    target_os = "android",
    all(target_os = "linux", target_env = "gnu")
)))]
pub(crate) const fn release() {}
