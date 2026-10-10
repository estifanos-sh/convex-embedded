//! Bytes across the module boundary. A request is a block the host allocated in linear memory and
//! the call takes; a reply is a block the call leaves behind, its length in its first four bytes,
//! until the host reads it and releases it.

/// The width of a reply block's length prefix.
const PREFIX: usize = 4;

/// A block of `len` bytes for the host to write a request into.
#[unsafe(no_mangle)]
pub extern "C" fn binding_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast::<u8>()
}

/// Releases a reply block.
///
/// # Safety
///
/// `reply` must be a block a call returned, released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn binding_release(reply: *mut u8) {
    if reply.is_null() {
        return;
    }
    // SAFETY: a reply block starts with its payload length and was leaked whole by `leak`.
    unsafe {
        let len = u32::from_le_bytes(*reply.cast::<[u8; PREFIX]>());
        let whole = PREFIX + usize::try_from(len).unwrap_or(0);
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
            reply, whole,
        )));
    }
}

/// The request block the host wrote, taken back from it.
///
/// # Safety
///
/// `request` and `len` must name a block `binding_alloc` returned, handed over once.
pub(crate) unsafe fn request(request: *mut u8, len: usize) -> Box<[u8]> {
    if request.is_null() {
        return Box::default();
    }
    // SAFETY: the block was leaked by `binding_alloc` at exactly this length.
    unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(request, len)) }
}

/// `body` framed for the host in place: its length, `head`, then `body`, moved within its own
/// allocation, which every encoded reply and call leaves room for (`binding::FRAME`).
pub(crate) fn frame(mut body: Vec<u8>, head: &[u8]) -> Box<[u8]> {
    let end = body.len();
    let at = PREFIX + head.len();
    let len = u32::try_from(head.len() + end).unwrap_or(u32::MAX);
    body.resize(at + end, 0);
    body.copy_within(..end, at);
    body[..PREFIX].copy_from_slice(&len.to_le_bytes());
    body[PREFIX..at].copy_from_slice(head);
    body.into_boxed_slice()
}

/// A block left in linear memory for the host until it releases it.
pub(crate) fn leak(block: Box<[u8]>) -> *mut u8 {
    Box::into_raw(block).cast::<u8>()
}

/// A reply left in linear memory for the host: its length, then its bytes.
pub(crate) fn reply(reply: Vec<u8>) -> *mut u8 {
    leak(frame(reply, &[]))
}
