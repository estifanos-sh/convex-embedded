//! The call protocol every host speaks to the core.
//!
//! One binary encoding of the storage port's receiver table, generated for this crate and for the
//! package's TypeScript from `BINDING_DECLARATION` (`packages/embedded/src/contract/binding.ts`), so
//! the two sides cannot drift. A call is its operation's number and its arguments; a reply is a
//! status byte and the answer or the typed `Failure`. Every transport carries these bytes
//! unchanged: the Node and Bun addons, the browser's WASM exports, and the host's C and JNI ABIs.
//!
//! Architecture: `docs/content/architecture/crates/binding.md`.

// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![deny(clippy::unwrap_used, clippy::expect_used)]

#[expect(
    clippy::too_many_lines,
    reason = "the generated codec has one arm per declared variant"
)]
mod call;
mod remote;
pub mod rows;
mod store;
pub mod values;

pub use call::*;
pub use value::{Encoded, Limits, Message, Parts, Reader, Refusal, Shape, Value, Writer};

impl Failure {
    /// A failure of the lexicon's `code`.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn coded(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: Some(code.to_owned()),
            refusal: None,
            message: message.into(),
            name: None,
            data: None,
            path: None,
        }
    }

    /// A failure no code names: an application's own error, or a malformed message.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            code: None,
            refusal: None,
            message: message.into(),
            name: None,
            data: None,
            path: None,
        }
    }

    /// The failure as the text a bridge that carries no record hands its host, a JSON object of
    /// its code, refusal and message.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn bridge(&self) -> String {
        let mut out = String::from("{");
        for (name, text) in [
            ("code", self.code.as_deref()),
            ("refusal", self.refusal.as_deref()),
        ] {
            if let Some(text) = text {
                text_json(name, &mut out);
                out.push(':');
                text_json(text, &mut out);
                out.push(',');
            }
        }
        text_json("message", &mut out);
        out.push(':');
        text_json(&self.message, &mut out);
        out.push('}');
        out
    }
}

fn text_json(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < ' ' => {
                use std::fmt::Write;
                #[expect(clippy::unused_result_ok, reason = "writing to a String never fails")]
                write!(out, "\\u{:04x}", u32::from(c)).ok();
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

impl From<Refusal> for Failure {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(refusal: Refusal) -> Self {
        Self::plain(refusal.to_string())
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
        Err(error) => Reply::failed(&error.into()).into(),
    }
}

/// A reply's first byte.
const OK: u8 = 0;
const FAILED: u8 = 1;

/// Room an encoded call or reply keeps past its own bytes, so the browser module hands it over in
/// the buffers it was built in: a host call's queue head (its kind byte, token and length, varints
/// of at most 5 and 10 bytes), and the table of the runs the host reads, the buffers it releases and
/// whether it zeroes them, four-byte numbers (`crates/node/src/web/memory.rs`), for a message
/// handing over `pieces`. A
/// native host takes a reply as it is, and Node's typed array keeps a buffer only once it holds
/// nothing past its bytes, so there no room is kept.
#[must_use]
pub const fn room(pieces: usize) -> usize {
    cfg_select! {
        target_family = "wasm" => 1 + 5 + 10 + 4 * (4 + 2 * (3 + pieces) + 2 * (1 + pieces)),
        _ => {
            let _ = pieces;
            0
        }
    }
}

/// [`room`] for a message that wrote no parts.
pub const FRAME: usize = room(0);

/// The reply to one call: its status, then the answer or the failure's record.
pub struct Reply;

impl Reply {
    /// A reply that answers, its answer of `answer` bytes still to be written.
    #[must_use]
    pub fn ok(answer: usize) -> Writer<'static> {
        let mut out = Writer::with_capacity(1 + answer + FRAME);
        out.byte(OK);
        out
    }

    /// A reply that answers what `size` measured, its parts' pieces moved in: the browser module
    /// hands them over where they lie, and a native host, which joins them, keeps room for them.
    #[must_use]
    pub fn sized(size: &Writer<'_>) -> Writer<'static> {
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
            Err(failure) => Self::failed(&failure),
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn failed(failure: &Failure) -> Vec<u8> {
        let mut out = Writer::with_capacity(1 + 16 + failure.message.len() + FRAME);
        out.byte(FAILED);
        failure.encode(&mut out);
        out.finish()
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn refused(refusal: Refusal) -> Vec<u8> {
        Self::failed(&refusal.into())
    }

    pub fn decode<T>(
        bytes: &[u8],
        read: &mut dyn FnMut(&mut Reader<'_>) -> Result<T, Refusal>,
    ) -> Result<T, Failure> {
        let mut input = Reader::new(bytes);
        let value = match input.tag(2)? {
            0 => read(&mut input)?,
            _ => return Err(Failure::decode(&mut input)?),
        };
        input.finish()?;
        Ok(value)
    }
}
