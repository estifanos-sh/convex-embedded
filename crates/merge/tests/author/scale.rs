//! Law: an author locates an anchor, a scalar, or a placement by rank in the persistent order it
//! holds, so the entries it visits are bounded by the edit, never by the document. The gate counts
//! visited order entries; wall time is not asserted.

use std::sync::Arc;

use merge::protocol::ContainerKind;
use merge::testkit::visited;
use merge::testkit::EncodedScalarId;
use merge::GroupHeader;
use merge::{Author, ScalarId};
use merge::{AuthorSequence, AuthorSource, AuthorText, AuthorTree, RawPosition, RawScalar};

const SCALARS_PER_OPERATION: usize = 1_000;

struct Held {
    text: AuthorText,
}

impl AuthorSource for Held {
    fn container_kind(&self, _: merge::OperationId) -> Option<ContainerKind> {
        None
    }

    fn scalars(&self, _: merge::protocol::Address) -> Option<AuthorText> {
        Some(self.text.clone())
    }

    fn sequence(&self, _: merge::protocol::Address) -> Option<AuthorSequence> {
        None
    }

    fn tree(&self, _: merge::protocol::Address) -> Option<AuthorTree> {
        None
    }
}

fn operation(index: usize) -> RawPosition {
    let mut raw = [0; 26];
    raw[..16].copy_from_slice(&[2; 16]);
    raw[16..24].copy_from_slice(&(index as u64).to_be_bytes());
    raw
}

fn scalars(count: usize) -> Vec<RawScalar> {
    (0..count)
        .map(|at| {
            crate::author::scalar_at(
                &operation(at / SCALARS_PER_OPERATION),
                at % SCALARS_PER_OPERATION,
            )
        })
        .collect()
}

fn held_text(held: &[RawScalar]) -> AuthorText {
    let mut text = AuthorText::default();
    text.insert(None, held.iter().copied());
    text
}

fn scalar(raw: &RawScalar) -> ScalarId {
    EncodedScalarId::decode(raw)
        .expect("raw scalar")
        .scalar_id()
}

fn author(text: &AuthorText) -> Author {
    Author::new(
        GroupHeader {
            lineage: [0; 32],
            actor: [1; 16],
            counter: 0,
            context_root: merge::engine::empty_context_root(&[0; 32]),
            witness: merge::witness::Witness::default(),
        },
        ContainerKind::Text,
        Arc::new(Held { text: text.clone() }),
    )
    .expect("author opens")
}

fn counted(run: impl FnOnce()) -> usize {
    let before = visited();
    run();
    visited() - before
}

#[derive(Debug)]
struct Visits {
    anchored_insert: usize,
    pasted_delete: usize,
    capture: usize,
}

fn text_visits(count: usize) -> Visits {
    let held = scalars(count);
    let text = held_text(&held);
    let middle = scalar(&held[count / 2]);
    let anchored_insert = counted(|| {
        crate::author::text(&mut author(&text), None, Some(&middle), "z")
            .expect("insert after a middle scalar");
    });
    let pasted: Vec<ScalarId> = held[count / 2..count / 2 + 512]
        .iter()
        .map(scalar)
        .collect();
    let pasted_delete = counted(|| {
        author(&text)
            .text_retract(None, &pasted)
            .expect("retract a pasted range");
    });
    let capture = counted(|| {
        author(&text)
            .position_capture(
                None,
                None,
                (count / 2) as u64,
                merge::token::PositionAffinity::Right,
            )
            .expect("capture a middle position");
    });
    Visits {
        anchored_insert,
        pasted_delete,
        capture,
    }
}

fn gate(sizes: &[usize], bound: usize) {
    let visits: Vec<Visits> = sizes.iter().map(|count| text_visits(*count)).collect();
    for (count, visit) in sizes.iter().zip(&visits) {
        println!("author text scalars={count} {visit:?}");
    }
    let (Some(small), Some(large)) = (visits.first(), visits.last()) else {
        return;
    };
    for (name, small, large) in [
        (
            "anchored insert",
            small.anchored_insert,
            large.anchored_insert,
        ),
        ("pasted delete", small.pasted_delete, large.pasted_delete),
        ("capture", small.capture, large.capture),
    ] {
        assert!(
            large < small.max(1) * bound,
            "{name} visits grew with the document: {visits:?}"
        );
    }
}

#[test]
fn text_authoring_visits_the_edit_not_the_document() {
    // The order holds stretches, one per insert here, and a chunk holds up to `CHUNK_MAX` of
    // them; both sizes fill chunks, so a lookup's scan of one chunk is at its bound in each.
    gate(&[64_000, 256_000], 2);
}

#[test]
#[ignore = "release scale gate: cargo nextest run --release -p merge --lib --run-ignored only"]
fn text_authoring_visits_stay_bounded_from_64k_to_1m_scalars() {
    gate(&[64_000, 256_000, 1_000_000], 4);
}

struct Placed {
    kind: ContainerKind,
    sequence: AuthorSequence,
    tree: AuthorTree,
}

impl AuthorSource for Placed {
    fn container_kind(&self, _: merge::OperationId) -> Option<ContainerKind> {
        None
    }

    fn scalars(&self, _: merge::protocol::Address) -> Option<AuthorText> {
        None
    }

    fn sequence(&self, _: merge::protocol::Address) -> Option<AuthorSequence> {
        (self.kind == ContainerKind::Sequence).then(|| self.sequence.clone())
    }

    fn tree(&self, _: merge::protocol::Address) -> Option<AuthorTree> {
        (self.kind == ContainerKind::Tree).then(|| self.tree.clone())
    }
}

fn placed(kind: ContainerKind, order: &[RawPosition]) -> Placed {
    let mut sequence = AuthorSequence::default();
    let mut tree = AuthorTree::default();
    let mut after = None;
    for placement in order {
        sequence.place(after.as_ref(), *placement, *placement);
        tree.place(None, after.as_ref(), *placement, *placement);
        after = Some(*placement);
    }
    Placed {
        kind,
        sequence,
        tree,
    }
}

/// Entries visited moving the first placement to right after the middle one.
fn move_visits(kind: ContainerKind, count: usize) -> usize {
    let order: Vec<RawPosition> = (0..count).map(operation).collect();
    let mut author = Author::new(
        GroupHeader {
            lineage: [0; 32],
            actor: [1; 16],
            counter: 0,
            context_root: merge::engine::empty_context_root(&[0; 32]),
            witness: merge::witness::Witness::default(),
        },
        kind,
        Arc::new(placed(kind, &order)),
    )
    .expect("author opens");
    let position = author
        .position_capture(
            None,
            None,
            (count / 2) as u64,
            merge::token::PositionAffinity::Left,
        )
        .expect("capture a middle gap");
    let moved = merge::OperationId::decode(&order[0]).expect("operation");
    counted(|| match kind {
        ContainerKind::Sequence => {
            author
                .sequence_move_at(None, &merge::ElementId::from_operation(moved), &position)
                .expect("move an element to the middle");
        }
        _ => {
            author
                .tree_move_at(None, &merge::NodeId::from_operation(moved), &position)
                .expect("move a node to the middle");
        }
    })
}

#[test]
fn sequence_and_tree_moves_visit_the_edit_not_the_document() {
    let visits: Vec<(ContainerKind, usize, usize)> = [ContainerKind::Sequence, ContainerKind::Tree]
        .into_iter()
        .map(|kind| (kind, move_visits(kind, 4_000), move_visits(kind, 100_000)))
        .collect();
    println!("author move visits at 4000 and 100000 placements: {visits:?}");
    for (kind, small, large) in visits {
        assert!(
            large < small.max(1) * 4,
            "{kind:?} move visits grew: {small} vs {large}"
        );
    }
}

/// Appending one 16 KiB insert, as a paged field grows, visits the chunk that insert writes and
/// no more: the insert is one stretch, and the last chunk splits at a fixed step past its label,
/// so appends never relabel the order they extend.
fn append_visits(chunks: usize) -> usize {
    const CHUNK: usize = 16 * 1024;
    let mut text = AuthorText::default();
    let mut last = None;
    let mut spent = 0;
    for chunk in 0..chunks {
        let written: Vec<RawScalar> = (0..CHUNK)
            .map(|at| crate::author::scalar_at(&operation(chunk), at))
            .collect();
        spent = counted(|| text.insert(last.as_ref(), written.iter().copied()));
        last = written.last().copied();
    }
    spent
}

#[test]
fn appending_a_paged_chunk_visits_the_chunk_not_the_text() {
    let (small, large) = (append_visits(64), append_visits(256));
    println!("append visits at 64 chunks {small}, at 256 chunks {large}");
    assert!(
        large <= small + small / 4,
        "an append grew with the text: {small} vs {large}"
    );
}
