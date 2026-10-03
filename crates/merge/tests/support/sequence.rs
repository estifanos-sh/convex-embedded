#![allow(
    dead_code,
    reason = "shared by the read and bench binaries, each using a subset"
)]
//! Sequences built in the shapes the order's cost gates read: appended chains, one crowded gap,
//! a fork of concurrent writers, and retracted runs.

use std::hint::black_box;

use merge::{
    decode_group, encode_group,
    engine::MaterializedPositionAnchor,
    protocol::{CanonicalValue, Container, ContainerKind},
    token::{PositionAffinity, PositionKind},
    AuthoredOperation, Engine, GroupHeader,
};

pub(crate) const BATCH: usize = 200;

pub(crate) struct Sequence {
    pub(crate) engine: Engine,
    counter: u64,
    pub(crate) placements: Vec<String>,
}

impl Sequence {
    pub(crate) fn new() -> Self {
        Self {
            engine: Engine::new(
                "1",
                &[Container {
                    id: String::new(),
                    kind: ContainerKind::Sequence,
                }],
            )
            .unwrap(),
            counter: 0,
            placements: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self, operations: &[AuthoredOperation]) -> String {
        let header = GroupHeader {
            lineage: [0; 32],
            actor: [0x55; 16],
            counter: self.counter,
            epoch: 1,
            context_root: self.engine.context_root().unwrap(),
            witness: self.engine.context_witness(&[0x55; 16]).unwrap(),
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
        self.engine.deliver(&group).unwrap();
        for (ordinal, operation) in operations.iter().enumerate() {
            if matches!(
                operation,
                AuthoredOperation::SequenceInsert { .. } | AuthoredOperation::SequenceMove { .. }
            ) {
                self.placements.push(format!("{}:{ordinal}", group.id));
            }
        }
        group.id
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
                let id = format!("{}:{}", sequence.group_id(), operations.len() - 1);
                after = Some(merge::raw_position(&id).unwrap());
            }
            sequence.push(&operations);
        }
        sequence
    }

    fn group_id(&self) -> String {
        format!("{}:{}", merge::bytes::hex(&[0x55; 16]), self.counter)
    }

    /// Retract the elements the placements at `indexes` introduce, `BATCH` to a group.
    pub(crate) fn retract(&mut self, indexes: impl IntoIterator<Item = usize>) {
        let indexes = indexes.into_iter().collect::<Vec<_>>();
        for batch in indexes.chunks(BATCH) {
            let operations = batch
                .iter()
                .map(|&at| AuthoredOperation::SequenceRetract {
                    container: None,
                    element: merge::raw_position(&self.placements[at]).unwrap(),
                })
                .collect::<Vec<_>>();
            self.push(&operations);
        }
    }

    /// One element inserted in the middle of the sequence.
    pub(crate) fn edit(&mut self) {
        let anchor = merge::raw_position(&self.placements[self.placements.len() / 2]).unwrap();
        self.push(&[AuthoredOperation::SequenceInsert {
            container: None,
            after: Some(anchor),
            value: CanonicalValue::String {
                value: "edit".to_owned(),
            },
        }]);
    }

    /// The reads a list view makes after an edit: a one-item page halfway down, the page a
    /// captured index resolves, the index of a held position, and the end.
    pub(crate) fn read(&self, size: usize) {
        let materialized = self.engine.materialized();
        let (length, page) = materialized.sequence_page("", size / 2, 1).unwrap();
        assert_eq!(page.len(), 1);
        black_box((length, page));
        black_box(materialized.sequence_page("", size / 4, 1).unwrap());
        let anchor = &self.placements[size / 3];
        black_box(
            materialized
                .position_index(
                    "",
                    None,
                    PositionKind::Sequence,
                    PositionAffinity::Right,
                    MaterializedPositionAnchor::Position(anchor),
                )
                .unwrap(),
        );
        black_box(
            materialized
                .position_index(
                    "",
                    None,
                    PositionKind::Sequence,
                    PositionAffinity::Right,
                    MaterializedPositionAnchor::End,
                )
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

/// A seed element, then `size` more inserted after it by concurrent writers who all saw only the
/// seed: one fork of siblings ordered by writer priority alone.
pub(crate) fn fork(size: usize) -> Sequence {
    let mut sequence = Sequence::new();
    sequence.push(&[AuthoredOperation::SequenceInsert {
        container: None,
        after: None,
        value: value("seed".to_owned()),
    }]);
    let anchor = merge::raw_position(&sequence.placements[0]).unwrap();
    let context_root = sequence.engine.context_root().unwrap();
    let context = sequence.engine.context_witness(&[0x10; 16]).unwrap();
    // 250 inserts a writer keeps a million within the 4,096 writers one causal context names.
    for (writer, batch) in (0..size).collect::<Vec<_>>().chunks(250).enumerate() {
        let mut actor = [0x10; 16];
        actor[8..].copy_from_slice(&u64::try_from(writer + 1).unwrap().to_be_bytes());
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
                counter: 0,
                epoch: 1,
                context_root,
                witness: context.clone(),
            },
            &operations,
        );
    }
    sequence
}

/// `size` appended elements, a group retracting a batch of them, and that group hidden again:
/// the retracted elements come back.
pub(crate) fn resurrection(size: usize) -> Sequence {
    let mut sequence = Sequence::appended(size);
    let retracted = (0..BATCH)
        .map(|at| AuthoredOperation::SequenceRetract {
            container: None,
            element: merge::raw_position(&sequence.placements[at * (size / BATCH)]).unwrap(),
        })
        .collect::<Vec<_>>();
    let group = sequence.push(&retracted);
    let target = merge::raw_position(&format!("{group}:0")).unwrap();
    let mut hidden = [0; 24];
    hidden.copy_from_slice(&target[..24]);
    sequence.push(&[AuthoredOperation::GroupVisibilityAssign {
        group: hidden,
        visible: false,
    }]);
    let (length, _) = sequence
        .engine
        .materialized()
        .sequence_page("", 0, 0)
        .unwrap();
    assert_eq!(length, size, "every retracted element came back");
    sequence
}
