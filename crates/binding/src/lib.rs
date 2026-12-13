//! docs/spec/runtime/calls.yaml, Protocol

// docs/spec/runtime/calls.yaml, Unpanicked
#![deny(clippy::unwrap_used, clippy::expect_used)]

#[expect(
    clippy::too_many_lines,
    reason = "the generated codec has one arm per declared variant"
)]
mod call;
mod remote;
mod store;
pub mod values;

pub use call::*;
pub use value::{Encoded, Limits, Message, Reader, Refusal, Shape, Value, Writer};

impl Failure {
    /// docs/spec/runtime/calls.yaml, Coded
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

    /// docs/spec/runtime/calls.yaml, Coded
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

    /// docs/spec/runtime/calls.yaml, Coded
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

/// docs/spec/runtime/calls.yaml, Routed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Store,
    Read,
    Core,
}

/// docs/spec/runtime/calls.yaml, Routed
#[must_use]
pub fn route(request: &[u8]) -> Option<Mode> {
    Reader::new(request).u64().ok().and_then(mode)
}

/// docs/spec/runtime/calls.yaml, Unpanicked
#[must_use]
pub fn run(store: &storage::EmbeddedStore, request: &[u8]) -> Message {
    let mut reply = Message::default();
    match store.step(&mut |store| {
        reply = answer::<storage::EmbeddedStore>(store, request);
        Ok(())
    }) {
        Ok(()) => reply,
        Err(error) => Reply::failed(&error.into()).into(),
    }
}

/// docs/spec/runtime/calls.yaml, Reply
const OK: u8 = 0;
const FAILED: u8 = 1;

/// docs/spec/runtime/calls.yaml, Room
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

/// docs/spec/runtime/calls.yaml, Room
pub const FRAME: usize = room(0);

/// docs/spec/runtime/calls.yaml, Reply
pub struct Reply;

impl Reply {
    /// docs/spec/runtime/calls.yaml, Reply
    #[must_use]
    pub fn ok(answer: usize) -> Writer<'static> {
        let mut out = Writer::with_capacity(1 + answer + FRAME);
        out.byte(OK);
        out
    }

    /// docs/spec/runtime/calls.yaml, Reply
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

    /// docs/spec/runtime/calls.yaml, Reply
    pub fn head(out: &mut Vec<u8>, len: usize) {
        let mut head = Self::ok(1 + Writer::width(len as u64) + len);
        head.byte(1);
        head.count(len);
        *out = head.finish();
    }

    /// docs/spec/runtime/calls.yaml, Reply
    #[must_use]
    pub fn none() -> Vec<u8> {
        let mut out = Self::ok(1);
        out.byte(0);
        out.finish()
    }

    /// docs/spec/runtime/calls.yaml, Reply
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
