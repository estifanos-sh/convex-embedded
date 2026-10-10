//! A state image: what a field holds at a fold cut, for a replica to install instead of replaying
//! the history behind it.
//!
//! It carries the operations the field's arena keeps — each live contribution, every sequence,
//! text and tree operation, each container create, each mark with the window its author froze —
//! each at the height of the group that wrote it, each count's sum, and the clock: every actor's
//! latest group with its height and the root of the context it stood on, and those contexts' tries
//! as the deployment files them (a summary per root, a body per branch). What the field dropped (a
//! contribution a later one or a retraction saw, a retraction whose coverage is settled) is not
//! carried, so an image costs what the field holds and its writers, never its history.
//! `packages/embedded/src/component/merge/image.ts` writes it.
//!
//! The deployment writes an image a bounded slice at a time, as it walks the clock and the arena,
//! so it is a stream of records in whatever order that walk meets them, and this reader orders
//! them: `0x03 ‖ lineage 32 ‖ record* ‖ 0x00`, each record a tag and its body:
//!
//! - `0x01` fact: `actor 16 ‖ counter vu64 ‖ height vu64 ‖ (0x00 | 0x01 ‖ cut root 32)`, one per
//!   actor;
//! - `0x02` context: `root 32 ‖ vu32 ‖ summary`; `0x03` node: `vu32 ‖ body`;
//! - `0x04` kept operation: `group 24 ‖ height vu64 ‖ ordinal vu32 ‖ vu32 ‖ operation ‖ window`,
//!   every operation of one group at one height, a window `0x00` (none), `0x01` (skip), `0x02`
//!   (named) or `0x03 ‖ bound ‖ bound`, a bound `0x00` (the text's edge), `0x01 ‖ scalar 28`
//!   (beside it) or `0x02 ‖ scalar 28` (holding it);
//! - `0x05` count: `(0x00 | 0x01 ‖ operation 26) ‖ vu32 ‖ sum`, one per container, the sum a
//!   canonical signed decimal (no leading zero, no `-0`).
//!
//! What a pulled frame's witness names below the cut travels beside the frame as [`Learned`]:
//! `facts ‖ contexts ‖ nodes`, each a minimal LEB128 count of its items, each item spelled as its
//! record's body.

use crate::bytes::Reader;
use crate::protocol::Group;
use crate::wire::{decode_kept, scalar_name};
use crate::WireError;

/// A context as a store files it: its root, and its trie's summary.
pub type Filed<'a> = ([u8; 32], &'a [u8]);

/// The leading byte of an image.
pub const IMAGE_TAG: u8 = 0x03;

/// Each record's tag; `END` closes the stream.
const END: u8 = 0x00;
const FACT: u8 = 0x01;
const CONTEXT: u8 = 0x02;
const NODE: u8 = 0x03;
const KEPT: u8 = 0x04;
const COUNT: u8 = 0x05;

/// One actor's latest group in the image's clock.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Fact {
    pub actor: [u8; 16],
    pub counter: u64,
    pub height: u64,
    /// The root of the context the group stood on; `None` for a group that stood on nothing.
    pub cut: Option<[u8; 32]>,
}

/// One end of a frozen mark window.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Bound {
    /// The text's edge.
    Edge,
    /// Beside this scalar, which the window does not hold.
    Beside(crate::ScalarId),
    /// Through this scalar, which the window holds.
    Holding(crate::ScalarId),
}

/// A mark's window as its author held the text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Window {
    /// Its named run skips a scalar its author held: it covers nothing.
    Skip,
    /// It names no scalar its author held: it covers only what it names.
    Named,
    Span {
        start: Bound,
        end: Bound,
    },
}

/// One group as the image carries it.
#[derive(Clone, Debug)]
pub struct Kept {
    pub height: u64,
    /// The group with every operation the image does not carry elided.
    pub group: Group,
    /// Each mark's frozen window, by its ordinal in the group.
    pub windows: Vec<(usize, Window)>,
}

/// A decoded image.
#[derive(Clone, Debug)]
pub struct Image<'a> {
    pub lineage: [u8; 32],
    pub clock: Vec<Fact>,
    pub contexts: Vec<([u8; 32], &'a [u8])>,
    pub nodes: Vec<&'a [u8]>,
    pub groups: Vec<Kept>,
    /// Each count's sum by container, the root as `""`.
    pub counts: Vec<(crate::protocol::Address, num_bigint::BigInt)>,
}

/// The operations of one group an image keeps, gathered from their records.
type Gathered<'a> = (u64, Vec<(usize, &'a [u8], Option<Window>)>);

struct Cursor<'a>(Reader<'a>);

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], WireError> {
        self.0.take(count).ok_or(WireError::Truncated)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        self.take(N)?.try_into().map_err(|_| WireError::Truncated)
    }

    fn byte(&mut self) -> Result<u8, WireError> {
        self.0.byte().ok_or(WireError::Truncated)
    }

    fn count(&mut self) -> Result<usize, WireError> {
        let value = self.0.vu32().map_err(varint)?;
        usize::try_from(value).map_err(|_| WireError::LimitExceeded)
    }

    fn vu64(&mut self) -> Result<u64, WireError> {
        self.0.vu64().map_err(varint)
    }

    fn framed(&mut self) -> Result<&'a [u8], WireError> {
        let length = self.count()?;
        self.take(length)
    }

    fn facts(&mut self) -> Result<Vec<Fact>, WireError> {
        (0..self.count()?).map(|_| self.fact()).collect()
    }

    fn contexts(&mut self) -> Result<Vec<Filed<'a>>, WireError> {
        (0..self.count()?)
            .map(|_| Ok((self.array()?, self.framed()?)))
            .collect()
    }

    fn nodes(&mut self) -> Result<Vec<&'a [u8]>, WireError> {
        (0..self.count()?).map(|_| self.framed()).collect()
    }

    fn fact(&mut self) -> Result<Fact, WireError> {
        let actor = self.array()?;
        let counter = self.vu64()?;
        let height = self.vu64()?;
        let cut = match self.byte()? {
            0x00 => None,
            0x01 => Some(self.array()?),
            _ => return Err(WireError::UnknownTag),
        };
        Ok(Fact {
            actor,
            counter,
            height,
            cut,
        })
    }

    fn bound(&mut self) -> Result<Bound, WireError> {
        match self.byte()? {
            0x00 => Ok(Bound::Edge),
            0x01 => Ok(Bound::Beside(scalar_name(&self.array()?)?)),
            0x02 => Ok(Bound::Holding(scalar_name(&self.array()?)?)),
            _ => Err(WireError::UnknownTag),
        }
    }

    fn window(&mut self) -> Result<Option<Window>, WireError> {
        match self.byte()? {
            0x00 => Ok(None),
            0x01 => Ok(Some(Window::Skip)),
            0x02 => Ok(Some(Window::Named)),
            0x03 => Ok(Some(Window::Span {
                start: self.bound()?,
                end: self.bound()?,
            })),
            _ => Err(WireError::UnknownTag),
        }
    }
}

const fn varint(error: crate::bytes::VarintError) -> WireError {
    match error {
        crate::bytes::VarintError::Truncated => WireError::Truncated,
        crate::bytes::VarintError::NonCanonical => WireError::NonCanonical,
        crate::bytes::VarintError::Overflow => WireError::LimitExceeded,
    }
}

impl<'a> Image<'a> {
    /// The image `bytes` spell, or the first way they do not spell one.
    pub fn decode(bytes: &'a [u8]) -> Result<Self, WireError> {
        let mut cursor = Cursor(Reader::new(bytes));
        if cursor.byte()? != IMAGE_TAG {
            return Err(WireError::UnknownTag);
        }
        let lineage = cursor.array()?;
        let mut clock: Vec<Fact> = Vec::new();
        let mut contexts = Vec::new();
        let mut nodes = Vec::new();
        let mut gathered: crate::hash::HashMap<[u8; 24], Gathered<'a>> =
            crate::hash::HashMap::default();
        let mut counts = Vec::new();
        loop {
            match cursor.byte()? {
                END => break,
                FACT => clock.push(cursor.fact()?),
                CONTEXT => contexts.push((cursor.array()?, cursor.framed()?)),
                NODE => nodes.push(cursor.framed()?),
                KEPT => {
                    let id: [u8; 24] = cursor.array()?;
                    let height = cursor.vu64()?;
                    let ordinal = cursor.count()?;
                    let operation = cursor.framed()?;
                    let window = cursor.window()?;
                    let group = gathered.entry(id).or_insert_with(|| (height, Vec::new()));
                    if group.0 != height {
                        return Err(WireError::NonCanonical);
                    }
                    group.1.push((ordinal, operation, window));
                }
                COUNT => {
                    let container = match cursor.byte()? {
                        0x00 => crate::protocol::Address::Root,
                        0x01 => crate::protocol::Address::Created(crate::wire::operation_name(
                            &cursor.array()?,
                        )?),
                        _ => return Err(WireError::UnknownTag),
                    };
                    let sum = std::str::from_utf8(cursor.framed()?)
                        .map_err(|_| WireError::InvalidUtf8)?;
                    if !crate::protocol::is_decimal(sum) {
                        return Err(WireError::NonCanonical);
                    }
                    let sum = sum
                        .parse::<num_bigint::BigInt>()
                        .map_err(|_| WireError::NonCanonical)?;
                    counts.push((container, sum));
                }
                _ => return Err(WireError::UnknownTag),
            }
        }
        if !cursor.0.rest().is_empty() {
            return Err(WireError::TrailingBytes);
        }
        counts.sort_unstable_by_key(|(container, _)| *container);
        if counts.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(WireError::NonCanonical);
        }
        clock.sort_unstable_by_key(|fact| fact.actor);
        if clock.windows(2).any(|pair| pair[0].actor == pair[1].actor) {
            return Err(WireError::NonCanonical);
        }
        let mut ordered: Vec<([u8; 24], Gathered<'a>)> = gathered.into_iter().collect();
        ordered.sort_unstable_by(|(left, (lh, _)), (right, (rh, _))| (lh, left).cmp(&(rh, right)));
        let mut groups = Vec::with_capacity(ordered.len());
        for (id, (height, mut operations)) in ordered {
            operations.sort_unstable_by_key(|(ordinal, _, _)| *ordinal);
            let mut kept = Vec::with_capacity(operations.len());
            let mut windows = Vec::new();
            for (ordinal, operation, window) in operations {
                if let Some(window) = window {
                    windows.push((ordinal, window));
                }
                kept.push((ordinal, operation));
            }
            let group = decode_kept(&id, lineage, &kept)?;
            groups.push(Kept {
                height,
                group,
                windows,
            });
        }
        Ok(Self {
            lineage,
            clock,
            contexts,
            nodes,
            groups,
            counts,
        })
    }
}

/// What resolving a frame's witness needs that an image did not carry: the facts of the groups it
/// names, the contexts those stood on, and the nodes of those contexts' tries.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Learned<'a> {
    pub facts: Vec<Fact>,
    pub contexts: Vec<([u8; 32], &'a [u8])>,
    pub nodes: Vec<&'a [u8]>,
}

impl<'a> Learned<'a> {
    /// The learned section `bytes` spell, or the first way they do not spell one.
    pub fn decode(bytes: &'a [u8]) -> Result<Self, WireError> {
        let mut cursor = Cursor(Reader::new(bytes));
        let learned = Self {
            facts: cursor.facts()?,
            contexts: cursor.contexts()?,
            nodes: cursor.nodes()?,
        };
        if !cursor.0.rest().is_empty() {
            return Err(WireError::TrailingBytes);
        }
        Ok(learned)
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        write_facts(&mut out, &self.facts);
        write_contexts(&mut out, &self.contexts);
        write_nodes(&mut out, &self.nodes);
        out
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.facts.is_empty() && self.contexts.is_empty() && self.nodes.is_empty()
    }
}

pub(crate) fn write_facts(out: &mut Vec<u8>, facts: &[Fact]) {
    count(out, facts.len());
    for fact in facts {
        out.extend_from_slice(&fact.actor);
        vu64(out, fact.counter);
        vu64(out, fact.height);
        match fact.cut {
            None => out.push(0x00),
            Some(cut) => {
                out.push(0x01);
                out.extend_from_slice(&cut);
            }
        }
    }
}

fn write_contexts(out: &mut Vec<u8>, contexts: &[([u8; 32], &[u8])]) {
    count(out, contexts.len());
    for (root, summary) in contexts {
        out.extend_from_slice(root);
        count(out, summary.len());
        out.extend_from_slice(summary);
    }
}

fn write_nodes(out: &mut Vec<u8>, nodes: &[&[u8]]) {
    count(out, nodes.len());
    for node in nodes {
        count(out, node.len());
        out.extend_from_slice(node);
    }
}

fn vu64(out: &mut Vec<u8>, value: u64) {
    crate::bytes::write_varint(value, out);
}

fn count(out: &mut Vec<u8>, value: usize) {
    vu64(out, u64::try_from(value).unwrap_or(u64::MAX));
}
