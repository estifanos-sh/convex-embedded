use merge::{
    engine::{EngineError, MaterializedPositionAnchor},
    protocol::{CanonicalValue, ContainerKind, Group, MarkBoundaryAffinity},
    testkit::scalar_bytes,
    token::{PositionAffinity, PositionKind},
    AuthoredOperation, ScalarId,
};

use crate::replica::{affinity, insert, Replica};

/// A field whose text holds `text`, written by one seed author in the group it returns.
fn seeded(text: &str) -> (Replica, Group, Vec<ScalarId>) {
    let mut seed = Replica::new(0x5e, ContainerKind::Text);
    let (group, inserted) = seed.write(|author| insert(author, None, None, text));
    (seed, group, inserted.scalars)
}

fn raw(scalars: &[ScalarId]) -> Vec<[u8; 28]> {
    let mut raw: Vec<_> = scalars.iter().map(scalar_bytes).collect();
    raw.sort_unstable();
    raw
}

#[test]
fn a_text_fork_isolatedly_rewires_chunk_boundaries_and_old_anchors() {
    let (seed, _, scalars) = seeded(&"a".repeat(3_072));
    let base = seed.engine.clone();
    let before = serde_json::to_vec(&base.observe()).expect("observation encodes");
    let mut fork = base.clone();

    let edit = |actor: u8, after: usize, text: &str| {
        seed.fork(actor)
            .write(|author| insert(author, None, Some(&scalars[after]), text))
            .0
    };
    let edits = [
        edit(0xc3, 1_024, "R"),
        edit(0xe5, 1_023, "C2"),
        edit(0xb2, 1_022, "L"),
        edit(0xd4, 1_023, "C1"),
    ];
    let mut alice = seed.fork(0xa1);
    let (boundary, _) = alice.write(|author| insert(author, None, Some(&scalars[1_023]), "B"));
    for group in [&edits[0], &edits[1], &boundary, &edits[3], &edits[2]] {
        fork.deliver(group).expect("boundary insertion delivers");
    }
    for group in &edits {
        alice.learn(group);
    }

    // The run crosses scalars the concurrent insertions placed inside it, which an author never
    // names as one run, so the frames are written past the author.
    let crossing = raw(&scalars[1_020..=2_050]);
    let mark = alice.frame(&[AuthoredOperation::TextMarkAssign {
        container: None,
        scalars: crossing.clone(),
        key: "strong".to_owned(),
        value: CanonicalValue::Boolean { value: true },
        affinity: affinity(MarkBoundaryAffinity::Fixed),
    }]);
    fork.deliver(&mark).expect("cross-chunk mark delivers");
    let retract = alice.frame(&[AuthoredOperation::TextRetract {
        container: None,
        scalars: crossing,
    }]);
    fork.deliver(&retract)
        .expect("cross-chunk retraction delivers");
    let (anchored, _) =
        alice.write(|author| insert(author, None, Some(&scalars[1_023]), "old-anchor"));
    fork.deliver(&anchored)
        .expect("an insertion after a retracted old scalar delivers");

    assert_eq!(
        serde_json::to_vec(&base.observe()).expect("base observation encodes"),
        before
    );
    assert!(fork
        .observe()
        .get("")
        .and_then(|value| value.get("text"))
        .and_then(serde_json::Value::as_str)
        .is_some_and(|text| text.contains("old-anchor")));
}

#[test]
fn scalar_run_lookup_refuses_noncanonical_unknown_and_overflow_offsets() {
    let (seed, group, _) = seeded("abc");
    let insertion = group.operations[0].id();
    for anchor in [
        format!("{insertion}/01"),
        "unknown/1".to_owned(),
        format!("{insertion}/65536"),
    ] {
        assert_eq!(
            seed.engine.materialized().position_index(
                "",
                None,
                PositionKind::Text,
                PositionAffinity::Left,
                MaterializedPositionAnchor::Scalar(&anchor),
            ),
            Err(EngineError::UnknownPositionAnchor),
            "{anchor}"
        );
    }
}

#[test]
fn text_transaction_rolls_back_and_retries_cascaded_mark_and_retraction_changes() {
    let (mut seed, first, scalars) = seeded("abc");
    let (marked, ()) = seed.write(|author| {
        author
            .text_mark_assign(
                None,
                &scalars,
                "strong",
                CanonicalValue::Boolean { value: true },
                affinity(MarkBoundaryAffinity::Fixed),
            )
            .expect("mark");
    });
    let (retracted, ()) = seed.write(|author| {
        author.text_retract(None, &scalars[1..2]).expect("retract");
    });
    let mut editor = seed.fork(0xed);
    let (edit, inserted) = editor.write(|author| {
        let inserted = insert(author, None, Some(&scalars[0]), "XY");
        author.text_retract(None, &scalars[1..]).expect("retract");
        author
            .text_mark_assign(
                None,
                &scalars[..1],
                "strong",
                CanonicalValue::Boolean { value: false },
                affinity(MarkBoundaryAffinity::Fixed),
            )
            .expect("mark");
        inserted
    });
    let (restore, ()) = editor.write(|author| {
        author
            .text_retract(None, &inserted.scalars)
            .expect("retract");
    });
    let mut base = Replica::new(0x0b, ContainerKind::Text).engine;
    for group in [&first, &marked, &retracted, &restore] {
        base.deliver(group).expect("base delivers");
    }
    let held = base.observe();
    assert!(!base.applied(&restore.id));
    let mut direct = base.clone();
    direct.deliver(&edit).expect("direct edit delivers");
    let expected = direct.observe();
    assert_eq!(expected[""]["text"], "a");

    let mut refused = base.transaction();
    refused.deliver(&edit).expect("speculative edit delivers");
    assert!(refused.engine().applied(&restore.id));
    assert_eq!(refused.engine().observe(), expected);
    assert!(std::ptr::eq(refused.rollback(), &raw const base));
    assert_eq!(base.observe(), held);
    assert!(!base.applied(&edit.id));
    assert!(!base.applied(&restore.id));

    let mut retry = base.transaction();
    retry.deliver(&edit).expect("retry delivers");
    let committed = retry.commit();
    assert_eq!(committed.observe(), expected);
    assert_eq!(base.observe(), held);
    assert!(!base.applied(&restore.id));
}
