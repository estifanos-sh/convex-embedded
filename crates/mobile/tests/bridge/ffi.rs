use std::ptr;

use convex_embedded_mobile::{cem_clock_read_value, cem_open_path};

#[test]
fn null_error_pointer_drops_failures_without_crossing_the_ffi() {
    // SAFETY: null is explicitly accepted for the error out-pointer, and a null path is a
    // deliberate invalid input covered by `cem_open_path`'s validation.
    let handle = unsafe { cem_open_path(ptr::null(), ptr::null(), ptr::null(), ptr::null_mut()) };
    assert_eq!(handle, 0);

    // SAFETY: any integer is a valid opaque handle input and null is accepted for errors.
    let clock = unsafe { cem_clock_read_value(u64::MAX, ptr::null_mut()) };
    assert!(clock.is_nan());
}
