#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(update) = merge::Update::decode(data) {
        for frame in update.frames() {
            let _ = merge::decode_group(frame);
        }
    }
});
