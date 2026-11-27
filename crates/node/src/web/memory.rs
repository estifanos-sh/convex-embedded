//! Bytes across the module boundary. A request is a block the host allocated in linear memory and
//! the call takes. A reply stays in the buffers it was built in, a page's text and rows apart from
//! the bytes around them, until the host has copied it out, once, and released it: the call
//! returns a table naming them, four-byte little-endian numbers
//! `[len][runs]([at][len] × runs)[buffers]([at][capacity] × buffers)[wiped]`: the runs the host
//! reads in order, `len` bytes in all, every buffer its release frees, the one holding the table
//! last, and whether the release zeroes them first, for a reply that holds a seed
//! (docs/spec/sync/keys.yaml, Slot).

use binding::Message;
use zeroize::Zeroize as _;

/// A block of `len` bytes for the host to write a request into, left unfilled: the host writes
/// every byte of it before it hands it to a call ([`request`]).
#[unsafe(no_mangle)]
pub extern "C" fn binding_alloc(len: usize) -> *mut u8 {
    Box::into_raw(Box::<[u8]>::new_uninit_slice(len)).cast::<u8>()
}

/// Grows a block [`binding_alloc`] or this returned, `len` bytes long, to `new_len` bytes, its
/// first `len` kept: the allocator extends it where it lies when the space past it is free (the
/// heap's top in linear memory), so it is neither copied nor held beside its successor, and
/// linear memory, never given back, grows by the difference alone. The block answered is
/// `new_len` bytes long, freed or grown again at that length.
///
/// # Safety
///
/// `block` must be null or a block `binding_alloc` or this returned, `len` bytes long, never
/// handed to a call that takes it, not used again; `new_len` must exceed `len`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn binding_realloc(block: *mut u8, len: usize, new_len: usize) -> *mut u8 {
    if block.is_null() || len == 0 {
        return binding_alloc(new_len);
    }
    // SAFETY: a `Box<[u8]>` of `len` bytes lives at `block`, so its layout, size `len` and
    // alignment 1, is valid.
    let layout = unsafe { std::alloc::Layout::from_size_align_unchecked(len, 1) };
    // SAFETY: the global allocator allocated `block` at `layout`, and `new_len` exceeds `len`, so
    // it is nonzero and, the host's length in linear memory, within `isize`.
    let grown = unsafe { std::alloc::realloc(block, layout, new_len) };
    if grown.is_null() {
        std::alloc::handle_alloc_error(layout);
    }
    grown
}

/// Frees a block [`binding_alloc`] or [`binding_realloc`] returned that no call took: a host's room
/// for a core's inputs, which each exchange borrows ([`borrowed`]).
///
/// # Safety
///
/// `block` and `len` must name a block `binding_alloc` or `binding_realloc` returned, never handed
/// to a call that takes it, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn binding_free(block: *mut u8, len: usize) {
    if block.is_null() {
        return;
    }
    // SAFETY: the block was leaked at exactly this length; its bytes are never
    // read, so whether the host wrote them does not matter to the drop.
    drop(unsafe {
        Box::from_raw(std::ptr::slice_from_raw_parts_mut(
            block.cast::<std::mem::MaybeUninit<u8>>(),
            len,
        ))
    });
}

/// Releases a reply.
///
/// # Safety
///
/// `reply` must be a table a call returned, released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn binding_release(reply: *mut u8) {
    if reply.is_null() {
        return;
    }
    // SAFETY: `hand` wrote the table at `reply` and leaked every buffer it names, the one holding
    // the table last, so no number is read from a buffer already freed or zeroed.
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

/// The request block the host wrote, taken back from it.
///
/// # Safety
///
/// `request` and `len` must name a block `binding_alloc` returned, every byte of it written by the
/// host, handed over once.
pub(crate) unsafe fn request(request: *mut u8, len: usize) -> Box<[u8]> {
    if request.is_null() {
        return Box::default();
    }
    // SAFETY: the block was leaked by `binding_alloc` at exactly this length, and the host wrote
    // every byte of it, so it is a whole initialized `[u8]`.
    unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(request, len)) }
}

/// The first `len` bytes of a block the host keeps and wrote, borrowed for one call.
///
/// # Safety
///
/// `block` must be null or a block `binding_alloc` or `binding_realloc` returned, holding at least
/// `len` bytes the host wrote, which it neither frees nor writes until the call returns.
pub(crate) unsafe fn borrowed<'a>(block: *const u8, len: usize) -> &'a [u8] {
    if block.is_null() {
        return &[];
    }
    // SAFETY: the caller's contract above.
    unsafe { std::slice::from_raw_parts(block, len) }
}

/// A reply left in linear memory for the host.
pub(crate) fn reply(reply: impl Into<Message>) -> *mut u8 {
    hand(&[], reply.into(), false)
}

/// A reply that holds a seed, left in linear memory for the host and zeroed as it is released.
pub(crate) fn sealed(reply: Vec<u8>) -> *mut u8 {
    hand(&[], reply.into(), true)
}

/// `head` and then `message`, left in linear memory until the host releases them, in the buffers
/// `message` was built in: `head` and the table are written past its own bytes, in the room every
/// encoded reply and call keeps for them (`binding::room`).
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
    // SAFETY: the table follows `head` past the message's own bytes, in the buffer it names to be
    // freed last.
    unsafe { bytes.as_mut_ptr().add(at) }
}

/// Each run of a message's bytes in order, as its address and length: its own buffer at `base`,
/// `end` bytes long, up to `place`, the pieces, then the rest of its buffer.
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
