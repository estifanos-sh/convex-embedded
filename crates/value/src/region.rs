//! Memory owned by its lifetime (docs/spec/storage/arenas.md, Regions): a region lends blocks
//! from spans it maps itself and hands a span back to the system once nothing in it is lent, so
//! ending an owner returns its pages on every host, where a host allocator keeps them charged.
//!
//! A span is `SPAN` bytes on a `SPAN` boundary, its header at its start: a block's span, and so
//! its size and region, is its address rounded down. A span serves one size class; a block larger
//! than the largest class is a span of its own, mapped for it and unmapped when it is freed.
//! Every span is marked in one address map, which tells the global allocator ([`Regions`]) a
//! region's block from the system allocator's.
#![expect(
    clippy::cast_ptr_alignment,
    reason = "a span's header sits at its SPAN-aligned start and a free block on a 16-byte slot"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, UnsafeCell};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};

const SPAN: usize = 1 << 16;
/// A span's header and the slot alignment every class keeps.
const HEAD: usize = 64;
const PAGE: usize = 1 << 14;
const CLASSES: [u32; 32] = [
    16, 32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 640, 768, 896, 1024,
    1280, 1536, 1792, 2048, 2560, 3072, 3584, 4096, 5120, 6144, 7168, 8192,
];
const LARGE: u32 = u32::MAX;

#[repr(C)]
struct Span {
    region: *const Region,
    next: *mut Self,
    prev: *mut Self,
    free: *mut Free,
    /// The bytes mapped: `SPAN` for a class's span, the whole mapping for a large block, a multiple
    /// of `SPAN` so that no other allocator's block shares a span with it ([`owned`]).
    length: usize,
    /// The index into `CLASSES`, or `LARGE`.
    class: u32,
    live: u32,
    /// The offset of the first slot never lent.
    bump: u32,
    /// In its class's list of spans with a free slot.
    listed: bool,
}

const _: () = assert!(size_of::<Span>() <= HEAD);

struct Free {
    next: *mut Self,
}

struct Inner {
    /// Each class's spans with a free slot, linked through `next` and `prev`.
    room: [*mut Span; CLASSES.len()],
    mapped: usize,
    lent: usize,
}

/// One lifetime's memory: blocks lent from spans it maps, a span returned when [`release`]
/// finds nothing lent from it, and every span returned when the region drops.
///
/// [`release`]: Region::release
pub struct Region {
    lock: AtomicBool,
    inner: UnsafeCell<Inner>,
}

// SAFETY: `inner` and every span the region maps are reached only while `lock` is held.
unsafe impl Sync for Region {}
// SAFETY: as for `Sync`; the raw pointers name spans this region alone maps.
unsafe impl Send for Region {}

/// What a region holds: bytes mapped from the system and bytes lent from them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub mapped: usize,
    pub lent: usize,
}

fn class(size: usize) -> Option<usize> {
    let at = CLASSES.partition_point(|&class| (class as usize) < size);
    (at < CLASSES.len()).then_some(at)
}

fn span_of(block: *const u8) -> *mut Span {
    block
        .map_addr(|address| address & !(SPAN - 1))
        .cast_mut()
        .cast()
}

impl Region {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            lock: AtomicBool::new(false),
            inner: UnsafeCell::new(Inner {
                room: [ptr::null_mut(); CLASSES.len()],
                mapped: 0,
                lent: 0,
            }),
        }
    }

    #[inline(never)]
    fn locked<T>(&self, work: &mut dyn FnMut(&mut Inner) -> T) -> T {
        while self
            .lock
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            std::hint::spin_loop();
        }
        // SAFETY: the lock is held, so no other reference to `inner` exists.
        let out = work(unsafe { &mut *self.inner.get() });
        self.lock.store(false, Ordering::Release);
        out
    }

    /// A block for `layout`, or null when the system maps no more or the alignment passes a page.
    pub fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.align() > PAGE {
            return ptr::null_mut();
        }
        match class(layout.size()).filter(|_| layout.align() <= 16) {
            Some(class) => self.locked(&mut |inner| {
                // SAFETY: the lock is held over the class's spans.
                unsafe { self.small(inner, class) }
            }),
            None => self.large(layout),
        }
    }

    /// # Safety
    /// The lock is held and `inner` is this region's.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a class's index and every offset into a span stay below SPAN, far under 2^32"
    )]
    unsafe fn small(&self, inner: &mut Inner, class: usize) -> *mut u8 {
        let size = CLASSES[class] as usize;
        let mut span = inner.room[class];
        if span.is_null() {
            span = map(SPAN);
            if span.is_null() {
                return ptr::null_mut();
            }
            inner.mapped += SPAN;
            // SAFETY: `span` is a fresh mapping of `SPAN` bytes, its header written before use.
            unsafe {
                span.write(Span {
                    region: self,
                    next: ptr::null_mut(),
                    prev: ptr::null_mut(),
                    free: ptr::null_mut(),
                    length: SPAN,
                    class: class as u32,
                    live: 0,
                    bump: HEAD as u32,
                    listed: false,
                });
                link(inner, span);
            }
        }
        inner.lent += size;
        // SAFETY: `span` is listed, so it has a free slot or room past `bump`; the lock is held.
        unsafe {
            let header = &mut *span;
            let block = if header.free.is_null() {
                let block = span.cast::<u8>().add(header.bump as usize);
                header.bump += size as u32;
                block
            } else {
                let block = header.free;
                header.free = (*block).next;
                block.cast()
            };
            header.live += 1;
            if header.free.is_null() && header.bump as usize + size > SPAN {
                unlink(inner, span);
            }
            block
        }
    }

    #[inline(never)]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a class's index and every offset into a span stay below SPAN, far under 2^32"
    )]
    fn large(&self, layout: Layout) -> *mut u8 {
        let offset = layout.align().max(HEAD);
        let Some(length) = layout
            .size()
            .checked_add(offset + SPAN - 1)
            .map(|end| end & !(SPAN - 1))
        else {
            return ptr::null_mut();
        };
        let span = map(length);
        if span.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: `span` is a fresh mapping of `length` bytes, at least `offset` past its header.
        unsafe {
            span.write(Span {
                region: self,
                next: ptr::null_mut(),
                prev: ptr::null_mut(),
                free: ptr::null_mut(),
                length,
                class: LARGE,
                live: 1,
                bump: offset as u32,
                listed: false,
            });
        }
        self.locked(&mut |inner| {
            inner.mapped += length;
            inner.lent += length;
        });
        // SAFETY: `offset` is within the mapping.
        unsafe { span.cast::<u8>().add(offset) }
    }

    /// The bytes `block` may use.
    ///
    /// # Safety
    /// `block` was lent by a region and not freed.
    #[must_use]
    pub unsafe fn usable(block: *const u8) -> usize {
        // SAFETY: the span's header is never written while a block in it is lent but by the
        // region's lock holder, and `class`, `length` and a large span's `bump` never change.
        unsafe {
            let span = &*span_of(block);
            if span.class == LARGE {
                span.length - span.bump as usize
            } else {
                CLASSES[span.class as usize] as usize
            }
        }
    }

    /// Frees `block` into the region that lent it.
    ///
    /// # Safety
    /// `block` was lent by a region still alive and is not used again.
    pub unsafe fn free(block: *mut u8) {
        let span = span_of(block);
        // SAFETY: the caller's block lies in a span its region mapped; the region outlives it.
        let region = unsafe { &*(*span).region };
        // SAFETY: a large span's header is written once, before its block was lent.
        if unsafe { (*span).class } == LARGE {
            // SAFETY: as above.
            let length = unsafe { (*span).length };
            region.locked(&mut |inner| {
                inner.mapped -= length;
                inner.lent -= length;
            });
            unmap(span, length);
            return;
        }
        region.locked(&mut |inner| {
            // SAFETY: the lock is held over the span; the block was one of its slots.
            unsafe {
                let header = &mut *span;
                let free = block.cast::<Free>();
                free.write(Free { next: header.free });
                header.free = free;
                header.live -= 1;
                inner.lent -= CLASSES[header.class as usize] as usize;
                if !header.listed {
                    link(inner, span);
                }
            }
        });
    }

    /// Returns to the system every span nothing is lent from.
    pub fn release(&self) {
        self.locked(&mut |inner| {
            for class in 0..CLASSES.len() {
                let mut span = inner.room[class];
                while !span.is_null() {
                    // SAFETY: the lock is held over the listed spans.
                    unsafe {
                        let next = (*span).next;
                        if (*span).live == 0 {
                            unlink(inner, span);
                            inner.mapped -= SPAN;
                            unmap(span, SPAN);
                        }
                        span = next;
                    }
                }
            }
        });
    }

    #[must_use]
    pub fn held(&self) -> Held {
        self.locked(&mut |inner| Held {
            mapped: inner.mapped,
            lent: inner.lent,
        })
    }
}

impl Default for Region {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        self.release();
    }
}

/// # Safety
/// The lock over `inner` is held and `span` is one of its spans, not listed.
unsafe fn link(inner: &mut Inner, span: *mut Span) {
    // SAFETY: the caller holds the lock over both spans.
    unsafe {
        let class = (*span).class as usize;
        let head = inner.room[class];
        (*span).next = head;
        (*span).prev = ptr::null_mut();
        if !head.is_null() {
            (*head).prev = span;
        }
        inner.room[class] = span;
        (*span).listed = true;
    }
}

/// # Safety
/// The lock over `inner` is held and `span` is one of its listed spans.
unsafe fn unlink(inner: &mut Inner, span: *mut Span) {
    // SAFETY: the caller holds the lock over the span and its neighbours.
    unsafe {
        let (next, prev) = ((*span).next, (*span).prev);
        if prev.is_null() {
            inner.room[(*span).class as usize] = next;
        } else {
            (*prev).next = next;
        }
        if !next.is_null() {
            (*next).prev = prev;
        }
        (*span).listed = false;
    }
}

/// The spans every region maps, one bit a `SPAN`: the top level by the address's bits 32 to 48
/// (one entry where addresses are 32 bits), a leaf of 2^16 bits below it, made at its first span
/// and never returned.
const TOP: usize = if usize::BITS > 32 { 1 << 16 } else { 1 };
static MAP: [AtomicPtr<AtomicU64>; TOP] = [const { AtomicPtr::new(ptr::null_mut()) }; TOP];
const LEAF: usize = (1 << 16) / 64;

fn leaf(address: usize, make: bool) -> Option<(&'static AtomicU64, u64)> {
    let top = MAP.get(usize::try_from(address as u64 >> 32).ok()?)?;
    let index = (address >> 16) & 0xffff;
    let mut words = top.load(Ordering::Acquire);
    if words.is_null() {
        if !make {
            return None;
        }
        let layout = Layout::new::<[AtomicU64; LEAF]>();
        // SAFETY: the layout is non-zero; zeroed bytes are a valid `[AtomicU64; LEAF]`.
        let fresh = unsafe { System.alloc_zeroed(layout) }.cast::<AtomicU64>();
        if fresh.is_null() {
            return None;
        }
        words =
            match top.compare_exchange(ptr::null_mut(), fresh, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => fresh,
                Err(other) => {
                    // SAFETY: `fresh` was allocated above with `layout` and never shared.
                    unsafe { System.dealloc(fresh.cast(), layout) };
                    other
                }
            };
    }
    // SAFETY: a leaf holds `LEAF` words and `index / 64` is below it.
    let word = unsafe { &*words.add(index / 64) };
    Some((word, 1 << (index % 64)))
}

/// Sets or clears `span`'s bit, answering whether the map records it as asked.
fn mark(span: *mut Span, on: bool) -> bool {
    match leaf(span.addr(), on) {
        Some((word, bit)) if on => {
            word.fetch_or(bit, Ordering::Release);
            true
        }
        Some((word, bit)) => {
            word.fetch_and(!bit, Ordering::Release);
            true
        }
        None => !on,
    }
}

/// Whether a region lent `block`. No system block lies in a marked `SPAN`, on any target: `map`
/// marks a span only once it holds a mapping of a whole number of spans from the span's start,
/// so the system allocator lends no byte of a marked span while it is mapped (`mmap`'s pages are
/// the region's alone; wasm's `memalign` gives back only the excess before and after the
/// `SPAN`-aligned multiple it lends), and `unmap` clears the bit before the system can lend the
/// pages again. A region's block keeps its span marked while it is lent: `map` fails unless the
/// mark is recorded, and a span is unmapped only once nothing in it is lent.
fn owned(block: *const u8) -> bool {
    leaf(span_of(block).addr(), false)
        .is_some_and(|(word, bit)| word.load(Ordering::Acquire) & bit != 0)
}

#[cfg(unix)]
fn map(length: usize) -> *mut Span {
    // SAFETY: an anonymous private mapping takes no pointer of ours; the trimmed ends lie within
    // it, so the `SPAN`-aligned `length` bytes kept are the mapping's own.
    unsafe {
        let whole = length + SPAN;
        let start = libc::mmap(
            ptr::null_mut(),
            whole,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANON,
            -1,
            0,
        );
        if start == libc::MAP_FAILED {
            return ptr::null_mut();
        }
        let start = start.cast::<u8>();
        let head = start.align_offset(SPAN);
        if head > 0 {
            libc::munmap(start.cast(), head);
        }
        let span = start.add(head);
        let tail = whole - head - length;
        if tail > 0 {
            libc::munmap(span.add(length).cast::<libc::c_void>(), tail);
        }
        let span = span.cast::<Span>();
        if !mark(span, true) {
            libc::munmap(span.cast(), length);
            return ptr::null_mut();
        }
        span
    }
}

#[cfg(unix)]
fn unmap(span: *mut Span, length: usize) {
    mark(span, false);
    // SAFETY: `span` is a mapping of `length` bytes `map` made, nothing in it lent any more.
    unsafe { libc::munmap(span.cast(), length) };
}

#[cfg(not(unix))]
fn map(length: usize) -> *mut Span {
    let Ok(layout) = Layout::from_size_align(length, SPAN) else {
        return ptr::null_mut();
    };
    // SAFETY: the layout is non-zero.
    let span = unsafe { System.alloc(layout) }.cast::<Span>();
    if !span.is_null() && !mark(span, true) {
        // SAFETY: the system allocator lent `span` for `layout` just now.
        unsafe { System.dealloc(span.cast(), layout) };
        return ptr::null_mut();
    }
    span
}

#[cfg(not(unix))]
fn unmap(span: *mut Span, length: usize) {
    mark(span, false);
    if let Ok(layout) = Layout::from_size_align(length, SPAN) {
        // SAFETY: `map` allocated `span` from the system allocator with this layout.
        unsafe { System.dealloc(span.cast(), layout) };
    }
}

/// The core's turn: what its thread allocates between [`Turn::begin`] and the guard's drop comes
/// from the turn's region, whose empty spans return to the system as the turn ends. A block that
/// outlives the turn keeps its span until it is freed, and the next turn's end returns it.
static TURN: Region = Region::new();

thread_local! {
    static TURNING: Cell<bool> = const { Cell::new(false) };
}

fn turning() -> bool {
    TURNING.try_with(Cell::get).unwrap_or(false)
}

fn turn_set(on: bool) -> bool {
    TURNING
        .try_with(|turning| turning.replace(on))
        .unwrap_or(false)
}

/// The turn on this thread, ended by the guard's drop.
#[must_use]
pub struct Turn {
    outer: bool,
}

impl Turn {
    pub fn begin() -> Self {
        Self {
            outer: turn_set(true),
        }
    }

    /// What the turn's region holds now.
    #[must_use]
    pub fn held() -> Held {
        TURN.held()
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        turn_set(self.outer);
        if !self.outer {
            TURN.release();
        }
    }
}

/// The global allocator a host installs: the system's, but for a turn's blocks.
pub struct Regions;

impl Regions {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Default for Regions {
    fn default() -> Self {
        Self::new()
    }
}

// SAFETY: each block is lent by the region or the system allocator, and freed or resized by the
// one `owned` says lent it.
unsafe impl GlobalAlloc for Regions {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if turning() {
            let block = TURN.alloc(layout);
            if !block.is_null() {
                return block;
            }
        }
        // SAFETY: the caller upholds `alloc`'s contract for `layout`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if turning() {
            let block = TURN.alloc(layout);
            if !block.is_null() {
                // SAFETY: the block holds `layout.size()` writable bytes.
                unsafe { block.write_bytes(0, layout.size()) };
                return block;
            }
        }
        // SAFETY: as for `alloc`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if owned(block) {
            // SAFETY: the block lies in a span of the turn's region, which lives for the program.
            unsafe { Region::free(block) };
        } else {
            // SAFETY: the system allocator lent it for `layout`.
            unsafe { System.dealloc(block, layout) };
        }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let mine = owned(block);
        if !mine && !turning() {
            // SAFETY: the system allocator lent it for `layout`; the caller upholds `realloc`'s.
            return unsafe { System.realloc(block, layout, size) };
        }
        // SAFETY: a region's block holds what `usable` says.
        if mine && size <= unsafe { Region::usable(block) } {
            return block;
        }
        // SAFETY: `size` with `layout`'s alignment is valid by `realloc`'s contract.
        let moved = unsafe { self.alloc(Layout::from_size_align_unchecked(size, layout.align())) };
        if !moved.is_null() {
            // SAFETY: both blocks hold at least the smaller size and do not overlap.
            unsafe {
                ptr::copy_nonoverlapping(block, moved, layout.size().min(size));
                self.dealloc(block, layout);
            }
        }
        moved
    }
}
