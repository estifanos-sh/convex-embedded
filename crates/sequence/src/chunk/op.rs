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
//!         | 9 opt(slot zig(counter)) change   -- a keyed value's (`keyed.rs`), in an object item
//!                                               of a list or tree where it names one by id
//!         | 10 op                             -- a delete, drop or move ahead of what it names
//! parent  = opt(slot zig(counter))            -- none: a root
//! answer  = uv(records) (zig(counter) uv(ops) op*)* router
//! ```
//!
//! A row and an answer are spelled against the name table of the call that carries them
//! (docs/spec/fields/ids.yaml, Named): a place below its length is a name, an index past it
//! (`codec.rs`), so the table's length is what reads them.
//!
//! One span codec serves the three (spikes-review F12). An answer carries each record's logged ops
//! (spikes-review F3, F6) and the router entries its rows name, so a device whose head is older
//! than a re-key places them.

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::codec::{opt_value, read_opt_value};

use super::codec::{self, Names};
use super::fold::Edited;
use super::items::{Item, ItemId};
use super::key::Tie;
use super::keyed::Edit;
use super::rank::{PRINCIPAL, Rank};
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
    /// container itself; in a list or a tree, of the declared keys of the object item `item`
    /// names, wherever it stands (docs/spec/fields/merge.yaml, Holds).
    Keyed {
        item: Option<ItemId>,
        path: Vec<String>,
        edit: Edit,
    },
    /// A delete, a drop or a move of what another member's session row placed, which may fold
    /// before that row: what it names and the field does not hold is kept for it
    /// (docs/spec/sync/peers.yaml, Ahead).
    Ahead(Box<Op>),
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
            Self::Ahead(op) => op.spans(),
        }
    }

    /// [`Self::spans`], to rename in place.
    pub fn spans_mut(&mut self) -> &mut [Span] {
        match self {
            Self::Insert { spans, .. }
            | Self::Delete { spans }
            | Self::Mark { spans, .. }
            | Self::Put { spans, .. }
            | Self::Nest { spans, .. } => spans.as_mut_slice(),
            Self::Move { span, .. } | Self::Hang { span, .. } => std::slice::from_mut(span),
            Self::Drop { .. } | Self::Set { .. } | Self::Keyed { .. } => &mut [],
            Self::Ahead(op) => op.spans_mut(),
        }
    }

    fn write(&self, out: &mut Bytes, names: &mut Names) -> Result<(), crate::Error> {
        let parent = |out: &mut Bytes, parent: Option<&ItemId>, names: &Names| {
            out.bool(parent.is_some());
            match parent {
                Some(parent) => parent.write(out, names),
                None => Ok(()),
            }
        };
        match self {
            Self::Insert { spans, text } => {
                out.u32(0);
                codec::spans(out, spans, names)?;
                out.str(text);
            }
            Self::Delete { spans } => {
                out.u32(1);
                codec::spans(out, spans, names)?;
            }
            Self::Mark { key, value, spans } => {
                out.u32(2);
                out.str(key);
                opt_value(out, value.as_ref());
                codec::spans(out, spans, names)?;
            }
            Self::Put { spans, items } => {
                out.u32(3);
                codec::spans(out, spans, names)?;
                for item in items {
                    item.write(out, names)?;
                }
            }
            Self::Drop { id } => {
                out.u32(4);
                id.write(out, names)?;
            }
            Self::Move { id, span } => {
                out.u32(5);
                id.write(out, names)?;
                codec::spans(out, std::slice::from_ref(span), names)?;
            }
            Self::Set { id, key, value } => {
                out.u32(6);
                id.write(out, names)?;
                out.str(key);
                opt_value(out, value.as_ref());
            }
            Self::Nest {
                parent: under,
                spans,
                items,
            } => {
                out.u32(7);
                parent(out, under.as_ref(), names)?;
                codec::spans(out, spans, names)?;
                for item in items {
                    item.write(out, names)?;
                }
            }
            Self::Hang {
                id,
                parent: under,
                span,
            } => {
                out.u32(8);
                id.write(out, names)?;
                parent(out, under.as_ref(), names)?;
                codec::spans(out, std::slice::from_ref(span), names)?;
            }
            Self::Keyed { item, path, edit } => {
                out.u32(9);
                parent(out, item.as_ref(), names)?;
                out.count(path.len());
                for key in path {
                    out.str(key);
                }
                edit.write(out);
            }
            Self::Ahead(op) => {
                out.u32(10);
                op.write(out, names)?;
            }
        }
        Ok(())
    }

    fn read(reader: &mut Reader<'_>, names: &mut Names) -> Result<Self, Refusal> {
        match reader.tag(11)? {
            0 => {
                let spans = codec::read_spans(reader, names)?;
                let at = reader.at();
                let text = reader.str()?;
                if Some(text.chars().count()) != length(&spans) {
                    return Err(reader.refusal_at(at, "an insert's text as long as its spans"));
                }
                Ok(Self::Insert { spans, text })
            }
            1 => Ok(Self::Delete {
                spans: codec::read_spans(reader, names)?,
            }),
            2 => {
                let key = reader.str()?;
                let value = read_opt_value(reader)?;
                Ok(Self::Mark {
                    key,
                    value,
                    spans: codec::read_spans(reader, names)?,
                })
            }
            3 => {
                let (spans, items) = put(reader, names)?;
                Ok(Self::Put { spans, items })
            }
            4 => Ok(Self::Drop {
                id: ItemId::read(reader, names)?,
            }),
            5 => {
                let id = ItemId::read(reader, names)?;
                Ok(Self::Move {
                    id,
                    span: one(reader, names)?,
                })
            }
            6 => Ok(Self::Set {
                id: ItemId::read(reader, names)?,
                key: reader.str()?,
                value: read_opt_value(reader)?,
            }),
            7 => {
                let parent = parent(reader, names)?;
                let (spans, items) = put(reader, names)?;
                Ok(Self::Nest {
                    parent,
                    spans,
                    items,
                })
            }
            8 => {
                let id = ItemId::read(reader, names)?;
                let parent = parent(reader, names)?;
                Ok(Self::Hang {
                    id,
                    parent,
                    span: one(reader, names)?,
                })
            }
            10 => {
                let at = reader.at();
                match Self::read(reader, names)? {
                    op @ (Self::Delete { .. }
                    | Self::Drop { .. }
                    | Self::Move { .. }
                    | Self::Hang { .. }) => Ok(Self::Ahead(Box::new(op))),
                    _ => Err(reader.refusal_at(at, "a delete, a drop or a move ahead")),
                }
            }
            _ => {
                let item = parent(reader, names)?;
                let n = reader.count()?;
                let mut path = Vec::with_capacity(n.min(reader.rest().len()));
                for _ in 0..n {
                    path.push(reader.str()?);
                }
                Ok(Self::Keyed {
                    item,
                    path,
                    edit: Edit::read(reader)?,
                })
            }
        }
    }
}

/// A put's spans and its items, one a key.
fn put(reader: &mut Reader<'_>, names: &mut Names) -> Result<(Vec<Span>, Vec<Item>), Refusal> {
    let at = reader.at();
    let spans = codec::read_spans(reader, names)?;
    let n = length(&spans).ok_or_else(|| reader.refusal_at(at, "a put's spans within a length"))?;
    let mut items = Vec::with_capacity(n.min(reader.rest().len()));
    for _ in 0..n {
        items.push(Item::read(reader, names)?);
    }
    Ok((spans, items))
}

/// A move's one key.
fn one(reader: &mut Reader<'_>, names: &mut Names) -> Result<Span, Refusal> {
    let at = reader.at();
    if reader.count()? != 1 {
        return Err(reader.refusal_at(at, "a move's one key"));
    }
    let span = codec::read_span(reader, None, names)?;
    if span.len != 1 {
        return Err(reader.refusal_at(at, "a move's one key"));
    }
    Ok(span)
}

fn parent(reader: &mut Reader<'_>, names: &mut Names) -> Result<Option<ItemId>, Refusal> {
    if reader.bool()? {
        Ok(Some(ItemId::read(reader, names)?))
    } else {
        Ok(None)
    }
}

fn ops(out: &mut Bytes, ops: &[Op], names: &mut Names) -> Result<(), crate::Error> {
    out.count(ops.len());
    for op in ops {
        op.write(out, names)?;
    }
    Ok(())
}

fn read_ops(reader: &mut Reader<'_>, names: &mut Names) -> Result<Vec<Op>, Refusal> {
    let n = reader.count()?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(Op::read(reader, names)?);
    }
    Ok(out)
}

/// One record's ops as a row spells them, against the name table of the call that carries it: its
/// writer, the push's, by place 0 ([`super::key::Who::OWN`]) until the field gives it an index,
/// another writer the field had not indexed by its place, and every other writer by index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub ops: Vec<Op>,
}

impl Row {
    /// The places of a call's table that holds its own writer alone, as every device's push does
    /// until a session's rows name other writers.
    pub const OWN: u32 = 1;

    /// Its bytes against a table of `places` names, its writer's tie `own`, which its own places
    /// spell as name place 0 and which no byte of it spells, or every tie spelled where `own` is
    /// none, as a device's store keeps a row; a name past them is refused.
    pub fn encode(&self, places: u32, own: Option<Tie>) -> Result<Vec<u8>, crate::Error> {
        let mut out = Bytes::new();
        ops(&mut out, &self.ops, &mut Names::named(places, own))?;
        Ok(out.finish())
    }

    /// Its bytes as a session frame carries it, its author's tie `own` ([`Names::framed`]); it
    /// reads back by [`Self::decode`].
    pub fn frame(&self, places: u32, own: Tie) -> Result<Vec<u8>, crate::Error> {
        let mut out = Bytes::new();
        ops(&mut out, &self.ops, &mut Names::framed(places, own))?;
        Ok(out.finish())
    }

    /// A row [`Self::encode`] wrote of the writer whose tie is `own`: the reader derives the tie of
    /// the row's own places from its writer, never from its bytes.
    pub fn decode(bytes: &[u8], places: u32, own: Option<Tie>) -> Result<Self, Refusal> {
        Self::read(bytes, &mut Names::named(places, own))
    }

    /// [`Self::decode`] against `names`, which [`Names::reset`] readied for the row's table.
    pub fn read(bytes: &[u8], names: &mut Names) -> Result<Self, Refusal> {
        #[cfg(feature = "counters")]
        let _ops = crate::Phase::enter("rows: ops");
        let mut reader = Reader::new(bytes);
        let ops = read_ops(&mut reader, names)?;
        reader.finish()?;
        Ok(Self { ops })
    }
}

/// A record's ops by the container each lands in, the root (`[]`) first:
/// `addressed = uv(n) (uv(keys) str(key)* lp(row))*`, each `row` a [`Row`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Addressed {
    pub edits: Vec<Edited>,
}

impl Addressed {
    /// Its bytes, each row against its push's table of its own writer alone, whose tie is `own`.
    pub fn encode(&self, own: Tie) -> Result<Vec<u8>, crate::Error> {
        let mut out = Bytes::new();
        out.count(self.edits.len());
        for edited in &self.edits {
            out.count(edited.address.len());
            for key in &edited.address {
                out.str(key);
            }
            let mut row = Bytes::new();
            ops(
                &mut row,
                &edited.ops,
                &mut Names::named(Row::OWN, Some(own)),
            )?;
            out.bytes(&row.finish());
        }
        Ok(out.finish())
    }

    pub fn decode(bytes: &[u8], own: Tie) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let n = reader.count()?;
        let mut edits = Vec::with_capacity(n.min(bytes.len()));
        for _ in 0..n {
            let keys = reader.count()?;
            let mut address = Vec::with_capacity(keys.min(bytes.len()));
            for _ in 0..keys {
                address.push(reader.str()?);
            }
            let ops = Row::decode(&reader.bytes()?, Row::OWN, Some(own))?.ops;
            edits.push(Edited { address, ops });
        }
        reader.finish()?;
        Ok(Self { edits })
    }
}

/// docs/spec/fields/log.yaml, Follow: a kept fold as a follow answers it, its records in the
/// order it applied them, `records = uv(n) (lp(writer) uv(index) zig(counter) lp(addressed)
/// opt(rank))*`, and its fronts, `fronts = uv(n) (raw(principal 8) u64(stamp))*`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Followed {
    pub records: Vec<Landed>,
    pub fronts: Vec<([u8; PRINCIPAL], u64)>,
}

/// A record a fold applied: its writer, the writer's index in the field's dictionary, its
/// counter, its ops as applied, a correction after its own, and the rank it folded at.
#[derive(Clone, Debug, PartialEq)]
pub struct Landed {
    pub writer: crate::Writer,
    pub index: u32,
    pub counter: i64,
    pub edits: Vec<Edited>,
    pub rank: Option<Rank>,
}

impl Followed {
    /// The records of each of a fold's parts in order, then its fronts.
    pub fn decode(parts: &[&[u8]], fronts: Option<&[u8]>) -> Result<Self, Refusal> {
        let mut out = Self::default();
        for bytes in parts {
            let mut reader = Reader::new(bytes);
            let n = reader.count()?;
            out.records.reserve(n.min(bytes.len()));
            for _ in 0..n {
                let at = reader.at();
                let writer = <[u8; crate::WRITER]>::try_from(reader.slice()?)
                    .map(crate::Writer)
                    .map_err(|_| reader.refusal_at(at, "a writer"))?;
                let at = reader.at();
                let index = u32::try_from(reader.count()?)
                    .map_err(|_| reader.refusal_at(at, "an index"))?;
                let counter = reader.i64()?;
                let edits = Addressed::decode(reader.slice()?, writer.tie())?.edits;
                let rank = if reader.bool()? {
                    Some(Rank::read(&mut reader)?)
                } else {
                    None
                };
                out.records.push(Landed {
                    writer,
                    index,
                    counter,
                    edits,
                    rank,
                });
            }
            reader.finish()?;
        }
        if let Some(bytes) = fronts {
            let mut reader = Reader::new(bytes);
            let n = reader.count()?;
            out.fronts.reserve(n.min(bytes.len()));
            for _ in 0..n {
                let principal = reader.array::<PRINCIPAL>()?;
                out.fronts.push((principal, reader.u64()?));
            }
            reader.finish()?;
        }
        Ok(out)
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
    /// Its bytes, each record's ops against its push's table of its own writer alone, whose tie is
    /// `own`, one spelling through every record.
    pub fn encode(&self, own: Tie) -> Result<Vec<u8>, crate::Error> {
        let mut out = Bytes::new();
        out.count(self.logged.len());
        let names = &mut Names::named(Row::OWN, Some(own));
        for logged in &self.logged {
            out.i64(logged.counter);
            ops(&mut out, &logged.ops, names)?;
        }
        Router::new(self.router.clone()).write(&mut out);
        Ok(out.finish())
    }

    pub fn decode(bytes: &[u8], own: Tie) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let n = reader.count()?;
        let mut logged = Vec::with_capacity(n);
        let names = &mut Names::named(Row::OWN, Some(own));
        for _ in 0..n {
            let counter = reader.i64()?;
            logged.push(Logged {
                counter,
                ops: read_ops(&mut reader, names)?,
            });
        }
        let router = Router::read(&mut reader)?
            .entries()
            .iter()
            .copied()
            .collect();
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
