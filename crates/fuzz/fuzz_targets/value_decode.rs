#![no_main]

use libfuzzer_sys::fuzz_target;

// The value decoder admits only canonical bytes: whatever it reads encodes back to exactly them.
fuzz_target!(|data: &[u8]| {
    if let Ok(value) = value::Value::decode(data) {
        assert_eq!(value.encode(), data);
    }
});
