//! Memory owned by its lifetime (docs/spec/storage/arenas.md, Regions): a region lends blocks
//! from spans it maps itself and hands a span back to the system once nothing in it is lent, so
//! ending an owner returns its pages on every host, where a host allocator keeps them charged.
//!
//! A span is `SPAN` bytes on a `SPAN` boundary, its header at its start: a block's span, and so
//! its size and region, is its address rounded down. A span serves one size class while a block in
//! it is lent; once none is, it waits on its region's empty list until an allocation of any class
//! takes it or a release returns it. A block larger than the largest class is a mapping of its
//! own, a whole number of spans, mapped for it and unmapped when it is freed. Every span is marked
//! in one address map, which tells the global allocator ([`Regions`]) a region's block from the
//! system allocator's.
#![expect(
    clippy::cast_ptr_alignment,
    reason = "a span's header sits at its SPAN-aligned start and a free block on a 16-byte slot"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, UnsafeCell};
use std::ptr;
#[cfg(not(target_vendor = "apple"))]
use std::sync::atomic::AtomicU32;
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering};

const SPAN: usize = 1 << 16;
/// A span's header and the slot alignment every class keeps.
const HEAD: usize = 64;
const PAGE: usize = 1 << 14;
const CLASSES: [u32; 32] = [
    16, 32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 640, 768, 896, 1024,
    1280, 1536, 1792, 2048, 2560, 3072, 3584, 4096, 5120, 6144, 7168, 8192,
];
const LARGE: u32 = u32::MAX;

/// The largest size class a span serves: a block past it is a mapping of its own.
pub const LARGEST: usize = CLASSES[CLASSES.len() - 1] as usize;

/// The one list of its region a span is on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    /// Its class's spans with a free slot and a block lent, made its class's before the region's
    /// last release.
    Room,
    /// Its class's spans with a free slot and a block lent, made its class's since then.
    Fresh,
    /// Spans nothing is lent from, of any class.
    Empty,
    /// Class spans with no free slot.
    Full,
    /// Large blocks' mappings.
    Large,
}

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
    /// The offset of the first slot never lent; a large block's offset.
    bump: u32,
    /// The region's releases before the span was made its class's.
    epoch: u32,
    list: List,
}

const _: () = assert!(size_of::<Span>() <= HEAD);

struct Free {
    next: *mut Self,
}

/// What a fresh block of a size and alignment takes.
enum Fit {
    Class(usize),
    Large { length: usize, offset: usize },
}

fn class(size: usize) -> Option<usize> {
    let at = CLASSES.partition_point(|&class| (class as usize) < size);
    (at < CLASSES.len()).then_some(at)
}

/// What a block of `size` bytes at `align` takes, or `None` past a page's alignment.
fn fit(size: usize, align: usize) -> Option<Fit> {
    if align > PAGE {
        return None;
    }
    if let Some(class) = class(size).filter(|_| align <= 16) {
        return Some(Fit::Class(class));
    }
    let offset = align.max(HEAD);
    let length = size.checked_add(offset + SPAN - 1)? & !(SPAN - 1);
    Some(Fit::Large { length, offset })
}

fn span_of(block: *const u8) -> *mut Span {
    block
        .map_addr(|address| address & !(SPAN - 1))
        .cast_mut()
        .cast()
}

/// A region's lock. Its holder makes no system call and allocates nothing, so a waiter waits
/// only on another thread's few list updates; on Darwin it is the OS's unfair lock, which lends a
/// waiting thread's priority to the holder, on Linux and Android a futex.
struct Lock {
    #[cfg(target_vendor = "apple")]
    word: UnsafeCell<libc::os_unfair_lock>,
    /// Free (0), held (1), or held with a waiter (2).
    #[cfg(not(target_vendor = "apple"))]
    word: AtomicU32,
}

impl Lock {
    const fn new() -> Self {
        Self {
            #[cfg(target_vendor = "apple")]
            word: UnsafeCell::new(libc::OS_UNFAIR_LOCK_INIT),
            #[cfg(not(target_vendor = "apple"))]
            word: AtomicU32::new(0),
        }
    }

    #[cfg(target_vendor = "apple")]
    fn acquire(&self) {
        // SAFETY: the word is an unfair lock, initialized and in place while the region is.
        unsafe { libc::os_unfair_lock_lock(self.word.get()) };
    }

    #[cfg(target_vendor = "apple")]
    fn release(&self) {
        // SAFETY: this thread holds the lock.
        unsafe { libc::os_unfair_lock_unlock(self.word.get()) };
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn acquire(&self) {
        if self
            .word
            .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            return;
        }
        while self.word.swap(2, Ordering::Acquire) != 0 {
            // SAFETY: the futex word is this lock's own; the wait ends when the holder's release
            // wakes it, or at once when the word is no longer 2.
            unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    self.word.as_ptr(),
                    libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG,
                    2_u32,
                    ptr::null::<libc::timespec>(),
                );
            }
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn release(&self) {
        if self.word.swap(0, Ordering::Release) == 2 {
            // SAFETY: the futex word is this lock's own; waking takes no pointer but it.
            unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    self.word.as_ptr(),
                    libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG,
                    1_i32,
                );
            }
        }
    }

    /// Elsewhere (the browser module's one thread) a contended lock yields until it is free.
    #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
    fn acquire(&self) {
        while self
            .word
            .compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            std::thread::yield_now();
        }
    }

    #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
    fn release(&self) {
        self.word.store(0, Ordering::Release);
    }
}

struct Inner {
    /// Each class's [`List::Room`], linked through `next` and `prev`, as every list is.
    room: [*mut Span; CLASSES.len()],
    /// Each class's [`List::Fresh`].
    fresh: [*mut Span; CLASSES.len()],
    empty: *mut Span,
    full: *mut Span,
    large: *mut Span,
    mapped: usize,
    lent: usize,
    /// The region's releases.
    epoch: u32,
}

impl Inner {
    fn head(&mut self, list: List, class: u32) -> &mut *mut Span {
        match list {
            List::Room => &mut self.room[class as usize],
            List::Fresh => &mut self.fresh[class as usize],
            List::Empty => &mut self.empty,
            List::Full => &mut self.full,
            List::Large => &mut self.large,
        }
    }

    /// # Safety
    /// The region's lock is held and `span` is one of its spans, on no list.
    unsafe fn link(&mut self, span: *mut Span, list: List) {
        // SAFETY: the caller holds the lock over the span and the list's head.
        unsafe {
            let head = self.head(list, (*span).class);
            let first = *head;
            *head = span;
            (*span).next = first;
            (*span).prev = ptr::null_mut();
            (*span).list = list;
            if !first.is_null() {
                (*first).prev = span;
            }
        }
    }

    /// # Safety
    /// The region's lock is held and `span` is one of its spans, on the list it names.
    unsafe fn unlink(&mut self, span: *mut Span) {
        // SAFETY: the caller holds the lock over the span and its neighbours.
        unsafe {
            let (next, prev) = ((*span).next, (*span).prev);
            if prev.is_null() {
                *self.head((*span).list, (*span).class) = next;
            } else {
                (*prev).next = next;
            }
            if !next.is_null() {
                (*next).prev = prev;
            }
        }
    }

    /// The list a span of its class with room goes on: [`List::Fresh`] while the release that
    /// would return it has not come.
    ///
    /// # Safety
    /// The region's lock is held and `span` is one of its class spans.
    unsafe fn room_of(&self, span: *mut Span) -> List {
        // SAFETY: the caller holds the lock over the span.
        if unsafe { (*span).epoch } == self.epoch {
            List::Fresh
        } else {
            List::Room
        }
    }

    /// A block of `class` from a span with room, one made the class's before the last release
    /// first, or from an empty span made the class's; null when the region has neither.
    ///
    /// # Safety
    /// The region's lock is held.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a class's index and every offset into a span stay below SPAN, far under 2^32"
    )]
    unsafe fn take(&mut self, class: usize) -> *mut u8 {
        let mut span = self.room[class];
        if span.is_null() {
            span = self.fresh[class];
        }
        if span.is_null() {
            span = self.empty;
            if span.is_null() {
                return ptr::null_mut();
            }
            // SAFETY: the lock is held; nothing in an empty span is lent, so no reader without
            // the lock reaches its header.
            unsafe {
                self.unlink(span);
                (*span).class = class as u32;
                (*span).free = ptr::null_mut();
                (*span).bump = HEAD as u32;
                (*span).epoch = self.epoch;
                self.link(span, List::Fresh);
            }
        }
        // SAFETY: the lock is held and `span` has room.
        unsafe { self.lend(span) }
    }

    /// # Safety
    /// The region's lock is held and `span` is on its class's [`List::Room`] or [`List::Fresh`].
    #[expect(
        clippy::cast_possible_truncation,
        reason = "every offset into a span stays below SPAN, far under 2^32"
    )]
    unsafe fn lend(&mut self, span: *mut Span) -> *mut u8 {
        // SAFETY: the lock is held; a span with room has a free slot or room past `bump`.
        unsafe {
            let size = CLASSES[(*span).class as usize] as usize;
            self.lent += size;
            let block = if (*span).free.is_null() {
                let block = span.cast::<u8>().add((*span).bump as usize);
                (*span).bump += size as u32;
                block
            } else {
                let block = (*span).free;
                (*span).free = (*block).next;
                block.cast()
            };
            (*span).live += 1;
            if (*span).free.is_null() && (*span).bump as usize + size > SPAN {
                self.unlink(span);
                self.link(span, List::Full);
            }
            block
        }
    }
}

/// One lifetime's memory: blocks lent from spans it maps, a span returned when [`release`]
/// finds nothing lent from it, and every span returned when the region drops.
///
/// [`release`]: Region::release
pub struct Region {
    lock: Lock,
    inner: UnsafeCell<Inner>,
}

// SAFETY: `inner`, and in every span's header `next`, `prev`, `free`, `live`, `list`, `epoch` and
// a class span's `bump`, are read and written only while `lock` is held, or while the span is on no list (fresh, or
// taken by `release`). The fields read without it
// (`region`, `class`, `length` and a large span's `bump`) are written before a block of the span
// is lent and not again until none is, and are read only through a lent block.
unsafe impl Sync for Region {}
// SAFETY: as for `Sync`; the raw pointers name spans this region alone maps.
unsafe impl Send for Region {}

/// What a region holds: bytes mapped from the system and bytes lent from them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub mapped: usize,
    pub lent: usize,
}

impl Region {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            lock: Lock::new(),
            inner: UnsafeCell::new(Inner {
                room: [ptr::null_mut(); CLASSES.len()],
                fresh: [ptr::null_mut(); CLASSES.len()],
                empty: ptr::null_mut(),
                full: ptr::null_mut(),
                large: ptr::null_mut(),
                mapped: 0,
                lent: 0,
                epoch: 0,
            }),
        }
    }

    #[inline(never)]
    fn locked<T>(&self, work: &mut dyn FnMut(&mut Inner) -> T) -> T {
        self.lock.acquire();
        // SAFETY: the lock is held, so no other reference to `inner` exists.
        let out = work(unsafe { &mut *self.inner.get() });
        self.lock.release();
        out
    }

    /// A block for `layout`, or null when the system maps no more or the alignment passes a page.
    pub fn alloc(&self, layout: Layout) -> *mut u8 {
        match fit(layout.size(), layout.align()) {
            Some(Fit::Class(class)) => self.small(class),
            Some(Fit::Large { length, offset }) => self.large(length, offset),
            None => ptr::null_mut(),
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "a class's index and every offset into a span stay below SPAN, far under 2^32"
    )]
    fn small(&self, class: usize) -> *mut u8 {
        // SAFETY: `locked` holds the lock over the region's lists.
        let block = self.locked(&mut |inner| unsafe { inner.take(class) });
        if !block.is_null() {
            return block;
        }
        let span = map(SPAN);
        if span.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: `span` is a fresh mapping of `SPAN` bytes no other thread knows of.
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
                epoch: 0,
                list: List::Fresh,
            });
        }
        self.locked(&mut |inner| {
            inner.mapped += SPAN;
            // SAFETY: the lock is held and `span` is on no list until linked here.
            unsafe {
                (*span).epoch = inner.epoch;
                inner.link(span, List::Fresh);
                inner.lend(span)
            }
        })
    }

    #[inline(never)]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a block's offset is at most a page, far under 2^32"
    )]
    fn large(&self, length: usize, offset: usize) -> *mut u8 {
        let span = map(length);
        if span.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: `span` is a fresh mapping of `length` bytes, at least `offset` past its header,
        // no other thread knows of.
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
                epoch: 0,
                list: List::Large,
            });
        }
        self.locked(&mut |inner| {
            inner.mapped += length;
            inner.lent += length;
            // SAFETY: the lock is held and `span` is on no list until linked here.
            unsafe { inner.link(span, List::Large) };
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
        let span = span_of(block);
        // SAFETY: a lent block's span keeps `class`, `length` and a large span's `bump` unwritten;
        // they are read as places, so no reference to a header the lock holder writes is made.
        unsafe {
            let class = (*span).class;
            if class == LARGE {
                (*span).length - (*span).bump as usize
            } else {
                CLASSES[class as usize] as usize
            }
        }
    }

    /// Whether `block` serves `size` bytes at `align` as a fresh block would: it holds them and a
    /// fresh one would take its class, or as many spans, so a shrink moves to a smaller block.
    ///
    /// # Safety
    /// `block` was lent by a region and not freed.
    #[must_use]
    pub unsafe fn fits(block: *const u8, size: usize, align: usize) -> bool {
        let span = span_of(block);
        // SAFETY: as in `usable`.
        unsafe {
            let class = (*span).class;
            match fit(size, align) {
                Some(Fit::Class(wanted)) => class as usize == wanted,
                Some(Fit::Large { length, offset }) => {
                    class == LARGE && (*span).length == length && (*span).bump as usize == offset
                }
                None => false,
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
        // SAFETY: a lent block's span keeps `class` and `length` unwritten.
        let (class, length) = unsafe { ((*span).class, (*span).length) };
        if class == LARGE {
            region.locked(&mut |inner| {
                inner.mapped -= length;
                inner.lent -= length;
                // SAFETY: the lock is held and a large block's span is on the large list.
                unsafe { inner.unlink(span) };
            });
            unmap(span, length);
            return;
        }
        region.locked(&mut |inner| {
            // SAFETY: the lock is held over the span; the block was one of its slots.
            unsafe {
                let free = block.cast::<Free>();
                free.write(Free { next: (*span).free });
                (*span).free = free;
                (*span).live -= 1;
                inner.lent -= CLASSES[class as usize] as usize;
                if (*span).live == 0 {
                    inner.unlink(span);
                    inner.link(span, List::Empty);
                } else if (*span).list == List::Full {
                    inner.unlink(span);
                    let list = inner.room_of(span);
                    inner.link(span, list);
                }
            }
        });
    }

    /// Returns to the system every span nothing is lent from: the empty list, taken whole under
    /// the lock and unmapped after it. A span of a class that kept a block lent past it is no
    /// longer fresh: it is lent from before any span made its class's after it, so the blocks a
    /// later stretch keeps fill the spans earlier ones kept rather than pin spans of their own
    /// (docs/spec/storage/arenas.md, Regions).
    pub fn release(&self) {
        let mut span = self.locked(&mut |inner| {
            inner.epoch = inner.epoch.wrapping_add(1);
            for class in 0..CLASSES.len() {
                let mut kept = std::mem::replace(&mut inner.fresh[class], ptr::null_mut());
                while !kept.is_null() {
                    // SAFETY: the lock is held over the class's fresh spans, each relinked once.
                    unsafe {
                        let next = (*kept).next;
                        inner.link(kept, List::Room);
                        kept = next;
                    }
                }
            }
            let empty = std::mem::replace(&mut inner.empty, ptr::null_mut());
            let mut span = empty;
            while !span.is_null() {
                inner.mapped -= SPAN;
                // SAFETY: the lock is held over the listed spans.
                span = unsafe { (*span).next };
            }
            empty
        });
        while !span.is_null() {
            // SAFETY: the taken spans are on no list and nothing in them is lent, so no other
            // thread reaches them.
            let next = unsafe { (*span).next };
            unmap(span, SPAN);
            span = next;
        }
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

/// Every span the region maps goes back to the system, lent blocks' included: an owner drops its
/// region only once nothing frees into it again (an engine after its runtime; the turn's region
/// never drops), so no block of it is reached after.
impl Drop for Region {
    fn drop(&mut self) {
        let inner = self.inner.get_mut();
        for head in inner.room.iter_mut().chain(inner.fresh.iter_mut()).chain([
            &mut inner.empty,
            &mut inner.full,
            &mut inner.large,
        ]) {
            let mut span = std::mem::replace(head, ptr::null_mut());
            while !span.is_null() {
                // SAFETY: `&mut self` excludes every other user of the region's spans.
                let (next, length) = unsafe { ((*span).next, (*span).length) };
                unmap(span, length);
                span = next;
            }
        }
        inner.mapped = 0;
        inner.lent = 0;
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
        let head = (SPAN - (start.addr() & (SPAN - 1))) & (SPAN - 1);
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
    // SAFETY: `span` is a mapping of `length` bytes `map` made, nothing in it lent any more, or its region dropping.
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
            // SAFETY: `owned` says a region's span holds the block, and `Region::free` finds that
            // region from the span; the block's own region is alive, as a lent block's must be.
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
        // SAFETY: `owned` says a region lent the block, which is live.
        if mine && unsafe { Region::fits(block, size, layout.align()) } {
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
