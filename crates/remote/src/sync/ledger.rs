//! What the sync edge does with a function's value on its way to a watch, for the bench alone: the
//! frame bytes it reads, each copy of the value it makes and that copy's bytes, and how many of
//! those copies changed the value's encoding.

use std::sync::atomic::{AtomicU64, Ordering};

pub static CROSSINGS: Crossings = Crossings::new();

pub struct Crossings {
    inbound: AtomicU64,
    copies: AtomicU64,
    copied: AtomicU64,
    transcodes: AtomicU64,
}

/// The counts [`Crossings::take`] answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Crossed {
    pub inbound: u64,
    pub copies: u64,
    pub copied: u64,
    pub transcodes: u64,
}

impl Crossings {
    const fn new() -> Self {
        Self {
            inbound: AtomicU64::new(0),
            copies: AtomicU64::new(0),
            copied: AtomicU64::new(0),
            transcodes: AtomicU64::new(0),
        }
    }

    pub fn read(&self, bytes: usize) {
        self.inbound.fetch_add(bytes as u64, Ordering::Relaxed);
    }

    /// A copy of a value that keeps its encoding.
    pub fn copy(&self, bytes: usize) {
        self.copies.fetch_add(1, Ordering::Relaxed);
        self.copied.fetch_add(bytes as u64, Ordering::Relaxed);
    }

    /// A copy of a value into another encoding: a tree counts at its JSON's length.
    pub fn transcode(&self, bytes: usize) {
        self.copy(bytes);
        self.transcodes.fetch_add(1, Ordering::Relaxed);
    }

    pub fn take(&self) -> Crossed {
        Crossed {
            inbound: self.inbound.swap(0, Ordering::Relaxed),
            copies: self.copies.swap(0, Ordering::Relaxed),
            copied: self.copied.swap(0, Ordering::Relaxed),
            transcodes: self.transcodes.swap(0, Ordering::Relaxed),
        }
    }
}
