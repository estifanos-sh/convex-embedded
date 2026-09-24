#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let first = merge::decode_group(data);
    let second = merge::decode_group(data);
    assert_eq!(first, second, "decoding is deterministic");
});
