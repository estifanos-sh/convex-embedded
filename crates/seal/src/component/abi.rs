//! docs/engineering/shape.yaml, Engines

use std::cell::RefCell;

use super::wire::served;

thread_local! {
    static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
extern "C" fn room(len: usize) -> *mut u8 {
    BUFFER.with_borrow_mut(|buffer| {
        buffer.clear();
        buffer.resize(len, 0);
        buffer.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
extern "C" fn call() -> *const u8 {
    BUFFER.with_borrow_mut(|buffer| {
        let mut answer = served(buffer);
        let length = u32::try_from(answer.len()).unwrap_or(u32::MAX);
        answer.splice(0..0, length.to_le_bytes());
        *buffer = answer;
        buffer.as_ptr()
    })
}
