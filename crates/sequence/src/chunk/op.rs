//! A record's ops in keys, and the answer that carries what was logged.
//!
//! ```text
//! row     = uv(ops) op*
//! op      = 0 spans lp(text)                  -- an insert: its chars in span order
//!         | 1 spans                           -- a delete
//!         | 2 lp(mark key) opt(value) spans   -- a mark; none clears
//!         | 3 spans (slot zig(counter) value)* -- a list's put: an item a key, in span order
//!         | 4 slot zig(counter)                -- a drop: the item, wherever it stands
//!         | 5 slot zig(counter) spans          -- a move: the item to the one key it names
//!         | 6 slot zig(counter) lp(key) opt(value) -- a set: one key of the item; none unsets it
//!         | 7 parent spans (slot zig(counter) value)* -- a tree's put: nodes of one parent
//!         | 8 slot zig(counter) parent spans  -- a tree's move: the node under its parent, to one key
//!         | 9 change                          -- a keyed value's (`keyed.rs`)
//! parent  = opt(slot zig(counter))            -- none: a root
//! answer  = uv(records) (zig(counter) uv(ops) op*)* router
//! ```
//!
//! One span codec serves the three (spikes-review F12). An answer carries each record's logged ops
//! (spikes-review F3, F6) and the router entries its rows name, so a device whose head is older
//! than a re-key places them.

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::v2::codec::{opt_value, read_opt_value};

use super::codec::{self, Names};
use super::items::{Item, ItemId};
use super::keyed::Edit;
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
    /// Items at the keys `spans` name, one an item.
    Put {
        spans: Vec<Span>,
        items: Vec<Item>,
    },
    Drop {
        id: ItemId,
    },
    /// The item to the key `span` names, one long.
    Move {
        id: ItemId,
        span: Span,
    },
    /// One key of an object item: assigned, or unset when there is no value
    /// (docs/spec/fields/kinds.yaml, Diff).
    Set {
        id: ItemId,
        key: String,
        value: Option<Value>,
    },
    /// A tree's nodes at the keys `spans` name, one a node, each a child of `parent`, none for a
    /// root.
    Nest {
        parent: Option<ItemId>,
        spans: Vec<Span>,
        items: Vec<Item>,
    },
    /// A tree's node under `parent`, none for a root, to the key `span` names, one long.
    Hang {
        id: ItemId,
        parent: Option<ItemId>,
        span: Span,
    },
    /// A keyed value's edit at the path of declared keys and the key it names, none for the
    /// container itself.
    Keyed {
        path: Vec<String>,
        edit: Edit,
    },
}

impl Op {
    /// The keys it names; a drop and a set name their item by id alone.
    #[must_use]
    pub fn spans(&self) -> &[Span] {
        match self {
            Self::Insert { spans, .. }
            | Self::Delete { spans }
            | Self::Mark { spans, .. }
            | Self::Put { spans, .. }
            | Self::Nest { spans, .. } => spans,
            Self::Move { span, .. } | Self::Hang { span, .. } => std::slice::from_ref(span),
            Self::Drop { .. } | Self::Set { .. } | Self::Keyed { .. } => &[],
        }
    }

    fn write(&self, out: &mut Bytes) {
        match self {
            Self::Insert { spans, text } => {
                out.u32(0);
                codec::spans(out, spans);
                out.str(text);
            }
            Self::Delete { spans } => {
                out.u32(1);
                codec::spans(out, spans);
            }
            Self::Mark { key, value, spans } => {
                out.u32(2);
                out.str(key);
                opt_value(out, value.as_ref());
                codec::spans(out, spans);
            }
            Self::Put { spans, items } => {
                out.u32(3);
                codec::spans(out, spans);
                for item in items {
                    item.write(out);
                }
            }
            Self::Drop { id } => {
                out.u32(4);
                id.write(out);
            }
            Self::Move { id, span } => {
                out.u32(5);
                id.write(out);
                codec::spans(out, std::slice::from_ref(span));
            }
            Self::Set { id, key, value } => {
                out.u32(6);
                id.write(out);
                out.str(key);
                opt_value(out, value.as_ref());
            }
            Self::Nest {
                parent,
                spans,
                items,
            } => {
                out.u32(7);
                out.option(parent.as_ref(), &mut |out, parent| parent.write(out));
                codec::spans(out, spans);
                for item in items {
                    item.write(out);
                }
            }
            Self::Hang { id, parent, span } => {
                out.u32(8);
                id.write(out);
                out.option(parent.as_ref(), &mut |out, parent| parent.write(out));
                codec::spans(out, std::slice::from_ref(span));
            }
            Self::Keyed { path, edit } => {
                out.u32(9);
                out.count(path.len());
                for key in path {
                    out.str(key);
                }
                edit.write(out);
            }
        }
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        match reader.tag(10)? {
            0 => {
                let spans = codec::read_spans(reader)?;
                let at = reader.at();
                let text = reader.str()?;
                if Some(text.chars().count()) != length(&spans) {
                    return Err(reader.refusal_at(at, "an insert's text as long as its spans"));
                }
                Ok(Self::Insert { spans, text })
            }
            1 => Ok(Self::Delete {
                spans: codec::read_spans(reader)?,
            }),
            2 => {
                let key = reader.str()?;
                let value = read_opt_value(reader)?;
                Ok(Self::Mark {
                    key,
                    value,
                    spans: codec::read_spans(reader)?,
                })
            }
            3 => {
                let (spans, items) = put(reader)?;
                Ok(Self::Put { spans, items })
            }
            4 => Ok(Self::Drop {
                id: ItemId::read(reader, Names::Named)?,
            }),
            5 => {
                let id = ItemId::read(reader, Names::Named)?;
                Ok(Self::Move {
                    id,
                    span: one(reader)?,
                })
            }
            6 => Ok(Self::Set {
                id: ItemId::read(reader, Names::Named)?,
                key: reader.str()?,
                value: read_opt_value(reader)?,
            }),
            7 => {
                let parent = parent(reader)?;
                let (spans, items) = put(reader)?;
                Ok(Self::Nest {
                    parent,
                    spans,
                    items,
                })
            }
            8 => {
                let id = ItemId::read(reader, Names::Named)?;
                let parent = parent(reader)?;
                Ok(Self::Hang {
                    id,
                    parent,
                    span: one(reader)?,
                })
            }
            _ => {
                let n = reader.count()?;
                let mut path = Vec::with_capacity(n.min(reader.rest().len()));
                for _ in 0..n {
                    path.push(reader.str()?);
                }
                Ok(Self::Keyed {
                    path,
                    edit: Edit::read(reader)?,
                })
            }
        }
    }
}

/// A put's spans and its items, one a key.
fn put(reader: &mut Reader<'_>) -> Result<(Vec<Span>, Vec<Item>), Refusal> {
    let at = reader.at();
    let spans = codec::read_spans(reader)?;
    let n = length(&spans).ok_or_else(|| reader.refusal_at(at, "a put's spans within a length"))?;
    let mut items = Vec::with_capacity(n.min(reader.rest().len()));
    for _ in 0..n {
        items.push(Item::read(reader, Names::Named)?);
    }
    Ok((spans, items))
}

/// A move's one key.
fn one(reader: &mut Reader<'_>) -> Result<Span, Refusal> {
    let at = reader.at();
    let mut spans = codec::read_spans(reader)?;
    match (spans.pop(), spans.is_empty()) {
        (Some(span), true) if span.len == 1 => Ok(span),
        _ => Err(reader.refusal_at(at, "a move's one key")),
    }
}

fn parent(reader: &mut Reader<'_>) -> Result<Option<ItemId>, Refusal> {
    if reader.bool()? {
        Ok(Some(ItemId::read(reader, Names::Named)?))
    } else {
        Ok(None)
    }
}

fn ops(out: &mut Bytes, ops: &[Op]) {
    out.count(ops.len());
    for op in ops {
        op.write(out);
    }
}

fn read_ops(reader: &mut Reader<'_>) -> Result<Vec<Op>, Refusal> {
    let n = reader.count()?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(Op::read(reader)?);
    }
    Ok(out)
}

/// One record's ops as a row spells them. Its writer is the push's, so the row names it by its
/// place in the call's table, [`super::key::Who::OWN`], until the field gives it an index, and
/// every other writer by index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub ops: Vec<Op>,
}

impl Row {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        ops(&mut out, &self.ops);
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let ops = read_ops(&mut reader)?;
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
        let mut out = Bytes::new();
        out.count(self.logged.len());
        for logged in &self.logged {
            out.i64(logged.counter);
            ops(&mut out, &logged.ops);
        }
        Router::new(self.router.clone()).write(&mut out);
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let n = reader.count()?;
        let mut logged = Vec::with_capacity(n);
        for _ in 0..n {
            let counter = reader.i64()?;
            logged.push(Logged {
                counter,
                ops: read_ops(&mut reader)?,
            });
        }
        let router = Router::read(&mut reader)?.entries().to_vec();
        reader.finish()?;
        Ok(Self { logged, router })
    }
}

/// The keys `spans` name, none past `usize`.
fn length(spans: &[Span]) -> Option<usize> {
    spans
        .iter()
        .try_fold(0_usize, |total, span| total.checked_add(span.len))
}
