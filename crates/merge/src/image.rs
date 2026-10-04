//! A state image: what a field holds at a fold cut, for a replica to install instead of replaying
//! the history behind it.
//!
//! It carries the operations the field's arena keeps — each live contribution, every sequence,
//! text and tree operation, each container create, each mark with the window its author froze —
//! grouped by the group that wrote them and placed at that group's height, each count's sum, and
//! the clock: every actor's latest group with its height and the root of the context it stood on,
//! and those contexts' tries as the deployment files them (a summary per root, a body per branch).
//! What the field dropped (a contribution a later one or a retraction saw, a retraction whose
//! coverage is settled) is not carried, so an image costs what the field holds and its writers,
//! never its history. `packages/embedded/tests/testkit/merge/image.ts` writes it.
//!
//! `0x03 ‖ epoch u64 ‖ lineage 32 ‖ clock ‖ contexts ‖ nodes ‖ groups ‖ counts ‖ learned`, each
//! list a minimal LEB128 count of its items:
//!
//! - clock: `actor 16 ‖ counter vu64 ‖ height vu64 ‖ (0x00 | 0x01 ‖ cut root 32)`, ascending actor;
//! - contexts: `root 32 ‖ vu32 ‖ summary`; nodes: `vu32 ‖ body`;
//! - groups: `group 24 ‖ height vu64 ‖ vu32 kept`, ascending by height then group, each kept
//!   operation `ordinal vu32 ‖ vu32 ‖ operation ‖ window`, a window `0x00` (none), `0x01` (skip),
//!   `0x02` (named) or `0x03 ‖ bound ‖ bound`, a bound `0x00` (the text's edge), `0x01 ‖ scalar 28`
//!   (beside it) or `0x02 ‖ scalar 28` (holding it);
//! - counts: `(0x00 | 0x01 ‖ operation 26) ‖ vu32 ‖ ASCII decimal sum`;
//! - learned: facts as the clock spells them, for placed groups other than each actor's latest,
//!   which a later witness names; a device keeps here what it learned beside the frames since.
//!
//! What a pulled frame's witness names below the cut travels beside the frame as [`Learned`]:
//! `facts ‖ contexts ‖ nodes`, each list spelled as the image spells it.

use crate::bytes::Reader;
use crate::protocol::Group;
use crate::wire::{decode_kept, scalar_name};
use crate::WireError;

/// A context as a store files it: its root, and its trie's summary.
pub type Filed<'a> = ([u8; 32], &'a [u8]);

/// The leading byte of an image.
pub const IMAGE_TAG: u8 = 0x03;

/// One actor's latest group in the image's clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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
    Beside(String),
    /// Through this scalar, which the window holds.
    Holding(String),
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
    /// Each mark's frozen window, by operation.
    pub windows: Vec<(String, Window)>,
}

/// A decoded image.
#[derive(Clone, Debug)]
pub struct Image<'a> {
    pub epoch: u64,
    pub lineage: [u8; 32],
    pub clock: Vec<Fact>,
    pub contexts: Vec<([u8; 32], &'a [u8])>,
    pub nodes: Vec<&'a [u8]>,
    pub groups: Vec<Kept>,
    /// Each count's sum by container, the root as `""`.
    pub counts: Vec<(String, String)>,
    pub learned: Vec<Fact>,
    /// The groups and counts as they were spelled, which re-encoding carries over verbatim.
    body: &'a [u8],
}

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
        let epoch = u64::from_be_bytes(cursor.array()?);
        let lineage = cursor.array()?;
        let mut clock: Vec<Fact> = Vec::new();
        for _ in 0..cursor.count()? {
            let fact = cursor.fact()?;
            if clock.last().is_some_and(|last| last.actor >= fact.actor) {
                return Err(WireError::NonCanonical);
            }
            clock.push(fact);
        }
        let contexts = cursor.contexts()?;
        let nodes = cursor.nodes()?;
        let body = cursor.0.rest();
        let mut groups: Vec<Kept> = Vec::new();
        let mut last: Option<(u64, [u8; 24])> = None;
        for _ in 0..cursor.count()? {
            let id: [u8; 24] = cursor.array()?;
            let height = cursor.vu64()?;
            if last.is_some_and(|last| last >= (height, id)) {
                return Err(WireError::NonCanonical);
            }
            last = Some((height, id));
            let mut kept = Vec::new();
            let mut windows = Vec::new();
            for _ in 0..cursor.count()? {
                let ordinal = cursor.count()?;
                let operation = cursor.framed()?;
                if let Some(window) = cursor.window()? {
                    windows.push((ordinal, window));
                }
                kept.push((ordinal, operation));
            }
            let group = decode_kept(&id, epoch, lineage, &kept)?;
            let windows = windows
                .into_iter()
                .map(|(ordinal, window)| (format!("{}:{ordinal}", group.id), window))
                .collect();
            groups.push(Kept {
                height,
                group,
                windows,
            });
        }
        let mut counts = Vec::new();
        for _ in 0..cursor.count()? {
            let container = match cursor.byte()? {
                0x00 => String::new(),
                0x01 => crate::wire::operation_name(&cursor.array()?)?,
                _ => return Err(WireError::UnknownTag),
            };
            let sum = std::str::from_utf8(cursor.framed()?).map_err(|_| WireError::InvalidUtf8)?;
            counts.push((container, sum.to_owned()));
        }
        let body = &body[..body.len() - cursor.0.rest().len()];
        let learned = cursor.facts()?;
        if !cursor.0.rest().is_empty() {
            return Err(WireError::TrailingBytes);
        }
        Ok(Self {
            epoch,
            lineage,
            clock,
            contexts,
            nodes,
            groups,
            counts,
            learned,
            body,
        })
    }

    /// This image with `facts`, the contexts they stand on and those contexts' nodes learned
    /// beside it, re-encoded: its groups and counts carried over as they were spelled.
    #[must_use]
    pub fn with_learned(
        &self,
        facts: &[Fact],
        contexts: &[([u8; 32], &[u8])],
        nodes: &[&[u8]],
    ) -> Vec<u8> {
        let mut learned = self.learned.clone();
        for fact in facts {
            if !learned.contains(fact) && !self.clock.contains(fact) {
                learned.push(*fact);
            }
        }
        let mut held_contexts = self.contexts.clone();
        for context in contexts {
            if !held_contexts.iter().any(|(root, _)| *root == context.0) {
                held_contexts.push(*context);
            }
        }
        let mut held_nodes = self.nodes.clone();
        for node in nodes {
            if !held_nodes.contains(node) {
                held_nodes.push(node);
            }
        }
        let mut out = vec![IMAGE_TAG];
        out.extend_from_slice(&self.epoch.to_be_bytes());
        out.extend_from_slice(&self.lineage);
        write_facts(&mut out, &self.clock);
        write_contexts(&mut out, &held_contexts);
        write_nodes(&mut out, &held_nodes);
        out.extend_from_slice(self.body);
        write_facts(&mut out, &learned);
        out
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

fn write_facts(out: &mut Vec<u8>, facts: &[Fact]) {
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
