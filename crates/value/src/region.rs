//! docs/spec/storage/arenas.md, Regions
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
/// docs/spec/storage/arenas.md, Spans
const HEAD: usize = 64;
const PAGE: usize = 1 << 14;
const CLASSES: [u32; 32] = [
    16, 32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 640, 768, 896, 1024,
    1280, 1536, 1792, 2048, 2560, 3072, 3584, 4096, 5120, 6144, 7168, 8192,
];
const LARGE: u32 = u32::MAX;

/// docs/spec/storage/arenas.md, Regions
pub const LARGEST: usize = CLASSES[CLASSES.len() - 1] as usize;

/// docs/spec/storage/arenas.md, Spans
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    /// docs/spec/storage/arenas.md, Spans
    Room,
    /// docs/spec/storage/arenas.md, Spans
    Fresh,
    /// docs/spec/storage/arenas.md, Spans
    Empty,
    /// docs/spec/storage/arenas.md, Spans
    Full,
    /// docs/spec/storage/arenas.md, Spans
    Large,
}

#[repr(C)]
struct Span {
    region: *const Region,
    next: *mut Self,
    prev: *mut Self,
    free: *mut Free,
    /// docs/spec/storage/arenas.md, Spans, Marked
    length: usize,
    /// docs/spec/storage/arenas.md, Spans
    class: u32,
    live: u32,
    /// docs/spec/storage/arenas.md, Spans
    bump: u32,
    /// docs/spec/storage/arenas.md, Spans
    epoch: u32,
    list: List,
}

const _: () = assert!(size_of::<Span>() <= HEAD);

struct Free {
    next: *mut Self,
}

/// docs/spec/storage/arenas.md, Regions
enum Fit {
    Class(usize),
    Large { length: usize, offset: usize },
}

fn class(size: usize) -> Option<usize> {
    let at = CLASSES.partition_point(|&class| (class as usize) < size);
    (at < CLASSES.len()).then_some(at)
}

/// docs/spec/storage/arenas.md, Regions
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

/// docs/spec/storage/arenas.md, Regions; docs/spec/storage/lsm.yaml, Backlog
#[must_use]
pub fn reserved(size: usize) -> usize {
    if size == 0 {
        return 0;
    }
    match fit(size, 1) {
        Some(Fit::Class(class)) => CLASSES[class] as usize,
        Some(Fit::Large { length, .. }) => length,
        None => size,
    }
}

fn span_of(block: *const u8) -> *mut Span {
    block
        .map_addr(|address| address & !(SPAN - 1))
        .cast_mut()
        .cast()
}

/// docs/spec/storage/arenas.md, Regions, Locked
struct Lock {
    #[cfg(target_vendor = "apple")]
    word: UnsafeCell<libc::os_unfair_lock>,
    /// docs/spec/storage/arenas.md, Locked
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
        // SAFETY: docs/spec/storage/arenas.md, Locked
        unsafe { libc::os_unfair_lock_lock(self.word.get()) };
    }

    #[cfg(target_vendor = "apple")]
    fn release(&self) {
        // SAFETY: docs/spec/storage/arenas.md, Locked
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
            // SAFETY: docs/spec/storage/arenas.md, Locked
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
            // SAFETY: docs/spec/storage/arenas.md, Locked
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

    /// docs/spec/storage/arenas.md, Locked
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
    /// docs/spec/storage/arenas.md, Spans
    room: [*mut Span; CLASSES.len()],
    /// docs/spec/storage/arenas.md, Spans
    fresh: [*mut Span; CLASSES.len()],
    empty: *mut Span,
    full: *mut Span,
    large: *mut Span,
    mapped: usize,
    lent: usize,
    /// docs/spec/storage/arenas.md, Spans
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
    /// docs/spec/storage/arenas.md, Locked
    unsafe fn link(&mut self, span: *mut Span, list: List) {
        // SAFETY: docs/spec/storage/arenas.md, Locked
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
    /// docs/spec/storage/arenas.md, Locked
    unsafe fn unlink(&mut self, span: *mut Span) {
        // SAFETY: docs/spec/storage/arenas.md, Locked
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

    /// # Safety
    /// docs/spec/storage/arenas.md, Spans, Locked
    unsafe fn room_of(&self, span: *mut Span) -> List {
        // SAFETY: docs/spec/storage/arenas.md, Locked
        if unsafe { (*span).epoch } == self.epoch {
            List::Fresh
        } else {
            List::Room
        }
    }

    /// # Safety
    /// docs/spec/storage/arenas.md, Spans, Locked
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
            // SAFETY: docs/spec/storage/arenas.md, Locked
            unsafe {
                self.unlink(span);
                (*span).class = class as u32;
                (*span).free = ptr::null_mut();
                (*span).bump = HEAD as u32;
                (*span).epoch = self.epoch;
                self.link(span, List::Fresh);
            }
        }
        // SAFETY: docs/spec/storage/arenas.md, Locked
        unsafe { self.lend(span) }
    }

    /// # Safety
    /// docs/spec/storage/arenas.md, Locked
    #[expect(
        clippy::cast_possible_truncation,
        reason = "every offset into a span stays below SPAN, far under 2^32"
    )]
    unsafe fn lend(&mut self, span: *mut Span) -> *mut u8 {
        // SAFETY: docs/spec/storage/arenas.md, Locked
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

/// docs/spec/storage/arenas.md, Regions
pub struct Region {
    lock: Lock,
    inner: UnsafeCell<Inner>,
}

// SAFETY: docs/spec/storage/arenas.md, Locked
unsafe impl Sync for Region {}
// SAFETY: docs/spec/storage/arenas.md, Locked
unsafe impl Send for Region {}

/// docs/spec/storage/arenas.md, Regions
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
        // SAFETY: docs/spec/storage/arenas.md, Locked
        let out = work(unsafe { &mut *self.inner.get() });
        self.lock.release();
        out
    }

    /// docs/spec/storage/arenas.md, Regions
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
        // SAFETY: docs/spec/storage/arenas.md, Locked
        let block = self.locked(&mut |inner| unsafe { inner.take(class) });
        if !block.is_null() {
            return block;
        }
        let span = map(SPAN);
        if span.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: docs/spec/storage/arenas.md, Marked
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
            // SAFETY: docs/spec/storage/arenas.md, Locked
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
        // SAFETY: docs/spec/storage/arenas.md, Marked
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
            // SAFETY: docs/spec/storage/arenas.md, Locked
            unsafe { inner.link(span, List::Large) };
        });
        // SAFETY: docs/spec/storage/arenas.md, Marked
        unsafe { span.cast::<u8>().add(offset) }
    }

    /// # Safety
    /// docs/spec/storage/arenas.md, Locked, Marked
    #[must_use]
    pub unsafe fn usable(block: *const u8) -> usize {
        let span = span_of(block);
        // SAFETY: docs/spec/storage/arenas.md, Locked
        unsafe {
            let class = (*span).class;
            if class == LARGE {
                (*span).length - (*span).bump as usize
            } else {
                CLASSES[class as usize] as usize
            }
        }
    }

    /// # Safety
    /// docs/spec/storage/arenas.md, Locked, Marked
    #[must_use]
    pub unsafe fn fits(block: *const u8, size: usize, align: usize) -> bool {
        let span = span_of(block);
        // SAFETY: docs/spec/storage/arenas.md, Locked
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

    /// # Safety
    /// docs/spec/storage/arenas.md, Marked
    pub unsafe fn free(block: *mut u8) {
        let span = span_of(block);
        // SAFETY: docs/spec/storage/arenas.md, Marked
        let region = unsafe { &*(*span).region };
        // SAFETY: docs/spec/storage/arenas.md, Locked
        let (class, length) = unsafe { ((*span).class, (*span).length) };
        if class == LARGE {
            region.locked(&mut |inner| {
                inner.mapped -= length;
                inner.lent -= length;
                // SAFETY: docs/spec/storage/arenas.md, Locked
                unsafe { inner.unlink(span) };
            });
            unmap(span, length);
            return;
        }
        region.locked(&mut |inner| {
            // SAFETY: docs/spec/storage/arenas.md, Locked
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

    /// docs/spec/storage/arenas.md, Regions, Returned
    pub fn release(&self) {
        let mut span = self.locked(&mut |inner| {
            inner.epoch = inner.epoch.wrapping_add(1);
            for class in 0..CLASSES.len() {
                let mut kept = std::mem::replace(&mut inner.fresh[class], ptr::null_mut());
                while !kept.is_null() {
                    // SAFETY: docs/spec/storage/arenas.md, Locked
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
                // SAFETY: docs/spec/storage/arenas.md, Locked
                span = unsafe { (*span).next };
            }
            empty
        });
        while !span.is_null() {
            // SAFETY: docs/spec/storage/arenas.md, Locked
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

/// docs/spec/storage/arenas.md, Regions, Returned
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
                // SAFETY: docs/spec/storage/arenas.md, Locked
                let (next, length) = unsafe { ((*span).next, (*span).length) };
                unmap(span, length);
                span = next;
            }
        }
        inner.mapped = 0;
        inner.lent = 0;
    }
}

/// docs/spec/storage/arenas.md, Marked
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
        // SAFETY: docs/spec/storage/arenas.md, Marked
        let fresh = unsafe { System.alloc_zeroed(layout) }.cast::<AtomicU64>();
        if fresh.is_null() {
            return None;
        }
        words =
            match top.compare_exchange(ptr::null_mut(), fresh, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => fresh,
                Err(other) => {
                    // SAFETY: docs/spec/storage/arenas.md, Marked
                    unsafe { System.dealloc(fresh.cast(), layout) };
                    other
                }
            };
    }
    // SAFETY: docs/spec/storage/arenas.md, Locked
    let word = unsafe { &*words.add(index / 64) };
    Some((word, 1 << (index % 64)))
}

/// docs/spec/storage/arenas.md, Marked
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

/// docs/spec/storage/arenas.md, Marked
fn owned(block: *const u8) -> bool {
    leaf(span_of(block).addr(), false)
        .is_some_and(|(word, bit)| word.load(Ordering::Acquire) & bit != 0)
}

#[cfg(unix)]
fn map(length: usize) -> *mut Span {
    // SAFETY: docs/spec/storage/arenas.md, Marked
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
    // SAFETY: docs/spec/storage/arenas.md, Marked
    unsafe { libc::munmap(span.cast(), length) };
}

#[cfg(not(unix))]
fn map(length: usize) -> *mut Span {
    let Ok(layout) = Layout::from_size_align(length, SPAN) else {
        return ptr::null_mut();
    };
    // SAFETY: docs/spec/storage/arenas.md, Marked
    let span = unsafe { System.alloc(layout) }.cast::<Span>();
    if !span.is_null() && !mark(span, true) {
        // SAFETY: docs/spec/storage/arenas.md, Marked
        unsafe { System.dealloc(span.cast(), layout) };
        return ptr::null_mut();
    }
    span
}

#[cfg(not(unix))]
fn unmap(span: *mut Span, length: usize) {
    mark(span, false);
    if let Ok(layout) = Layout::from_size_align(length, SPAN) {
        // SAFETY: docs/spec/storage/arenas.md, Marked
        unsafe { System.dealloc(span.cast(), layout) };
    }
}

/// docs/spec/storage/arenas.md, Regions, Returned
static TURN: Region = Region::new();

thread_local! {
    #[cfg_attr(
        target_os = "android",
        expect(
            clippy::missing_const_for_thread_local,
            reason = "docs/engineering/shape.yaml, Types"
        )
    )]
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

/// docs/spec/storage/arenas.md, Regions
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

    /// docs/spec/storage/arenas.md, Regions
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

/// docs/spec/storage/arenas.md, Regions, Marked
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

// SAFETY: docs/spec/storage/arenas.md, Marked
unsafe impl GlobalAlloc for Regions {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if turning() {
            let block = TURN.alloc(layout);
            if !block.is_null() {
                return block;
            }
        }
        // SAFETY: docs/spec/storage/arenas.md, Marked
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if turning() {
            let block = TURN.alloc(layout);
            if !block.is_null() {
                // SAFETY: docs/spec/storage/arenas.md, Marked
                unsafe { block.write_bytes(0, layout.size()) };
                return block;
            }
        }
        // SAFETY: docs/spec/storage/arenas.md, Marked
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if owned(block) {
            // SAFETY: docs/spec/storage/arenas.md, Marked
            unsafe { Region::free(block) };
        } else {
            // SAFETY: docs/spec/storage/arenas.md, Marked
            unsafe { System.dealloc(block, layout) };
        }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let mine = owned(block);
        if !mine && !turning() {
            // SAFETY: docs/spec/storage/arenas.md, Marked
            return unsafe { System.realloc(block, layout, size) };
        }
        // SAFETY: docs/spec/storage/arenas.md, Marked
        if mine && unsafe { Region::fits(block, size, layout.align()) } {
            return block;
        }
        // SAFETY: docs/spec/storage/arenas.md, Marked
        let moved = unsafe { self.alloc(Layout::from_size_align_unchecked(size, layout.align())) };
        if !moved.is_null() {
            // SAFETY: docs/spec/storage/arenas.md, Marked
            unsafe {
                ptr::copy_nonoverlapping(block, moved, layout.size().min(size));
                self.dealloc(block, layout);
            }
        }
        moved
    }
}
