use crate::document::{group, Doc};
use merge::engine::Engine;
use merge::protocol::{CanonicalValue, MarkBoundaryAffinity, Operation, TextMarkAffinity};
use merge::testkit::TextState;

/// Every page agrees with the whole marked read and with each scalar's own marked point read.
fn agree(state: &TextState) -> Vec<merge::engine::MaterializedTextScalar> {
    let whole = state.marked(0).collect::<Vec<_>>();
    assert_eq!(whole.len(), state.length());
    for start in 0..whole.len() {
        let page = state.marked(start).take(16).collect::<Vec<_>>();
        assert_eq!(
            page,
            whole[start..whole.len().min(start + 16)],
            "page at {start}"
        );
        assert_eq!(
            state.marked_scalar(&whole[start].scalar_id).as_ref(),
            Some(&whole[start]),
            "point read at {start}"
        );
    }
    whole
}

#[test]
fn hidden_bulk_resurrects_between_affinity_marked_ends_exactly() {
    let mut doc = Doc::new();
    let ends = doc.insert(None, "AB".to_owned());
    let mut after = format!("{ends}/0");
    let mut interior = Vec::new();
    for _ in 0..40 {
        let insert = doc.insert(Some(after), "abcdefg".to_owned());
        interior.extend((0..7).map(|offset| format!("{insert}/{offset}")));
        after = format!("{insert}/6");
    }
    let retracts = doc.retract(&interior);
    for (key, affinity) in [
        ("k0", MarkBoundaryAffinity::Expand),
        ("k1", MarkBoundaryAffinity::Fixed),
        ("k0", MarkBoundaryAffinity::Fixed),
    ] {
        doc.mark(
            vec![format!("{ends}/0"), format!("{ends}/1")],
            key,
            affinity,
        );
    }
    let hidden = agree(doc.state());
    assert_eq!(hidden.len(), 2);
    assert!(hidden.iter().all(|scalar| scalar.marks.len() == 2));
    doc.hide(&retracts[..1]);
    // The resurrected interior was written before the marks, so none of them covers it.
    let resurrected = agree(doc.state());
    assert_eq!(resurrected.len(), 2 + 256);
    assert!(resurrected[1..257]
        .iter()
        .all(|scalar| scalar.marks.is_empty()));
    let late = doc.insert(Some(interior[100].clone()), "LATE".to_owned());
    doc.mark(
        interior[102..107].to_vec(),
        "k1",
        MarkBoundaryAffinity::Fixed,
    );
    doc.hide(&retracts[1..]);
    let whole = agree(doc.state());
    assert_eq!(whole.len(), 2 + 280 + 4);
    let at = |id: &str| {
        whole
            .iter()
            .find(|scalar| scalar.scalar_id == id)
            .expect("scalar renders")
    };
    // Written after every mark over the ends: covered by the highest mark of each key.
    for offset in 0..4 {
        let marks = &at(&format!("{late}/{offset}")).marks;
        assert_eq!(
            marks
                .iter()
                .map(|mark| mark.key.as_str())
                .collect::<Vec<_>>(),
            ["k0", "k1"]
        );
    }
    assert_eq!(at(&interior[101]).marks, []);
    for named in &interior[102..107] {
        assert_eq!(at(named).marks.len(), 1);
    }
    assert_eq!(at(&interior[107]).marks, []);
    let replayed = doc.replay();
    assert_eq!(agree(replayed.state()), whole);
    assert_eq!(replayed.engine.observe(), doc.engine.observe());
}

/// Scalars the rebuilt path examines freezing `marks` marks, each written by its own concurrent
/// author over two adjacent scalars of `size`, in a history with a visibility control so every
/// author's view is rebuilt.
fn rebuilt_marks(size: usize, marks: usize) -> (usize, Engine) {
    let mut engine = Doc::new().engine;
    let text = |id: &str, after: Option<&str>, text: String| Operation::TextInsert {
        id: id.to_owned(),
        container_id: "text".to_owned(),
        after_scalar_id: after.map(str::to_owned),
        text,
    };
    for (id, dependencies, operation) in [
        ("a:1", vec![], text("a:1:0", None, "x".repeat(size))),
        (
            "d:1",
            vec!["a:1"],
            text("d:1:0", Some("a:1:0/0"), "z".to_owned()),
        ),
        (
            "c:1",
            vec!["d:1"],
            Operation::GroupVisibilityAssign {
                id: "c:1:0".to_owned(),
                group_id: "d:1".to_owned(),
                visible: false,
            },
        ),
    ] {
        engine
            .deliver(&group(id, &dependencies, vec![operation]))
            .expect("setup delivers");
    }
    let Some(state) = engine.text_state("text") else {
        panic!("text state");
    };
    state.work().take();
    for mark in 0..marks {
        let id = format!("b{mark}:1");
        engine
            .deliver(&group(
                &id,
                &["a:1"],
                vec![Operation::TextMarkAssign {
                    id: format!("{id}:0"),
                    container_id: "text".to_owned(),
                    scalar_ids: vec![
                        format!("a:1:0/{}", 2 * mark + 1),
                        format!("a:1:0/{}", 2 * mark + 2),
                    ],
                    key: "k".to_owned(),
                    value: CanonicalValue::Boolean { value: true },
                    affinity: Some(TextMarkAffinity {
                        start: MarkBoundaryAffinity::Expand,
                        end: MarkBoundaryAffinity::Expand,
                    }),
                }],
            ))
            .expect("mark delivers");
    }
    let Some(state) = engine.text_state("text") else {
        panic!("text state");
    };
    let spent = state.work().take().visits;
    (spent, engine)
}

#[test]
fn rebuilt_mark_boundaries_cost_the_scalars_around_them() {
    for (size, marks) in [(256, 1), (256, 64), (4_096, 64)] {
        let (spent, engine) = rebuilt_marks(size, marks);
        eprintln!("REBUILT_MARKS N={size} M={marks} scalars={spent}");
        assert!(
            spent <= 8 * marks,
            "N={size} M={marks}: examined {spent} scalars"
        );
        let Some(state) = engine.text_state("text") else {
            panic!("text state");
        };
        let marked = state
            .marked(0)
            .filter(|scalar| !scalar.marks.is_empty())
            .count();
        assert_eq!(marked, 2 * marks);
    }
}
