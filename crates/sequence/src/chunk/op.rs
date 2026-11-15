//! A record's ops in keys, and the answer that carries what was logged.
//!
//! ```text
//! row     = writers uv(ops) op*
//! op      = 0 spans lp(text)                  -- an insert: its chars in span order
//!         | 1 spans                           -- a delete
//!         | 2 lp(mark key) opt(value) spans   -- a mark; none clears
//! answer  = writers uv(records) (zig(counter) uv(ops) op*)* router
//! ```
//!
//! One span codec serves the three (spikes-review F12). An answer carries each record's logged ops
//! (spikes-review F3, F6) and the router entries its rows name, so a device whose head is older
//! than a re-key places them.

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::v2::codec::{opt_value, read_opt_value};

use super::codec::Spelling;
use super::router::{Entry, Router};
use super::text::Span;

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Insert {
        spans: Vec<Span>,
        text: String,
    },
    Delete {
        spans: Vec<Span>,
    },
    Mark {
        key: String,
        value: Option<Value>,
        spans: Vec<Span>,
    },
}

impl Op {
    #[must_use]
    pub fn spans(&self) -> &[Span] {
        match self {
            Self::Insert { spans, .. } | Self::Delete { spans } | Self::Mark { spans, .. } => spans,
        }
    }

    fn write(&self, out: &mut Bytes, spelling: &mut Spelling) {
        match self {
            Self::Insert { spans, text } => {
                out.u32(0);
                spelling.spans(out, spans);
                out.str(text);
            }
            Self::Delete { spans } => {
                out.u32(1);
                spelling.spans(out, spans);
            }
            Self::Mark { key, value, spans } => {
                out.u32(2);
                out.str(key);
                opt_value(out, value.as_ref());
                spelling.spans(out, spans);
            }
        }
    }

    fn read(reader: &mut Reader<'_>, spelling: &Spelling) -> Result<Self, Refusal> {
        match reader.tag(3)? {
            0 => {
                let spans = spelling.read_spans(reader)?;
                let at = reader.at();
                let text = reader.str()?;
                if text.chars().count() != spans.iter().map(|span| span.len).sum::<usize>() {
                    return Err(reader.refusal_at(at, "an insert's text as long as its spans"));
                }
                Ok(Self::Insert { spans, text })
            }
            1 => Ok(Self::Delete {
                spans: spelling.read_spans(reader)?,
            }),
            _ => {
                let key = reader.str()?;
                let value = read_opt_value(reader)?;
                Ok(Self::Mark {
                    key,
                    value,
                    spans: spelling.read_spans(reader)?,
                })
            }
        }
    }
}

fn ops(out: &mut Bytes, spelling: &mut Spelling, ops: &[Op]) {
    out.count(ops.len());
    for op in ops {
        op.write(out, spelling);
    }
}

fn read_ops(reader: &mut Reader<'_>, spelling: &Spelling) -> Result<Vec<Op>, Refusal> {
    let n = reader.count()?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(Op::read(reader, spelling)?);
    }
    Ok(out)
}

/// One record's ops as a row spells them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub ops: Vec<Op>,
}

impl Row {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut spelling = Spelling::default();
        let mut body = Bytes::new();
        ops(&mut body, &mut spelling, &self.ops);
        let mut out = Bytes::new();
        spelling.writers(&mut out);
        out.raw(&body.finish());
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let spelling = Spelling::read(&mut reader)?;
        let ops = read_ops(&mut reader, &spelling)?;
        reader.finish()?;
        Ok(Self { ops })
    }
}

/// A record as the deployment logged it.
#[derive(Clone, Debug, PartialEq)]
pub struct Logged {
    pub counter: i64,
    pub ops: Vec<Op>,
}

/// What a push answers a field: each record's logged ops, and the router entries they name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub logged: Vec<Logged>,
    pub router: Vec<Entry>,
}

impl Answer {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut spelling = Spelling::default();
        let mut body = Bytes::new();
        body.count(self.logged.len());
        for logged in &self.logged {
            body.i64(logged.counter);
            ops(&mut body, &mut spelling, &logged.ops);
        }
        Router::new(self.router.clone()).write(&mut body);
        let mut out = Bytes::new();
        spelling.writers(&mut out);
        out.raw(&body.finish());
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let spelling = Spelling::read(&mut reader)?;
        let n = reader.count()?;
        let mut logged = Vec::with_capacity(n);
        for _ in 0..n {
            let counter = reader.i64()?;
            logged.push(Logged {
                counter,
                ops: read_ops(&mut reader, &spelling)?,
            });
        }
        let router = Router::read(&mut reader)?.entries().to_vec();
        reader.finish()?;
        Ok(Self { logged, router })
    }
}
