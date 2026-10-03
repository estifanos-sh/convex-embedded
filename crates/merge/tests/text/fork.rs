use merge::{
    engine::{EngineError, MaterializedPositionAnchor},
    protocol::{CanonicalValue, Container, ContainerKind, Group, Operation},
    token::{PositionAffinity, PositionKind},
    Engine,
};

fn group(
    actor: &str,
    counter: u64,
    dependencies: Vec<String>,
    operations: Vec<Operation>,
) -> Group {
    Group {
        lineage: [0; 32],
        id: format!("{actor}:{counter}"),
        actor_id: actor.to_owned(),
        counter: counter.to_string(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies,
        context_root: None,
        witness: merge::witness::Witness::default(),
        operations,
    }
}

fn insert(
    actor: &str,
    counter: u64,
    dependencies: Vec<String>,
    after: Option<&str>,
    text: &str,
) -> Group {
    let id = format!("{actor}:{counter}");
    group(
        actor,
        counter,
        dependencies,
        vec![Operation::TextInsert {
            id: format!("{id}:0"),
            container_id: "text".to_owned(),
            after_scalar_id: after.map(str::to_owned),
            text: text.to_owned(),
        }],
    )
}

fn scalar(offset: usize) -> String {
    format!("seed:1:0/{offset}")
}

fn engine() -> Engine {
    Engine::new(
        "1",
        &[Container {
            id: "text".to_owned(),
            kind: ContainerKind::Text,
        }],
    )
    .expect("engine opens")
}

#[test]
fn a_text_fork_isolatedly_rewires_chunk_boundaries_and_old_anchors() {
    let seed = insert("seed", 1, Vec::new(), None, &"a".repeat(3_072));
    let mut base = engine();
    base.deliver(&seed).expect("seed delivers");
    let before = serde_json::to_vec(&base.observe()).expect("observation encodes");
    let mut fork = base.clone();

    let boundary = insert("alice", 1, vec![seed.id.clone()], Some(&scalar(1_023)), "B");
    let left = insert("bob", 1, vec![seed.id.clone()], Some(&scalar(1_022)), "L");
    let right = insert("carol", 1, vec![seed.id.clone()], Some(&scalar(1_024)), "R");
    let concurrent_left = insert("dave", 1, vec![seed.id.clone()], Some(&scalar(1_023)), "C1");
    let concurrent_right = insert("erin", 1, vec![seed.id.clone()], Some(&scalar(1_023)), "C2");
    for edit in [
        &right,
        &concurrent_right,
        &boundary,
        &concurrent_left,
        &left,
    ] {
        fork.deliver(edit).expect("boundary insertion delivers");
    }

    let crossing: Vec<String> = (1_020..=2_050).map(scalar).collect();
    let mark = group(
        "alice",
        2,
        vec![
            boundary.id.clone(),
            left.id.clone(),
            right.id.clone(),
            concurrent_left.id,
            concurrent_right.id,
        ],
        vec![Operation::TextMarkAssign {
            id: "alice:2:0".to_owned(),
            container_id: "text".to_owned(),
            scalar_ids: crossing.clone(),
            key: "strong".to_owned(),
            value: CanonicalValue::Boolean { value: true },
            affinity: None,
        }],
    );
    fork.deliver(&mark).expect("cross-chunk mark delivers");

    let retract = group(
        "alice",
        3,
        vec![mark.id.clone()],
        vec![Operation::TextRetract {
            id: "alice:3:0".to_owned(),
            container_id: "text".to_owned(),
            scalar_ids: crossing,
        }],
    );
    fork.deliver(&retract)
        .expect("cross-chunk retraction delivers");
    let anchored = insert(
        "alice",
        4,
        vec![retract.id.clone()],
        Some(&scalar(1_023)),
        "old-anchor",
    );
    fork.deliver(&anchored)
        .expect("an insertion after a retracted old scalar delivers");

    assert_eq!(
        serde_json::to_vec(&base.observe()).expect("base observation encodes"),
        before
    );
    assert!(fork
        .observe()
        .get("text")
        .and_then(|value| value.get("text"))
        .and_then(serde_json::Value::as_str)
        .is_some_and(|text| text.contains("old-anchor")));
}

#[test]
fn scalar_run_lookup_refuses_noncanonical_unknown_and_overflow_offsets() {
    let seed = insert("seed", 1, Vec::new(), None, "abc");
    let mut engine = engine();
    engine.deliver(&seed).expect("seed delivers");

    for anchor in ["seed:1:0/01", "unknown/1", "seed:1:0/65536"] {
        assert_eq!(
            engine.materialized().position_index(
                "text",
                None,
                PositionKind::Text,
                PositionAffinity::Left,
                MaterializedPositionAnchor::Scalar(anchor),
            ),
            Err(EngineError::UnknownPositionAnchor),
            "{anchor}"
        );
    }
}

#[test]
fn text_transaction_rolls_back_and_retries_cascaded_mark_and_retraction_changes() {
    let seed = insert("seed", 1, Vec::new(), None, "abc");
    let marked = group(
        "mark",
        1,
        vec![seed.id.clone()],
        vec![Operation::TextMarkAssign {
            id: "mark:1:0".to_owned(),
            container_id: "text".to_owned(),
            scalar_ids: vec![scalar(0), scalar(1), scalar(2)],
            key: "strong".to_owned(),
            value: CanonicalValue::Boolean { value: true },
            affinity: None,
        }],
    );
    let retracted = group(
        "retract",
        1,
        vec![marked.id.clone()],
        vec![Operation::TextRetract {
            id: "retract:1:0".to_owned(),
            container_id: "text".to_owned(),
            scalar_ids: vec![scalar(1)],
        }],
    );
    let edit = group(
        "edit",
        1,
        vec![retracted.id.clone()],
        vec![
            Operation::TextInsert {
                id: "edit:1:0".to_owned(),
                container_id: "text".to_owned(),
                after_scalar_id: Some(scalar(0)),
                text: "XY".to_owned(),
            },
            Operation::TextRetract {
                id: "edit:1:1".to_owned(),
                container_id: "text".to_owned(),
                scalar_ids: vec![scalar(1), scalar(2)],
            },
            Operation::TextMarkAssign {
                id: "edit:1:2".to_owned(),
                container_id: "text".to_owned(),
                scalar_ids: vec![scalar(0)],
                key: "strong".to_owned(),
                value: CanonicalValue::Boolean { value: false },
                affinity: None,
            },
        ],
    );
    let restore = group(
        "edit",
        2,
        vec![edit.id.clone()],
        vec![Operation::TextRetract {
            id: "edit:2:0".to_owned(),
            container_id: "text".to_owned(),
            scalar_ids: vec!["edit:1:0/0".to_owned(), "edit:1:0/1".to_owned()],
        }],
    );
    let mut base = engine();
    for group in [&seed, &marked, &retracted, &restore] {
        base.deliver(group).expect("base delivers");
    }
    let held = base.observe();
    assert!(!base.applied(&restore.id));
    let mut direct = base.clone();
    direct.deliver(&edit).expect("direct edit delivers");
    let expected = direct.observe();
    assert_eq!(expected["text"]["text"], "a");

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
