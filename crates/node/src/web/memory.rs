//! docs/spec/runtime/addon.yaml, Blocks

use binding::Message;
use zeroize::Zeroize as _;

/// docs/spec/runtime/addon.yaml, Blocks
#[unsafe(no_mangle)]
pub extern "C" fn binding_alloc(len: usize) -> *mut u8 {
    Box::into_raw(Box::<[u8]>::new_uninit_slice(len)).cast::<u8>()
}

/// # Safety
/// docs/spec/sync/contracts.yaml, Handed; docs/spec/runtime/addon.yaml, Blocks
#[unsafe(no_mangle)]
pub unsafe extern "C" fn binding_realloc(block: *mut u8, len: usize, new_len: usize) -> *mut u8 {
    if block.is_null() || len == 0 {
        return binding_alloc(new_len);
    }
    // SAFETY: docs/spec/runtime/addon.yaml, Blocks
    let layout = unsafe { std::alloc::Layout::from_size_align_unchecked(len, 1) };
    // SAFETY: docs/spec/runtime/addon.yaml, Blocks
    let grown = unsafe { std::alloc::realloc(block, layout, new_len) };
    if grown.is_null() {
        std::alloc::handle_alloc_error(layout);
    }
    grown
}

/// # Safety
/// docs/spec/sync/contracts.yaml, Handed; docs/spec/runtime/addon.yaml, Blocks
#[unsafe(no_mangle)]
pub unsafe extern "C" fn binding_free(block: *mut u8, len: usize) {
    if block.is_null() {
        return;
    }
    // SAFETY: docs/spec/runtime/addon.yaml, Blocks
    drop(unsafe {
        Box::from_raw(std::ptr::slice_from_raw_parts_mut(
            block.cast::<std::mem::MaybeUninit<u8>>(),
            len,
        ))
    });
}

/// # Safety
/// docs/spec/sync/contracts.yaml, Handed; docs/spec/runtime/addon.yaml, Blocks
#[unsafe(no_mangle)]
pub unsafe extern "C" fn binding_release(reply: *mut u8) {
    if reply.is_null() {
        return;
    }
    // SAFETY: docs/spec/runtime/addon.yaml, Blocks
    unsafe {
        let word = |at: usize| u32::from_le_bytes(*reply.add(4 * at).cast::<[u8; 4]>()) as usize;
        let buffers = 2 + 2 * word(1);
        let count = word(buffers);
        let wiped = word(buffers + 1 + 2 * count) != 0;
        for buffer in 0..count {
            let at = buffers + 1 + 2 * buffer;
            let mut block = Vec::from_raw_parts(word(at) as *mut u8, 0, word(at + 1));
            if wiped {
                block.zeroize();
            }
            drop(block);
        }
    }
}

/// # Safety
/// docs/spec/sync/contracts.yaml, Handed; docs/spec/runtime/addon.yaml, Blocks
pub(crate) unsafe fn request(request: *mut u8, len: usize) -> Box<[u8]> {
    if request.is_null() {
        return Box::default();
    }
    // SAFETY: docs/spec/runtime/addon.yaml, Blocks
    unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(request, len)) }
}

/// # Safety
/// docs/spec/sync/contracts.yaml, Handed; docs/spec/runtime/addon.yaml, Blocks
pub(crate) unsafe fn borrowed<'a>(block: *const u8, len: usize) -> &'a [u8] {
    if block.is_null() {
        return &[];
    }
    // SAFETY: docs/spec/runtime/addon.yaml, Blocks
    unsafe { std::slice::from_raw_parts(block, len) }
}

/// docs/spec/runtime/addon.yaml, Blocks
pub(crate) fn reply(reply: impl Into<Message>) -> *mut u8 {
    hand(&[], reply.into(), false)
}

/// docs/spec/runtime/addon.yaml, Blocks
pub(crate) fn sealed(reply: Vec<u8>) -> *mut u8 {
    hand(&[], reply.into(), true)
}

/// docs/spec/runtime/addon.yaml, Blocks
pub(crate) fn hand(head: &[u8], message: Message, wiped: bool) -> *mut u8 {
    let len = head.len() + message.len();
    let Message {
        mut bytes,
        place,
        pieces,
    } = message;
    let end = bytes.len();
    let mut count = usize::from(!head.is_empty());
    runs(0, place, end, &pieces, &mut |_, len| {
        count += usize::from(len > 0);
    });
    bytes.reserve_exact(head.len() + 4 * (4 + 2 * count + 2 * (1 + pieces.len())));
    let base = bytes.as_ptr() as usize;
    let capacity = bytes.capacity();
    bytes.extend_from_slice(head);
    let at = bytes.len();
    let mut word = |value: usize| {
        bytes.extend_from_slice(&u32::try_from(value).unwrap_or(u32::MAX).to_le_bytes());
    };
    word(len);
    word(count);
    if !head.is_empty() {
        word(base + end);
        word(head.len());
    }
    runs(base, place, end, &pieces, &mut |at, len| {
        if len > 0 {
            word(at);
            word(len);
        }
    });
    word(1 + pieces.len());
    for piece in pieces {
        let piece = std::mem::ManuallyDrop::new(piece);
        word(piece.as_ptr() as usize);
        word(piece.capacity());
    }
    word(base);
    word(capacity);
    word(usize::from(wiped));
    let mut bytes = std::mem::ManuallyDrop::new(bytes);
    // SAFETY: docs/spec/runtime/addon.yaml, Blocks
    unsafe { bytes.as_mut_ptr().add(at) }
}

/// docs/spec/runtime/addon.yaml, Blocks
fn runs(
    base: usize,
    place: usize,
    end: usize,
    pieces: &[Vec<u8>],
    visit: &mut dyn FnMut(usize, usize),
) {
    visit(base, place);
    for piece in pieces {
        visit(piece.as_ptr() as usize, piece.len());
    }
    visit(base + place, end - place);
}
