//! The browser race's entry: a C ABI over one field. Text crosses as UTF-8 in buffers the page
//! allocates; a save or a text lands in one result buffer the page reads through `race_result`.
//! Every call answers a length or byte count, or -1 when the field refused. The page supplies the
//! entropy a rope seeds its skip list from as the import `env.race_entropy`.

use std::cell::RefCell;

use crate::Ours;

thread_local! {
    static FIELD: RefCell<Option<Ours>> = const { RefCell::new(None) };
    static RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    /// Fills `length` bytes at `pointer` from `crypto.getRandomValues`.
    fn race_entropy(pointer: *mut u8, length: usize);
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "getrandom's custom backend has its signature"
)]
fn entropy(bytes: &mut [u8]) -> Result<(), getrandom02::Error> {
    // SAFETY: `bytes` is valid for its length, which is all the page writes.
    unsafe { race_entropy(bytes.as_mut_ptr(), bytes.len()) };
    Ok(())
}

getrandom02::register_custom_getrandom!(entropy);

/// # Safety
/// `pointer` is valid for `length` bytes.
unsafe fn bytes<'a>(pointer: *const u8, length: usize) -> &'a [u8] {
    if length == 0 {
        &[]
    } else {
        // SAFETY: the caller's contract.
        unsafe { std::slice::from_raw_parts(pointer, length) }
    }
}

fn answer(bytes: Vec<u8>) -> i32 {
    let length = i32::try_from(bytes.len()).unwrap_or(-1);
    RESULT.with_borrow_mut(|result| *result = bytes);
    length
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn race_alloc(length: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; length.max(1)].into_boxed_slice()).cast::<u8>()
}

/// # Safety
/// `pointer` came from `race_alloc(length)` and is freed once.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn race_free(pointer: *mut u8, length: usize) {
    // SAFETY: the caller's contract.
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(pointer, length.max(1))) });
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn race_result() -> *const u8 {
    RESULT.with_borrow(Vec::as_ptr)
}

/// Starts an empty field in place of any other.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn race_open() {
    FIELD.with_borrow_mut(|field| *field = Some(Ours::new()));
}

/// Drops the field and the result buffer, so the module holds nothing of it.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn race_close() {
    FIELD.with_borrow_mut(|field| *field = None);
    RESULT.with_borrow_mut(|result| *result = Vec::new());
}

/// Sequences one patch against the head; answers its feed entry's bytes.
///
/// # Safety
/// `pointer` is valid for `length` bytes of UTF-8.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn race_apply(
    index: u32,
    remove: u32,
    pointer: *const u8,
    length: usize,
) -> i32 {
    // SAFETY: the caller's contract.
    let Ok(insert) = std::str::from_utf8(unsafe { bytes(pointer, length) }) else {
        return -1;
    };
    FIELD.with_borrow_mut(|field| {
        field
            .as_mut()
            .and_then(|field| {
                i32::try_from(field.apply(index as usize, remove as usize, insert)).ok()
            })
            .unwrap_or(-1)
    })
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn race_save() -> i32 {
    let saved = FIELD.with_borrow(|field| field.as_ref().map(Ours::save));
    saved.map_or(-1, answer)
}

/// Replaces the field with the one a save holds.
///
/// # Safety
/// `pointer` is valid for `length` bytes.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn race_load(pointer: *const u8, length: usize) -> i32 {
    // SAFETY: the caller's contract.
    let saved = unsafe { bytes(pointer, length) };
    FIELD.with_borrow_mut(|field| {
        *field = Ours::load(saved);
        if field.is_some() {
            0
        } else {
            -1
        }
    })
}

/// The text the field renders, as UTF-8 in the result buffer.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn race_text() -> i32 {
    let text = FIELD.with_borrow(|field| field.as_ref().map(Ours::text));
    text.map_or(-1, |text| answer(text.into_bytes()))
}
