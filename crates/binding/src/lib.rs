//! The storage binding's call protocol: one binary encoding of the receiver table, generated for
//! this crate and for the package's TypeScript from `BINDING_DECLARATION`
//! (`packages/embedded/src/contract/binding.ts`), so the two sides cannot drift.
//!
//! A call is its operation's number and its arguments; a reply is a status byte and the answer
//! or the failure's message. Every transport carries these bytes unchanged: the Node and Bun
//! addons, the browser's WASM exports, and the mobile bridge.

// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![deny(clippy::unwrap_used, clippy::expect_used)]

#[expect(
    clippy::too_many_lines,
    clippy::large_enum_variant,
    reason = "the generated codec has one arm per declared variant, each holding its message inline"
)]
mod call;
mod remote;
mod store;

pub use call::*;
pub use store::{admits, places, store_step};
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

/// Whether a call reaches the store directly, the core's reads, or the owning host's core pipe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Store,
    Read,
    Core,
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

/// A reply's first byte.
const OK: u8 = 0;
const FAILED: u8 = 1;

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
