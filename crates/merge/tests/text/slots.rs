//! A text-mark slot is one scalar and key: its contributions are derived per scalar from the mark
//! index, and a mark's disposition is decided per scalar.

use merge::{
    decode_group, encode_group,
    engine::{Disposition, MaterializedContribution, SlotName},
    protocol::{
        CanonicalValue, Container, ContainerKind, Group, MarkBoundaryAffinity, TextMarkAffinity,
    },
    AuthoredOperation, Engine, GroupHeader, OperationId,
};

const FIXED: TextMarkAffinity = TextMarkAffinity {
    start: MarkBoundaryAffinity::Fixed,
    end: MarkBoundaryAffinity::Fixed,
};

fn engine() -> Engine {
    Engine::new(
        "1",
        &[Container {
            id: String::new(),
            kind: ContainerKind::Text,
        }],
    )
    .unwrap()
}

/// One replica: its engine and the actor it authors as.
struct Replica {
    engine: Engine,
    actor: u8,
    counter: u64,
}

impl Replica {
    fn new(actor: u8) -> Self {
        Self {
            engine: engine(),
            actor,
            counter: 0,
        }
    }

    fn author(&mut self, operations: &[AuthoredOperation]) -> (Group, [u8; 26]) {
        let frame = encode_group(
            &GroupHeader {
                lineage: [0; 32],
                actor: [self.actor; 16],
                counter: self.counter,
                epoch: 1,
                context_root: self.engine.context_root().unwrap(),
                witness: self.engine.context_witness(&[self.actor; 16]).unwrap(),
            },
            operations,
        )
        .unwrap();
        self.counter += 1;
        let group = decode_group(&frame).unwrap();
        let operation = merge::raw_position(&format!("{}:0", group.id)).unwrap();
        self.engine.deliver(&group).unwrap();
        (group, operation)
    }

    fn mark(&mut self, scalars: &[[u8; 28]], value: Option<bool>) -> Group {
        let operation = match value {
            Some(value) => AuthoredOperation::TextMarkAssign {
                container: None,
                scalars: scalars.to_vec(),
                key: "bold".to_owned(),
                value: CanonicalValue::Boolean { value },
                affinity: FIXED,
            },
            None => AuthoredOperation::TextMarkRetract {
                container: None,
                scalars: scalars.to_vec(),
                key: "bold".to_owned(),
                affinity: FIXED,
            },
        };
        self.author(&[operation]).0
    }

    fn list(&self, scalar: [u8; 28], maximal: bool) -> (usize, Vec<MaterializedContribution>) {
        let scalar = merge::scalar_text(&scalar).unwrap();
        self.engine
            .materialized()
            .contributions(
                "",
                SlotName::Mark {
                    scalar: &scalar,
                    key: "bold",
                },
                maximal,
                0,
                64,
            )
            .unwrap()
    }

    fn get(&self, operation: &OperationId, scalar: [u8; 28]) -> Option<Disposition> {
        let scalar = merge::scalar_text(&scalar).unwrap();
        self.engine
            .materialized()
            .contribution(operation, Some(&scalar))
            .map(|entry| entry.disposition)
    }
}

fn scalar(operation: [u8; 26], offset: u16) -> [u8; 28] {
    let mut scalar = [0; 28];
    scalar[..26].copy_from_slice(&operation);
    scalar[26..].copy_from_slice(&offset.to_be_bytes());
    scalar
}

/// Two replicas holding one four-scalar insertion.
fn pair() -> (Replica, Replica, Vec<[u8; 28]>) {
    let mut left = Replica::new(0x55);
    let mut right = Replica::new(0x66);
    let (group, insert) = left.author(&[AuthoredOperation::TextInsert {
        container: None,
        after: None,
        text: "abcd".to_owned(),
    }]);
    right.engine.deliver(&group).unwrap();
    (
        left,
        right,
        (0..4).map(|offset| scalar(insert, offset)).collect(),
    )
}

fn id(entry: &MaterializedContribution) -> OperationId {
    entry.production_operation_id.unwrap()
}

#[test]
fn concurrent_marks_are_one_scalars_conflict_and_one_mark_stands_differently_per_scalar() {
    let (mut left, mut right, scalars) = pair();
    let wide = left.mark(&scalars, Some(true));
    let narrow = right.mark(&scalars[1..3], Some(false));
    left.engine.deliver(&narrow).unwrap();
    right.engine.deliver(&wide).unwrap();
    for replica in [&left, &right] {
        let (total, entries) = replica.list(scalars[1], false);
        assert_eq!(total, 2);
        let dispositions: Vec<_> = entries.iter().map(|entry| entry.disposition).collect();
        assert_eq!(
            dispositions,
            [Disposition::Current, Disposition::Concurrent]
        );
        assert_eq!(replica.list(scalars[1], true).0, 2, "both are maximal");
        let wide_id = id(&entries[1]);
        assert_eq!(entries[1].key.as_deref(), Some("bold"));
        assert_eq!(
            replica.get(&wide_id, scalars[0]),
            Some(Disposition::Current),
            "the wide mark renders alone on the scalar the narrow one does not name"
        );
        assert_eq!(
            replica.get(&wide_id, scalars[1]),
            Some(Disposition::Concurrent)
        );
        let (total, only) = replica.list(scalars[0], false);
        assert_eq!((total, id(&only[0])), (1, wide_id));
    }
    let maximal = |scalar| {
        let scalar = merge::scalar_text(&scalar).unwrap();
        left.engine
            .materialized()
            .maximal(
                "",
                SlotName::Mark {
                    scalar: &scalar,
                    key: "bold",
                },
            )
            .unwrap()
    };
    assert_eq!(
        maximal(scalars[1]),
        maximal(scalars[2]),
        "every scalar of the conflicted run has the same maximal set"
    );
    assert_ne!(maximal(scalars[0]), maximal(scalars[1]));
}

#[test]
fn a_mark_that_saw_another_replaces_it_on_the_scalars_both_cover() {
    let (mut left, _, scalars) = pair();
    left.mark(&scalars, Some(true));
    left.mark(&scalars[1..2], Some(false));
    left.mark(&scalars[2..3], None);
    let (total, on_one) = left.list(scalars[1], false);
    assert_eq!(total, 2);
    assert_eq!(on_one[0].disposition, Disposition::Current);
    assert_eq!(
        on_one[0].value,
        Some(CanonicalValue::Boolean { value: false })
    );
    assert_eq!(on_one[1].disposition, Disposition::Replaced);
    let wide = id(&on_one[1]);
    assert_eq!(left.list(scalars[1], true).0, 1);
    assert_eq!(left.get(&wide, scalars[0]), Some(Disposition::Current));

    let (_, on_two) = left.list(scalars[2], false);
    assert_eq!(on_two[0].value, None, "a mark retraction carries no value");
    assert_eq!(on_two[0].disposition, Disposition::Current);
    assert_eq!(
        on_two[1].disposition,
        Disposition::Replaced,
        "a mark retraction is ranked in the slot, so what it saw is replaced, never retracted"
    );

    let replacers = |scalar: [u8; 28]| {
        let scalar = merge::scalar_text(&scalar).unwrap();
        let (count, page) = left
            .engine
            .materialized()
            .replacers(&wide, Some(&scalar), 0, 64)
            .unwrap();
        (count, page.iter().map(id).collect::<Vec<_>>())
    };
    assert_eq!(replacers(scalars[1]), (1, vec![id(&on_one[0])]));
    assert_eq!(replacers(scalars[2]), (1, vec![id(&on_two[0])]));
    assert_eq!(replacers(scalars[0]), (0, Vec::new()));
}

#[test]
fn a_mark_read_without_its_scalar_names_nothing() {
    let (mut left, _, scalars) = pair();
    left.mark(&scalars, Some(true));
    let (_, entries) = left.list(scalars[0], false);
    let mark = id(&entries[0]);
    let materialized = left.engine.materialized();
    assert!(materialized.contribution(&mark, None).is_none());
    assert!(materialized.replacers(&mark, None, 0, 64).is_none());
    let unmarked = merge::scalar_text(&scalars[0]).unwrap();
    assert_eq!(
        left.engine
            .materialized()
            .contributions(
                "",
                SlotName::Mark {
                    scalar: &unmarked,
                    key: "italic",
                },
                false,
                0,
                64,
            )
            .unwrap()
            .0,
        0,
        "a key no mark covers lists nothing"
    );
}

#[test]
fn a_scalar_the_text_does_not_render_holds_no_mark_slot() {
    let (mut left, _, scalars) = pair();
    left.mark(&scalars, Some(true));
    left.author(&[AuthoredOperation::TextRetract {
        container: None,
        scalars: vec![scalars[3]],
    }]);
    assert_eq!(left.list(scalars[3], false).0, 0);
    assert_eq!(left.list(scalars[2], false).0, 1);
}

#[test]
fn a_page_of_one_scalars_marks_pages_exactly_in_priority_order() {
    let (mut left, _, scalars) = pair();
    for index in 0..70 {
        left.mark(&scalars, Some(index % 2 == 0));
    }
    let scalar = merge::scalar_text(&scalars[1]).unwrap();
    let slot = SlotName::Mark {
        scalar: &scalar,
        key: "bold",
    };
    let materialized = left.engine.materialized();
    let (total, first) = materialized.contributions("", slot, false, 0, 64).unwrap();
    let (_, rest) = materialized.contributions("", slot, false, 64, 64).unwrap();
    assert_eq!((total, first.len(), rest.len()), (70, 64, 6));
    assert_eq!(first[0].disposition, Disposition::Current);
    assert!(first[1..]
        .iter()
        .chain(&rest)
        .all(|entry| entry.disposition == Disposition::Replaced));
}

/// Work one listing of a middle scalar's mark slot spends in a `size`-scalar text under `marks`
/// marks each naming a 16-scalar run around it: scalars visited, mark candidates tested, and
/// boundaries resolved.
fn slot_work(size: usize, marks: usize) -> (usize, usize, usize) {
    let mut text = Replica::new(0x55);
    let (_, insert) = text.author(&[AuthoredOperation::TextInsert {
        container: None,
        after: None,
        text: "x".repeat(size),
    }]);
    let middle = u16::try_from(size / 2).unwrap();
    let run: Vec<_> = (middle - 8..middle + 8)
        .map(|offset| scalar(insert, offset))
        .collect();
    for _ in 0..marks {
        text.mark(&run, Some(true));
    }
    let far: Vec<_> = (0..4).map(|offset| scalar(insert, offset)).collect();
    text.mark(&far, Some(true));
    let target = merge::scalar_text(&scalar(insert, middle)).unwrap();
    text.engine.work("").unwrap();
    let (total, _) = text
        .engine
        .materialized()
        .contributions(
            "",
            SlotName::Mark {
                scalar: &target,
                key: "bold",
            },
            false,
            0,
            64,
        )
        .unwrap();
    assert_eq!(total, marks);
    let work = text.engine.work("").unwrap();
    (work.visits, work.predicates, work.schedule)
}

#[test]
fn listing_a_scalars_mark_slot_examines_its_covering_marks_never_the_document() {
    let small = slot_work(2_000, 8);
    let large = slot_work(30_000, 8);
    println!("mark slot work at 2k scalars {small:?}, at 30k {large:?}");
    assert_eq!(small, large, "the listing's work grew with the document");
    assert!(
        large.0 <= 32,
        "locating the scalar visited {} order entries",
        large.0
    );
    assert!(
        large.1 <= 2 * 8,
        "the listing tested {} candidates, each covering mark once by window and once by name",
        large.1
    );
    assert!(large.2 <= 9, "the listing resolved {} boundaries", large.2);
}
