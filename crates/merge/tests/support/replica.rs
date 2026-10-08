#![allow(
    dead_code,
    reason = "shared by several test crates, each using a subset"
)]
//! One writer of a field, authoring through the product path: each group is written with
//! [`Author`] against what the replica holds, encoded as a frame, decoded, and delivered as a peer
//! receives it. A test names what it builds by the identities the author hands back.

use std::sync::Arc;

use merge::{
    decode_group, encode_group,
    protocol::{Container, ContainerKind, Group, MarkBoundaryAffinity, TextMarkAffinity},
    token::PositionAffinity,
    Author, AuthorHistory, AuthorSource, AuthoredOperation, ContainerId, Engine, GroupHeader,
    ScalarId, TextInsertion,
};

pub(crate) struct Replica {
    pub(crate) engine: Engine,
    history: Arc<AuthorHistory>,
    actor: [u8; 16],
    counter: u64,
    root: ContainerKind,
}

impl Replica {
    /// A replica of an empty field whose one root is `root`, writing as an actor of sixteen
    /// `actor` bytes.
    pub(crate) fn new(actor: u8, root: ContainerKind) -> Self {
        Self {
            engine: Engine::new(&[Container {
                id: String::new(),
                kind: root,
            }])
            .expect("an empty field"),
            history: Arc::new(AuthorHistory::from_groups([])),
            actor: [actor; 16],
            counter: 0,
            root,
        }
    }

    /// Another writer holding exactly what this one holds.
    pub(crate) fn fork(&self, actor: u8) -> Self {
        Self {
            engine: self.engine.clone(),
            history: Arc::clone(&self.history),
            actor: [actor; 16],
            counter: 0,
            root: self.root,
        }
    }

    fn header(&self) -> GroupHeader {
        GroupHeader {
            actor: self.actor,
            counter: self.counter,
            context_root: self.engine.context_root(),
            lineage: self.engine.lineage(),
            witness: self.engine.context_witness(&self.actor),
        }
    }

    /// Author one group on what this replica holds, apply it here, and hand back the group a peer
    /// receives with whatever the edit returned.
    pub(crate) fn write<T>(&mut self, edit: impl FnOnce(&mut Author) -> T) -> (Group, T) {
        let source: Arc<dyn AuthorSource> = Arc::clone(&self.history) as _;
        let mut author = Author::new(self.header(), self.root, source).expect("an author");
        let made = edit(&mut author);
        let frame = author.finish().expect("an authored group").frame().to_vec();
        (self.received(&frame), made)
    }

    /// One group of exactly `operations`, past every check the author makes, so the engine alone
    /// judges it.
    pub(crate) fn frame(&mut self, operations: &[AuthoredOperation]) -> Group {
        let frame = encode_group(&self.header(), operations).expect("an encoded group");
        self.received(&frame)
    }

    fn received(&mut self, frame: &[u8]) -> Group {
        let group = decode_group(frame).expect("an authored frame decodes");
        self.counter += 1;
        self.learn(&group);
        group
    }

    /// Apply a group another writer authored, as a peer receives it.
    pub(crate) fn learn(&mut self, group: &Group) {
        self.engine.deliver(group).expect("a group delivers");
        let history = Arc::make_mut(&mut self.history);
        for operation in &group.operations {
            history.record(operation);
        }
    }
}

/// Insert `text` into the text `container` after `after`, or at its start.
pub(crate) fn insert(
    author: &mut Author,
    container: Option<&ContainerId>,
    after: Option<&ScalarId>,
    text: &str,
) -> TextInsertion {
    let position = match after {
        Some(scalar) => author.position_relative_scalar(container, scalar, PositionAffinity::Left),
        None => author.position_capture(container, None, 0, PositionAffinity::Left),
    }
    .expect("a held position");
    author
        .text_insert_at(container, &position, text)
        .expect("an insertion")
}

/// The same affinity at both ends of a mark.
pub(crate) const fn affinity(end: MarkBoundaryAffinity) -> TextMarkAffinity {
    TextMarkAffinity { start: end, end }
}

/// The name a read spells a scalar by: its insertion's `actor:counter:ordinal`, then its offset.
pub(crate) fn name(scalar: &ScalarId) -> String {
    let bytes = scalar.operation_id.as_bytes();
    format!(
        "{}:{}:{}/{}",
        merge::bytes::hex(&bytes[..16]),
        u64::from_be_bytes(bytes[16..24].try_into().expect("a counter")),
        u16::from_be_bytes([bytes[24], bytes[25]]),
        scalar.scalar_offset
    )
}
