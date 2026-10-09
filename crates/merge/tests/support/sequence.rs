#![allow(
    dead_code,
    reason = "shared by the read and bench binaries, each using a subset"
)]
//! Sequences built in the shapes the order's cost gates read: appended chains, one crowded gap,
//! a fork of concurrent writers, and retracted runs.

use merge::protocol::Address;
use std::hint::black_box;

use merge::{
    decode_group, encode_group,
    protocol::{CanonicalValue, ContainerKind},
    AuthoredOperation, Engine, GroupHeader, OperationId,
};

pub(crate) const BATCH: usize = 200;

pub(crate) struct Sequence {
    pub(crate) engine: Engine,
    counter: u64,
    pub(crate) placements: Vec<OperationId>,
}

impl Sequence {
    pub(crate) fn new() -> Self {
        Self {
            engine: Engine::new(ContainerKind::Sequence),
            counter: 0,
            placements: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self, operations: &[AuthoredOperation]) -> String {
        let header = GroupHeader {
            lineage: [0; 32],
            actor: [0x55; 16],
            counter: self.counter,
            context_root: self.engine.context_root(),
            witness: self.engine.context_witness(&[0x55; 16]),
        };
        self.counter += 1;
        self.deliver(&header, operations)
    }

    pub(crate) fn deliver(
        &mut self,
        header: &GroupHeader,
        operations: &[AuthoredOperation],
    ) -> String {
        let frame = encode_group(header, operations).unwrap();
        let group = decode_group(&frame).unwrap();
        self.engine.deliver(&group);
        for (ordinal, operation) in operations.iter().enumerate() {
            if matches!(
                operation,
                AuthoredOperation::SequenceInsert { .. } | AuthoredOperation::SequenceMove { .. }
            ) {
                self.placements.push(OperationId::of(
                    group.id,
                    u16::try_from(ordinal).expect("an ordinal"),
                ));
            }
        }
        group.id.to_string()
    }

    /// `size` elements, each appended after the last: the anchor chain a person typing a list
    /// builds, which is the deepest shape an ordered container takes.
    pub(crate) fn appended(size: usize) -> Self {
        let mut sequence = Self::new();
        let mut after = None;
        for batch in (0..size).collect::<Vec<_>>().chunks(BATCH) {
            let mut operations = Vec::new();
            for index in batch {
                operations.push(AuthoredOperation::SequenceInsert {
                    container: None,
                    after,
                    value: CanonicalValue::String {
                        value: format!("e{index}"),
                    },
                });
                let ordinal = u16::try_from(operations.len() - 1).expect("an ordinal");
                after = Some(*OperationId::of(sequence.group(), ordinal).as_bytes());
            }
            sequence.push(&operations);
        }
        sequence
    }

    fn group(&self) -> merge::GroupId {
        merge::GroupId::of([0x55; 16], self.counter).expect("an actor")
    }

    /// Retract the elements the placements at `indexes` introduce, `BATCH` to a group.
    pub(crate) fn retract(&mut self, indexes: impl IntoIterator<Item = usize>) {
        let indexes = indexes.into_iter().collect::<Vec<_>>();
        for batch in indexes.chunks(BATCH) {
            let operations = batch
                .iter()
                .map(|&at| AuthoredOperation::SequenceRetract {
                    container: None,
                    element: *self.placements[at].as_bytes(),
                })
                .collect::<Vec<_>>();
            self.push(&operations);
        }
    }

    /// One element inserted in the middle of the sequence.
    pub(crate) fn edit(&mut self) {
        let anchor = *self.placements[self.placements.len() / 2].as_bytes();
        self.push(&[AuthoredOperation::SequenceInsert {
            container: None,
            after: Some(anchor),
            value: CanonicalValue::String {
                value: "edit".to_owned(),
            },
        }]);
    }

    /// The reads a list view makes after an edit: a one-item page halfway down and the page a
    /// captured index resolves.
    pub(crate) fn read(&self, size: usize) {
        let materialized = self.engine.materialized();
        let (length, page) = materialized
            .sequence_page(Address::Root, size / 2, 1)
            .unwrap();
        assert_eq!(page.len(), 1);
        black_box((length, page));
        black_box(
            materialized
                .sequence_page(Address::Root, size / 4, 1)
                .unwrap(),
        );
    }
}

pub(crate) fn value(label: String) -> CanonicalValue {
    CanonicalValue::String { value: label }
}

/// `size` elements all inserted at the start: every one lands in the same gap.
pub(crate) fn same_gap(size: usize) -> Sequence {
    let mut sequence = Sequence::new();
    for batch in (0..size).collect::<Vec<_>>().chunks(BATCH) {
        let operations = batch
            .iter()
            .map(|index| AuthoredOperation::SequenceInsert {
                container: None,
                after: None,
                value: value(format!("g{index}")),
            })
            .collect::<Vec<_>>();
        sequence.push(&operations);
    }
    sequence
}

/// A seed element, then `size` more inserted after it by concurrent writers, `FORK` inserts to a
/// group: one fork of siblings, each round's ordered by writer priority alone. A writer authors
/// within the witness bound as a device does: no more than `WRITERS` heads stand concurrent, so
/// past that many groups the writers go on in rounds, each round's having seen the last.
pub(crate) fn fork(size: usize) -> Sequence {
    const FORK: usize = 250;
    const WRITERS: usize = 1_000;
    let mut sequence = Sequence::new();
    sequence.push(&[AuthoredOperation::SequenceInsert {
        container: None,
        after: None,
        value: value("seed".to_owned()),
    }]);
    let anchor = *sequence.placements[0].as_bytes();
    let batches = (0..size).collect::<Vec<_>>();
    for (round, groups) in batches.chunks(FORK * WRITERS).enumerate() {
        let context_root = sequence.engine.context_root();
        let writers = groups
            .chunks(FORK)
            .enumerate()
            .map(|(writer, _)| {
                let mut actor = [0x10; 16];
                actor[8..].copy_from_slice(&u64::try_from(writer + 1).unwrap().to_be_bytes());
                (actor, sequence.engine.context_witness(&actor))
            })
            .collect::<Vec<_>>();
        for ((actor, witness), batch) in writers.into_iter().zip(groups.chunks(FORK)) {
            let operations = batch
                .iter()
                .map(|index| AuthoredOperation::SequenceInsert {
                    container: None,
                    after: Some(anchor),
                    value: value(format!("f{index}")),
                })
                .collect::<Vec<_>>();
            sequence.deliver(
                &GroupHeader {
                    lineage: [0; 32],
                    actor,
                    counter: u64::try_from(round).unwrap(),
                    context_root,
                    witness,
                },
                &operations,
            );
        }
    }
    sequence
}
