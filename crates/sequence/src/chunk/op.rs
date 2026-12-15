//! docs/spec/fields/ids.yaml, Named

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::codec::{opt_value, read_opt_value};

use super::codec::{self, Names};
use super::fold::Edited;
use super::items::{Item, ItemId};
use super::key::Tie;
use super::keyed::Edit;
use super::rank::Rank;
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
    Put {
        spans: Vec<Span>,
        items: Vec<Item>,
    },
    Drop {
        id: ItemId,
    },
    Move {
        id: ItemId,
        span: Span,
    },
    /// docs/spec/fields/kinds.yaml, Diff
    Set {
        id: ItemId,
        key: String,
        value: Option<Value>,
    },
    Nest {
        parent: Option<ItemId>,
        spans: Vec<Span>,
        items: Vec<Item>,
    },
    Hang {
        id: ItemId,
        parent: Option<ItemId>,
        span: Span,
    },
    /// docs/spec/fields/merge.yaml, Holds
    Keyed {
        item: Option<ItemId>,
        path: Vec<String>,
        edit: Edit,
    },
    /// docs/spec/sync/peers.yaml, Ahead
    Ahead(Box<Op>),
}

impl Op {
    /// docs/spec/fields/held.yaml, Reranked
    #[must_use]
    pub fn unranked(&self) -> bool {
        match self {
            Self::Insert { .. }
            | Self::Delete { .. }
            | Self::Mark { .. }
            | Self::Put { .. }
            | Self::Drop { .. }
            | Self::Nest { .. } => true,
            Self::Move { .. } | Self::Set { .. } | Self::Hang { .. } | Self::Keyed { .. } => false,
            Self::Ahead(op) => matches!(**op, Self::Delete { .. }),
        }
    }

    /// docs/spec/fields/held.yaml, Reranked
    #[must_use]
    pub fn ordered(&self) -> bool {
        match self {
            Self::Insert { .. } | Self::Delete { .. } | Self::Keyed { item: None, .. } => false,
            Self::Mark { .. }
            | Self::Put { .. }
            | Self::Drop { .. }
            | Self::Nest { .. }
            | Self::Move { .. }
            | Self::Set { .. }
            | Self::Hang { .. }
            | Self::Keyed { item: Some(_), .. } => true,
            Self::Ahead(op) => !matches!(**op, Self::Delete { .. }),
        }
    }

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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub ops: Vec<Op>,
}

impl Row {
    pub const OWN: u32 = 1;

    pub fn encode(&self, places: u32, own: Option<Tie>) -> Result<Vec<u8>, crate::Error> {
        let mut out = Bytes::new();
        ops(&mut out, &self.ops, &mut Names::named(places, own))?;
        Ok(out.finish())
    }

    pub fn frame(&self, places: u32, own: Tie) -> Result<Vec<u8>, crate::Error> {
        let mut out = Bytes::new();
        ops(&mut out, &self.ops, &mut Names::framed(places, own))?;
        Ok(out.finish())
    }

    pub fn decode(bytes: &[u8], places: u32, own: Option<Tie>) -> Result<Self, Refusal> {
        Self::read(bytes, &mut Names::named(places, own))
    }

    pub fn read(bytes: &[u8], names: &mut Names) -> Result<Self, Refusal> {
        #[cfg(feature = "counters")]
        let _ops = crate::Phase::enter("rows: ops");
        let mut reader = Reader::new(bytes);
        let ops = read_ops(&mut reader, names)?;
        reader.finish()?;
        Ok(Self { ops })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Addressed {
    pub edits: Vec<Edited>,
}

impl Addressed {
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

/// docs/spec/fields/log.yaml, Follow
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Followed {
    pub records: Vec<Landed>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Landed {
    pub writer: crate::Writer,
    pub index: u32,
    pub counter: i64,
    pub edits: Vec<Edited>,
    pub rank: Option<Rank>,
}

impl Followed {
    pub fn decode(parts: &[&[u8]]) -> Result<Self, Refusal> {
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
        Ok(out)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Logged {
    pub counter: i64,
    pub ops: Vec<Op>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub logged: Vec<Logged>,
    pub router: Vec<Entry>,
}

impl Answer {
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

fn length(spans: &[Span]) -> Option<usize> {
    spans
        .iter()
        .try_fold(0_usize, |total, span| total.checked_add(span.len))
}
