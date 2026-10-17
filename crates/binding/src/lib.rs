//! The storage binding's call protocol: one binary encoding of the receiver table, generated for
//! this crate and for the package's TypeScript from `BINDING_DECLARATION`
//! (`packages/embedded/src/contract/binding.ts`), so the two sides cannot drift.
//!
//! A call is its operation's number and its arguments; a reply is a status byte and the answer
//! or the failure's message. Every transport carries these bytes unchanged: the Node and Bun
//! addons, the browser's WASM exports, and the mobile bridge.

// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![deny(clippy::unwrap_used, clippy::expect_used)]

mod call;
mod lane;
mod outbox;
mod remote;
#[cfg(not(target_arch = "wasm32"))]
mod resident;
mod store;
mod transport;

use std::future::Future;

pub use call::*;
pub use lane::LaneStore;
pub use outbox::Outbox;
#[cfg(not(target_arch = "wasm32"))]
pub use resident::Resident;
pub use transport::{Downloader, Transport, Uploader};
pub use value::{Limits, Message, Parts, Reader, Refusal, Shape, Value, Writer};

/// A call's failure, as the message the caller's error carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure(pub String);

impl From<Refusal> for Failure {
    #[cold]
    #[inline(never)]
    fn from(refusal: Refusal) -> Self {
        Self(refusal.to_string())
    }
}

/// How a call is answered: as a store job, on the calling thread, behind every store job already
/// posted (on the calling thread when none stands, [`storage::Jobs::behind`], else as a store
/// job), or by the replication client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Lane,
    Sync,
    Behind,
    Remote,
}

/// How the call `request` encodes is answered; `None` when it names no operation.
#[must_use]
pub fn route(request: &[u8]) -> Option<Mode> {
    Reader::new(request).u64().ok().and_then(mode)
}

/// The reply `store` gives the call `request` encodes, answered as one store job: a call that
/// panics answers `EMBEDDED_INVARIANT`, and every call after it `EMBEDDED_STORE_ENDED`.
#[must_use]
pub fn run(store: &storage::EmbeddedStore, request: &[u8]) -> Message {
    let mut reply = Message::default();
    match store.job(&mut |store| reply = answer(store, request)) {
        Ok(()) => reply,
        Err(error) => Reply::failed(error.into()).into(),
    }
}

/// Closes the store a native host's store thread serves, as its last job: every job queued
/// before it runs first, the thread ends with `jobs`, and the answer is the close's own, a
/// close that panicked answering `EMBEDDED_INVARIANT` like any store job.
#[cfg(not(target_arch = "wasm32"))]
pub fn close(
    jobs: impl Into<std::sync::mpsc::Sender<storage::StoreJob>>,
    thread: std::thread::JoinHandle<()>,
) -> Result<(), storage::StorageError> {
    let jobs = jobs.into();
    let (closed, answer) = std::sync::mpsc::sync_channel(1);
    jobs.send(Box::new(move |store: &storage::EmbeddedStore| {
        closed.send(store.close()).ok();
    }))
    .ok();
    drop(jobs);
    thread.join().ok();
    answer.try_recv().unwrap_or_else(|_| {
        Err(storage::StorageError::Invariant(
            "the storage thread ended before the store closed".to_owned(),
        ))
    })
}

/// A reply's first byte.
const OK: u8 = 0;
const FAILED: u8 = 1;
const PENDING: u8 = 2;

/// Room an encoded call or reply keeps past its own bytes, so the browser module hands it over in
/// the buffers it was built in: a host call's queue head (its kind byte, token and length, varints
/// of at most 5 and 10 bytes), and the table of the runs the host reads and the buffers it releases,
/// four-byte numbers (`crates/node/src/web/memory.rs`), for a message handing over `pieces`. A
/// native host takes a reply as it is, and Node's typed array keeps a buffer only once it holds
/// nothing past its bytes, so there no room is kept.
#[cfg(target_family = "wasm")]
#[must_use]
pub const fn room(pieces: usize) -> usize {
    1 + 5 + 10 + 4 * (3 + 2 * (3 + pieces) + 2 * (1 + pieces))
}
#[cfg(not(target_family = "wasm"))]
#[must_use]
pub const fn room(_pieces: usize) -> usize {
    0
}

/// [`room`] for a message that wrote no parts.
pub const FRAME: usize = room(0);

/// The reply to one call: its status, then the answer or the failure's message.
pub struct Reply;

impl Reply {
    /// A reply that answers, its answer of `answer` bytes still to be written.
    #[must_use]
    pub fn ok(answer: usize) -> Writer {
        let mut out = Writer::with_capacity(1 + answer + FRAME);
        out.byte(OK);
        out
    }

    /// A reply that answers what `size` measured, its parts' pieces moved in: the browser module
    /// hands them over where they lie, and a native host, which joins them, keeps room for them.
    #[must_use]
    pub fn sized(size: &Writer) -> Writer {
        let whole = if cfg!(target_family = "wasm") {
            size.inline() + room(size.parted())
        } else {
            size.size()
        };
        let mut out = Writer::with_capacity(1 + whole);
        out.byte(OK);
        out
    }

    /// Writes into `out` the head of the reply that answers `len` bytes, keeping room for them:
    /// its caller reads them in after it, where they stay.
    pub fn head(out: &mut Vec<u8>, len: usize) {
        let mut head = Self::ok(1 + Writer::width(len as u64) + len);
        head.byte(1);
        head.count(len);
        *out = head.finish();
    }

    /// The reply that answers no bytes.
    #[must_use]
    pub fn none() -> Vec<u8> {
        let mut out = Self::ok(1);
        out.byte(0);
        out.finish()
    }

    /// The reply to a call that answers nothing.
    #[must_use]
    pub fn done(result: Result<(), Failure>) -> Vec<u8> {
        match result {
            Ok(()) => Self::ok(0).finish(),
            Err(failure) => Self::failed(failure),
        }
    }

    #[cold]
    #[inline(never)]
    #[must_use]
    pub fn failed(Failure(message): Failure) -> Vec<u8> {
        let mut out = Writer::with_capacity(1 + 10 + message.len() + FRAME);
        out.byte(FAILED);
        out.str(&message);
        out.finish()
    }

    #[cold]
    #[inline(never)]
    #[must_use]
    pub fn refused(refusal: Refusal) -> Vec<u8> {
        Self::failed(refusal.into())
    }

    /// The reply to a call the caller awaits: `token` names the reply that settles it.
    #[must_use]
    pub fn pending(token: u32) -> Vec<u8> {
        let mut out = Writer::with_capacity(1 + 5 + FRAME);
        out.byte(PENDING);
        out.u32(token);
        out.finish()
    }

    /// The bytes `reply` answers, kept where they lie: the status and length before them are
    /// drained, so a large answer (a download) is never copied out of its reply.
    pub fn bytes(mut reply: Vec<u8>) -> Result<Vec<u8>, Failure> {
        let mut input = Reader::new(&reply);
        let at = match input.tag(2)? {
            0 => {
                let body = input.slice()?;
                input.finish()?;
                input.at() - body.len()
            }
            _ => return Err(Failure(input.str()?)),
        };
        reply.drain(..at);
        Ok(reply)
    }

    pub fn decode<T>(
        bytes: &[u8],
        read: &mut dyn FnMut(&mut Reader<'_>) -> Result<T, Refusal>,
    ) -> Result<T, Failure> {
        let mut input = Reader::new(bytes);
        let value = match input.tag(2)? {
            0 => read(&mut input)?,
            _ => return Err(Failure(input.str()?)),
        };
        input.finish()?;
        Ok(value)
    }
}

/// How the artifact reaches its host: a call it awaits the reply to.
pub trait HostPort {
    fn call(&self, request: Vec<u8>) -> impl Future<Output = Result<Vec<u8>, Failure>> + Send;
}
