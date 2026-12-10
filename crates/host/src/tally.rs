use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};

use rustix::time::{ClockId, clock_gettime};

static CALLS: AtomicU64 = AtomicU64::new(0);
static GIVES: AtomicU64 = AtomicU64::new(0);
static TURNS: AtomicU64 = AtomicU64::new(0);
static IN: AtomicU64 = AtomicU64::new(0);
static OUT: AtomicU64 = AtomicU64::new(0);
static CORE: AtomicU64 = AtomicU64::new(0);

/// Whether every socket's reader is held before it hands the core a frame, as behind a slow
/// client: the reconnect check's hold (`packages/embedded/bench/native/reconnect.ts`).
static GATE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

thread_local! {
    static SPENT: Cell<u64> = const { Cell::new(0) };
}

pub(crate) fn gate(closed: bool) {
    *GATE.0.lock().unwrap_or_else(PoisonError::into_inner) = closed;
    GATE.1.notify_all();
}

/// Returns once the gate is open: its wait ends on the `gate(false)` that opens it.
pub(crate) fn admit() {
    let mut closed = GATE.0.lock().unwrap_or_else(PoisonError::into_inner);
    while *closed {
        closed = GATE.1.wait(closed).unwrap_or_else(PoisonError::into_inner);
    }
}

pub(crate) fn call(bytes: usize) {
    CALLS.fetch_add(1, Ordering::Relaxed);
    IN.fetch_add(bytes as u64, Ordering::Relaxed);
}

pub(crate) fn give(bytes: usize) {
    GIVES.fetch_add(1, Ordering::Relaxed);
    IN.fetch_add(bytes as u64, Ordering::Relaxed);
}

pub(crate) fn reply(bytes: usize) {
    OUT.fetch_add(bytes as u64, Ordering::Relaxed);
}

pub(crate) fn turn(bytes: usize) {
    TURNS.fetch_add(1, Ordering::Relaxed);
    OUT.fetch_add(bytes as u64, Ordering::Relaxed);
}

pub(crate) fn pass() {
    let now = cpu(ClockId::ThreadCPUTime);
    SPENT.with(|spent| {
        CORE.fetch_add(now.saturating_sub(spent.get()), Ordering::Relaxed);
        spent.set(now);
    });
}

fn cpu(clock: ClockId) -> u64 {
    let at = clock_gettime(clock);
    u64::try_from(at.tv_sec)
        .unwrap_or(0)
        .saturating_mul(1_000_000_000)
        .saturating_add(u64::try_from(at.tv_nsec).unwrap_or(0))
}

#[must_use]
pub fn read() -> [u64; 8] {
    [
        CALLS.load(Ordering::Relaxed),
        GIVES.load(Ordering::Relaxed),
        TURNS.load(Ordering::Relaxed),
        IN.load(Ordering::Relaxed),
        OUT.load(Ordering::Relaxed),
        CORE.load(Ordering::Relaxed),
        cpu(ClockId::ProcessCPUTime),
        cpu(ClockId::ThreadCPUTime),
    ]
}
