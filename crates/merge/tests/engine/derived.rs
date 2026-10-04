use merge::hash::{HashMap, HashSet};
use std::collections::BTreeMap;

use merge::change::*;
use merge::change::{OrdinaryKindTag, OrdinaryOrigin, OriginSource};
use merge::engine::*;
use merge::protocol::*;
use merge::protocol::{Container, ContainerOwner, Group, Operation, TextMarkAffinity};

const ACTOR: &str = "a11ce00000000000000000000000000a";
const OTHER: &str = "b0b0000000000000000000000000000b";

fn engine(kind: ContainerKind) -> Engine {
    Engine::new(
        "1",
        &[Container {
            id: "field".to_owned(),
            kind,
        }],
    )
    .expect("engine")
}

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

fn ordinary(counter: u64) -> ChangeOrigin {
    ChangeOrigin::Ordinary(OrdinaryOrigin {
        source: OriginSource::Authoring,
        group_kind: OrdinaryKindTag::Ordinary,
        group_id: format!("{ACTOR}:{counter}"),
    })
}

fn derive(before: &Engine, after: &Engine, origin: ChangeOrigin) -> Vec<ChangeItem> {
    after
        .changes()
        .since(&before.changes().whole().expect("whole"), origin, 7, None)
        .expect("derived change")
}

#[test]
fn every_container_family_derives_from_materialized_before_and_after_cuts() {
    let cases = [
        (
            ContainerKind::Cell,
            Operation::CellAssign {
                id: format!("{ACTOR}:1:0"),
                container_id: "field".to_owned(),
                value: CanonicalValue::String {
                    value: "value".to_owned(),
                },
            },
            "cell",
        ),
        (
            ContainerKind::Count,
            Operation::CountAdd {
                id: format!("{ACTOR}:1:0"),
                container_id: "field".to_owned(),
                delta: "3".to_owned(),
            },
            "count",
        ),
        (
            ContainerKind::Set,
            Operation::SetAdd {
                id: format!("{ACTOR}:1:0"),
                container_id: "field".to_owned(),
                value: CanonicalValue::String {
                    value: "member".to_owned(),
                },
            },
            "set",
        ),
        (
            ContainerKind::Map,
            Operation::MapAssign {
                id: format!("{ACTOR}:1:0"),
                container_id: "field".to_owned(),
                key: "key".to_owned(),
                value: CanonicalValue::String {
                    value: "value".to_owned(),
                },
            },
            "map",
        ),
        (
            ContainerKind::Sequence,
            Operation::SequenceInsert {
                id: format!("{ACTOR}:1:0"),
                container_id: "field".to_owned(),
                element_id: format!("{ACTOR}:1:0"),
                after_position_id: None,
                value: CanonicalValue::String {
                    value: "value".to_owned(),
                },
            },
            "sequence",
        ),
        (
            ContainerKind::Text,
            Operation::TextInsert {
                id: format!("{ACTOR}:1:0"),
                container_id: "field".to_owned(),
                after_scalar_id: None,
                text: "🧪".to_owned(),
            },
            "text",
        ),
        (
            ContainerKind::Tree,
            Operation::TreeInsert {
                id: format!("{ACTOR}:1:0"),
                container_id: "field".to_owned(),
                node_id: format!("{ACTOR}:1:0"),
                parent_node_id: None,
                after_position_id: None,
                value: CanonicalValue::String {
                    value: "node".to_owned(),
                },
            },
            "tree",
        ),
    ];
    for (kind, operation, expected) in cases {
        let before = engine(kind);
        let mut after = before.clone();
        after
            .deliver(&group(ACTOR, 1, Vec::new(), vec![operation]))
            .expect("delivery");
        let items = derive(&before, &after, ordinary(1));
        assert_eq!(items.len(), 1, "{expected}");
        assert_eq!(type_name(&items[0]), expected);
        assert!(item_is_last(&items[0]));
    }
}

/// A sequence delivery of inserts and retracts, derived off the delivery alone, reports what
/// the whole before-and-after diff reports.
#[test]
fn sequence_edits_derive_what_the_whole_diff_derives() {
    let mut current = engine(ContainerKind::Sequence);
    let mut inserted: Vec<String> = Vec::new();
    for step in 1..=60_usize {
        let counter = u64::try_from(step).expect("step");
        let id = format!("{ACTOR}:{counter}:0");
        let operation = if counter.is_multiple_of(4) && !inserted.is_empty() {
            let element_id = inserted.remove(step * 7 % inserted.len());
            Operation::SequenceRetract {
                id,
                container_id: "field".to_owned(),
                element_id,
            }
        } else {
            let anchor =
                (!inserted.is_empty()).then(|| inserted[step * 5 % inserted.len()].clone());
            inserted.push(id.clone());
            Operation::SequenceInsert {
                id: id.clone(),
                container_id: "field".to_owned(),
                element_id: id,
                after_position_id: anchor,
                value: CanonicalValue::String {
                    value: counter.to_string(),
                },
            }
        };
        let dependencies = if counter > 1 {
            vec![format!("{ACTOR}:{}", counter - 1)]
        } else {
            Vec::new()
        };
        let delivered = group(ACTOR, counter, dependencies, vec![operation]);
        let edits = current
            .changes()
            .baseline(std::slice::from_ref(&delivered))
            .expect("edits baseline");
        let whole = current.changes().whole().expect("whole baseline");
        let mut after = current.clone();
        after.deliver(&delivered).expect("delivery");
        let from_edits = after
            .changes()
            .since(&edits, ordinary(counter), counter, None)
            .expect("edits change");
        let from_whole = after
            .changes()
            .since(&whole, ordinary(counter), counter, None)
            .expect("whole change");
        assert_eq!(
            serde_json::to_value(&from_edits).expect("json"),
            serde_json::to_value(&from_whole).expect("json"),
            "delivery {counter}"
        );
        current = after;
    }
}

/// The element ids a sequence change stream leaves, applied in order to `list`: each change
/// removes what it names and places its values after its left neighbour.
fn replayed(mut list: Vec<String>, items: &[ChangeItem]) -> Vec<String> {
    for item in items {
        let ChangeItem::Sequence(change) = item else {
            continue;
        };
        list.retain(|element| !change.removed.contains(element));
        let at = change.left.as_ref().map_or(0, |left| {
            list.iter()
                .position(|element| element == left)
                .expect("left")
                + 1
        });
        for (offset, value) in change.values.iter().enumerate() {
            list.insert(at + offset, value.id.clone());
        }
        if let Some(right) = &change.right {
            let after = at + change.values.len();
            assert_eq!(
                list.get(after),
                Some(right),
                "a change's right neighbour follows it"
            );
        }
    }
    list
}

fn elements(engine: &Engine) -> Vec<String> {
    engine
        .materialized()
        .sequence("field")
        .unwrap_or_default()
        .into_iter()
        .map(|entry| entry.element_id)
        .collect()
}

/// Moves, inserts and retracts of plain elements, derived off the delivery, replay the list
/// from what it was to what it is; a move is its removal where it stood and its placement
/// where it lands.
#[test]
fn sequence_moves_derive_a_change_that_replays_the_list() {
    let mut current = engine(ContainerKind::Sequence);
    let mut inserted: Vec<String> = Vec::new();
    for step in 1..=80_usize {
        let counter = u64::try_from(step).expect("step");
        let id = format!("{ACTOR}:{counter}:0");
        let anchor = (!inserted.is_empty()).then(|| inserted[step * 5 % inserted.len()].clone());
        let operation = match step % 5 {
            0 | 3 if inserted.len() > 2 => Operation::SequenceMove {
                id,
                container_id: "field".to_owned(),
                element_id: inserted[step * 11 % inserted.len()].clone(),
                after_position_id: anchor,
            },
            4 if inserted.len() > 2 => Operation::SequenceRetract {
                id,
                container_id: "field".to_owned(),
                element_id: inserted.remove(step * 7 % inserted.len()),
            },
            _ => {
                inserted.push(id.clone());
                Operation::SequenceInsert {
                    id: id.clone(),
                    container_id: "field".to_owned(),
                    element_id: id,
                    after_position_id: anchor,
                    value: CanonicalValue::String {
                        value: counter.to_string(),
                    },
                }
            }
        };
        let dependencies = if counter > 1 {
            vec![format!("{ACTOR}:{}", counter - 1)]
        } else {
            Vec::new()
        };
        let delivered = group(ACTOR, counter, dependencies, vec![operation]);
        let kept = current
            .changes()
            .baseline(std::slice::from_ref(&delivered))
            .expect("kept baseline");
        let mut after = current.clone();
        after.deliver(&delivered).expect("delivery");
        let items = after
            .changes()
            .since(&kept, ordinary(counter), counter, None)
            .expect("change");
        assert_eq!(
            replayed(elements(&current), &items),
            elements(&after),
            "delivery {step}"
        );
        current = after;
    }
}

/// Plain tree inserts, moves and retracts, derived without the whole engine, report what the
/// whole before-and-after diff reports.
#[test]
fn plain_tree_placements_derive_what_the_whole_diff_derives() {
    let mut current = engine(ContainerKind::Tree);
    let mut nodes: Vec<String> = Vec::new();
    for step in 1..=60_usize {
        let counter = u64::try_from(step).expect("step");
        let id = format!("{ACTOR}:{counter}:0");
        let parent =
            (!nodes.is_empty() && step % 2 == 0).then(|| nodes[step * 3 % nodes.len()].clone());
        let operation = match step % 6 {
            0 if nodes.len() > 3 => Operation::TreeMove {
                id,
                container_id: "field".to_owned(),
                node_id: nodes[step * 5 % nodes.len()].clone(),
                parent_node_id: None,
                after_position_id: None,
            },
            5 if nodes.len() > 3 => Operation::TreeRetract {
                id,
                container_id: "field".to_owned(),
                node_id: nodes.remove(step * 7 % nodes.len()),
            },
            _ => {
                nodes.push(id.clone());
                Operation::TreeInsert {
                    id: id.clone(),
                    container_id: "field".to_owned(),
                    node_id: id,
                    parent_node_id: parent,
                    after_position_id: None,
                    value: CanonicalValue::String {
                        value: counter.to_string(),
                    },
                }
            }
        };
        let dependencies = if counter > 1 {
            vec![format!("{ACTOR}:{}", counter - 1)]
        } else {
            Vec::new()
        };
        let delivered = group(ACTOR, counter, dependencies, vec![operation]);
        let kept = current
            .changes()
            .baseline(std::slice::from_ref(&delivered))
            .expect("kept baseline");
        let whole = current.changes().whole().expect("whole baseline");
        let mut after = current.clone();
        after.deliver(&delivered).expect("delivery");
        let json = |baseline| {
            serde_json::to_value(
                after
                    .changes()
                    .since(baseline, ordinary(counter), counter, None)
                    .expect("change"),
            )
            .expect("json")
        };
        assert_eq!(json(&kept), json(&whole), "delivery {step}");
        current = after;
    }
}

/// A map delivery of plain assignments and retractions, derived without the whole engine,
/// reports what the whole before-and-after diff reports.
#[test]
fn plain_map_assignments_derive_what_the_whole_diff_derives() {
    let mut current = engine(ContainerKind::Map);
    for counter in 1..=40_u64 {
        let delivered = group(
            if counter % 3 == 0 { OTHER } else { ACTOR },
            counter,
            Vec::new(),
            vec![if counter % 5 == 0 {
                Operation::MapRetract {
                    id: format!("{ACTOR}:{counter}:0"),
                    container_id: "field".to_owned(),
                    key: format!("k{}", counter % 7),
                }
            } else {
                Operation::MapAssign {
                    id: format!("{ACTOR}:{counter}:0"),
                    container_id: "field".to_owned(),
                    key: format!("k{}", counter % 7),
                    value: CanonicalValue::String {
                        value: counter.to_string(),
                    },
                }
            }],
        );
        let kept = current
            .changes()
            .baseline(std::slice::from_ref(&delivered))
            .expect("kept baseline");
        let whole = current.changes().whole().expect("whole baseline");
        let mut after = current.clone();
        after.deliver(&delivered).expect("delivery");
        let json = |baseline| {
            serde_json::to_value(
                after
                    .changes()
                    .since(baseline, ordinary(counter), counter, None)
                    .expect("change"),
            )
            .expect("json")
        };
        assert_eq!(json(&kept), json(&whole), "delivery {counter}");
        current = after;
    }
}

#[test]
fn text_marks_and_dynamic_owner_paths_are_derived_from_rich_state() {
    let before = engine(ContainerKind::Map);
    let mut after = before.clone();
    after
        .deliver(&group(
            ACTOR,
            1,
            Vec::new(),
            vec![
                Operation::ContainerCreate {
                    id: format!("{ACTOR}:1:0"),
                    kind: ContainerKind::Text,
                    owner: ContainerOwner {
                        operation_id: format!("{ACTOR}:1:1"),
                        path: Vec::new(),
                    },
                },
                Operation::MapAssign {
                    id: format!("{ACTOR}:1:1"),
                    container_id: "field".to_owned(),
                    key: "body".to_owned(),
                    value: CanonicalValue::Container {
                        container_id: format!("{ACTOR}:1:0"),
                        kind: ContainerKind::Text,
                    },
                },
                Operation::TextInsert {
                    id: format!("{ACTOR}:1:2"),
                    container_id: format!("{ACTOR}:1:0"),
                    after_scalar_id: None,
                    text: "a".to_owned(),
                },
                Operation::TextMarkAssign {
                    id: format!("{ACTOR}:1:3"),
                    container_id: format!("{ACTOR}:1:0"),
                    scalar_ids: vec![format!("{ACTOR}:1:2/0")],
                    key: "bold".to_owned(),
                    value: CanonicalValue::Boolean { value: true },
                    affinity: Some(TextMarkAffinity {
                        start: merge::protocol::MarkBoundaryAffinity::Fixed,
                        end: merge::protocol::MarkBoundaryAffinity::Fixed,
                    }),
                },
            ],
        ))
        .expect("delivery");
    let items = derive(&before, &after, ordinary(1));
    assert_eq!(
        items.iter().map(type_name).collect::<Vec<_>>(),
        ["map", "text", "textMark", "container"]
    );
    let text = items
        .iter()
        .find_map(|item| match item {
            ChangeItem::Text(change) => Some(change),
            _ => None,
        })
        .expect("text change");
    assert_eq!(
        text.owners,
        vec![ChangeAddress {
            kind: ContainerKind::Map,
            reference: None
        }]
    );
    assert!(item_is_last(items.last().expect("last item")));
}

/// A text item applied the way a reader applies it: the removed scalars leave, the runs land
/// after their left neighbour.
fn apply_text(items: &[ChangeItem], scalars: &mut Vec<String>) {
    for item in items {
        let ChangeItem::Text(change) = item else {
            panic!(
                "a keystroke derives text items only, not {}",
                type_name(item)
            );
        };
        let removed: Vec<String> = change.removed.iter().flat_map(ScalarRun::ids).collect();
        scalars.retain(|scalar| !removed.contains(scalar));
        let at = change.left.as_ref().map_or(0, |left| {
            scalars
                .iter()
                .position(|scalar| scalar == left)
                .expect("left neighbour renders")
                + 1
        });
        for run in change.values.iter().rev() {
            scalars.splice(at..at, run.scalars.iter().flat_map(ScalarRun::ids));
        }
    }
}

fn rendered_ids(engine: &Engine) -> Vec<String> {
    engine
        .materialized()
        .plain_text("field")
        .expect("text")
        .iter()
        .map(|scalar| scalar.scalar_id.clone())
        .collect()
}

/// A delivery of text inserts and retracts alone is derived from its operations against a
/// baseline that kept only which retracted scalars rendered, not the text; what it derives
/// applies to the text before to give the text after, including a retract of a scalar that
/// was already gone.
#[test]
fn a_keystroke_is_derived_from_its_operations() {
    let mut before = engine(ContainerKind::Text);
    let seed = group(
        ACTOR,
        1,
        Vec::new(),
        vec![Operation::TextInsert {
            id: format!("{ACTOR}:1:0"),
            container_id: "field".to_owned(),
            after_scalar_id: None,
            text: "hello".to_owned(),
        }],
    );
    before.deliver(&seed).expect("seed");
    let hidden = group(
        ACTOR,
        2,
        vec![seed.id.clone()],
        vec![Operation::TextRetract {
            id: format!("{ACTOR}:2:0"),
            container_id: "field".to_owned(),
            scalar_ids: vec![format!("{ACTOR}:1:0/4")],
        }],
    );
    before.deliver(&hidden).expect("hidden");
    let keystroke = group(
        ACTOR,
        3,
        vec![hidden.id.clone()],
        vec![
            Operation::TextInsert {
                id: format!("{ACTOR}:3:0"),
                container_id: "field".to_owned(),
                after_scalar_id: Some(format!("{ACTOR}:1:0/1")),
                text: "XY".to_owned(),
            },
            Operation::TextRetract {
                id: format!("{ACTOR}:3:1"),
                container_id: "field".to_owned(),
                scalar_ids: vec![format!("{ACTOR}:1:0/2"), format!("{ACTOR}:1:0/4")],
            },
        ],
    );
    let baseline = before
        .changes()
        .baseline(std::slice::from_ref(&keystroke))
        .expect("baseline");
    assert_eq!(baseline.visible_edits("field"), Some(1));
    let mut after = before.clone();
    after.deliver(&keystroke).expect("keystroke");
    let touched = touched_containers(&keystroke);
    let items = after
        .changes()
        .since(&baseline, ordinary(3), 7, Some(&touched))
        .expect("derived change");
    assert_eq!(items.len(), 2);
    let mut scalars = rendered_ids(&before);
    apply_text(&items, &mut scalars);
    assert_eq!(scalars, rendered_ids(&after));
    assert!(item_is_last(items.last().expect("last item")));
}

/// The rendered text as a model: each scalar in order with its marks by key.
type Marked = Vec<(String, BTreeMap<String, String>)>;

fn marked_model(engine: &Engine) -> Marked {
    engine
        .materialized()
        .text("field")
        .expect("text")
        .iter()
        .map(|scalar| {
            let marks = scalar
                .marks
                .iter()
                .map(|mark| {
                    (
                        mark.key.clone(),
                        format!("{}={:?}", mark.operation_id, mark.value),
                    )
                })
                .collect();
            (scalar.scalar_id.clone(), marks)
        })
        .collect()
}

/// Apply derived text and mark items to a model of the text before them.
fn apply_marked(items: &[ChangeItem], model: &mut Marked) -> Result<(), String> {
    for item in items {
        match item {
            ChangeItem::Text(change) => {
                let removed: Vec<String> = change.removed.iter().flat_map(ScalarRun::ids).collect();
                // A scalar a text item removes and places again keeps its marks: only a mark
                // item changes them.
                let kept: HashMap<String, BTreeMap<String, String>> = model
                    .iter()
                    .filter(|(scalar, _)| removed.contains(scalar))
                    .cloned()
                    .collect();
                model.retain(|(scalar, _)| !removed.contains(scalar));
                let at = match change.left.as_ref() {
                    None => 0,
                    Some(left) => {
                        model
                            .iter()
                            .position(|(scalar, _)| scalar == left)
                            .ok_or_else(|| format!("left neighbour {left} is not in the text"))?
                            + 1
                    }
                };
                let inserted: Vec<(String, BTreeMap<String, String>)> = change
                    .values
                    .iter()
                    .flat_map(|run| run.scalars.iter().flat_map(ScalarRun::ids))
                    .map(|scalar| {
                        let marks = kept.get(&scalar).cloned().unwrap_or_default();
                        (scalar, marks)
                    })
                    .collect();
                model.splice(at..at, inserted);
            }
            ChangeItem::TextMark(change) => {
                for scalar in change.scalars.iter().flat_map(ScalarRun::ids) {
                    let Some((_, marks)) = model.iter_mut().find(|(held, _)| *held == scalar)
                    else {
                        continue;
                    };
                    match &change.value {
                        Some(entry) => {
                            marks.insert(
                                change.key.clone(),
                                format!("{}={:?}", entry.operation_id, entry.value),
                            );
                        }
                        None => {
                            marks.remove(&change.key);
                        }
                    }
                }
            }
            other => return Err(format!("a text delivery derived {}", type_name(other))),
        }
    }
    Ok(())
}

/// Law: for any delivery that inserts into, retracts from, and marks one text, the change
/// derived from its operations against a kept baseline applies to the text before to give
/// the text after — the same text the whole-engine comparison reaches — except for marks on
/// scalars the delivery itself inserts, which the edits path leaves to a read.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one generated history loop: draw, derive both ways, compare"
)]
fn mixed_edits_derive_what_the_whole_comparison_derives() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut draw = move |bound: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % u64::try_from(bound.max(1)).expect("bound")).expect("draw")
    };
    for history in 0..24 {
        let mut engine = engine(ContainerKind::Text);
        let seed = group(
            ACTOR,
            1,
            Vec::new(),
            vec![Operation::TextInsert {
                id: format!("{ACTOR}:1:0"),
                container_id: "field".to_owned(),
                after_scalar_id: None,
                text: "abcdefghijklmnopqrstuvwxyz".to_owned(),
            }],
        );
        engine.deliver(&seed).expect("seed");
        let mut last = seed.id.clone();
        for counter in 2..40_u64 {
            let rendered = rendered_ids(&engine);
            let run = |draw: &mut dyn FnMut(usize) -> usize, longest: usize| {
                let start = draw(rendered.len());
                let length = 1 + draw(longest);
                rendered[start..(start + length).min(rendered.len())].to_vec()
            };
            let mut operations = Vec::new();
            for ordinal in 0..=draw(3) {
                let id = format!("{ACTOR}:{counter}:{ordinal}");
                let operation = match (draw(3), rendered.is_empty()) {
                    (_, true) | (0, _) => Operation::TextInsert {
                        id,
                        container_id: "field".to_owned(),
                        after_scalar_id: (!rendered.is_empty() && draw(4) > 0)
                            .then(|| rendered[draw(rendered.len())].clone()),
                        text: "XYZ"[..=draw(3)].to_owned(),
                    },
                    (1, _) => Operation::TextRetract {
                        id,
                        container_id: "field".to_owned(),
                        scalar_ids: run(&mut draw, 4),
                    },
                    _ => Operation::TextMarkAssign {
                        id,
                        container_id: "field".to_owned(),
                        scalar_ids: run(&mut draw, 6),
                        key: ["bold", "italic"][draw(2)].to_owned(),
                        value: CanonicalValue::Boolean {
                            value: draw(2) == 0,
                        },
                        affinity: Some(TextMarkAffinity {
                            start: merge::protocol::MarkBoundaryAffinity::Fixed,
                            end: merge::protocol::MarkBoundaryAffinity::Fixed,
                        }),
                    },
                };
                operations.push(operation);
            }
            let delivery = group(ACTOR, counter, vec![last.clone()], operations);
            let baseline = engine
                .changes()
                .baseline(std::slice::from_ref(&delivery))
                .expect("baseline");
            let mut after = engine.clone();
            after.deliver(&delivery).expect("delivery");
            assert!(
                after.applied(&delivery.id),
                "history {history} group {counter}"
            );
            let touched = touched_containers(&delivery);
            let edits = after
                .changes()
                .since(&baseline, ordinary(counter), 7, Some(&touched))
                .expect("edits derivation");
            let whole = derive(&engine, &after, ordinary(counter));
            let expected = marked_model(&after);
            let inserted: HashSet<String> = expected
                .iter()
                .map(|(scalar, _)| scalar.clone())
                .filter(|scalar| scalar.starts_with(&format!("{ACTOR}:{counter}:")))
                .collect();
            let unmark_inserted = |model: &Marked| -> Marked {
                model
                    .iter()
                    .map(|(scalar, marks)| {
                        let marks = if inserted.contains(scalar) {
                            BTreeMap::new()
                        } else {
                            marks.clone()
                        };
                        (scalar.clone(), marks)
                    })
                    .collect()
            };
            for (path, items) in [("edits", &edits), ("whole", &whole)] {
                let mut model = marked_model(&engine);
                if let Err(error) = apply_marked(items, &mut model) {
                    panic!("history {history} group {counter}: the {path} derivation of {delivery:?} does not apply: {error}\n{items:?}");
                }
                assert_eq!(
                    unmark_inserted(&model),
                    unmark_inserted(&expected),
                    "history {history} group {counter}: the {path} derivation of {delivery:?}"
                );
            }
            engine = after;
            last = delivery.id;
        }
    }
}

/// A mark toggle over sixteen scalars, derived against a kept baseline: its items, the
/// same items a whole-engine comparison derives, and the text read work both took.
fn mark_toggle(size: usize) -> (usize, String, String) {
    let mut before = engine(ContainerKind::Text);
    let seed = group(
        ACTOR,
        1,
        Vec::new(),
        vec![Operation::TextInsert {
            id: format!("{ACTOR}:1:0"),
            container_id: "field".to_owned(),
            after_scalar_id: None,
            text: "x".repeat(size),
        }],
    );
    before.deliver(&seed).expect("seed");
    let mark = group(
        ACTOR,
        2,
        vec![seed.id.clone()],
        vec![Operation::TextMarkAssign {
            id: format!("{ACTOR}:2:0"),
            container_id: "field".to_owned(),
            scalar_ids: (size / 2..size / 2 + 16)
                .map(|offset| format!("{ACTOR}:1:0/{offset}"))
                .collect(),
            key: "strong".to_owned(),
            value: CanonicalValue::Boolean { value: true },
            affinity: Some(TextMarkAffinity {
                start: merge::protocol::MarkBoundaryAffinity::Fixed,
                end: merge::protocol::MarkBoundaryAffinity::Fixed,
            }),
        }],
    );
    before.materialized().text("field").expect("text");
    before.work("field").expect("text work");
    let baseline = before
        .changes()
        .baseline(std::slice::from_ref(&mark))
        .expect("baseline");
    let kept = before.work("field").expect("text work");
    let mut after = before.clone();
    after.deliver(&mark).expect("mark");
    after.work("field").expect("text work");
    let touched = touched_containers(&mark);
    let items = after
        .changes()
        .since(&baseline, ordinary(2), 7, Some(&touched))
        .expect("derived change");
    let derived = after.work("field").expect("text work");
    let whole = derive(&before, &after, ordinary(2));
    (
        kept.visits + derived.visits,
        serde_json::to_string(&items).expect("items"),
        serde_json::to_string(&whole).expect("whole items"),
    )
}

/// Law: deriving a mark toggle's change reads the marked range by rank, not the text.
#[test]
fn a_mark_toggle_derives_its_range_not_the_text() {
    let (small, items, whole) = mark_toggle(1_000);
    assert_eq!(items, whole);
    let (large, items, whole) = mark_toggle(16_000);
    assert_eq!(items, whole);
    println!("cost matrix: mark toggle change text scalars=1000 visits={small} | scalars=16000 visits={large}");
    assert!(
        large < small.max(1) * 2,
        "a mark toggle's change read the text: {small} visits at 1k, {large} at 16k"
    );
}

#[test]
fn text_edit_neighbours_cross_retracted_split_runs() {
    let mut before = engine(ContainerKind::Text);
    let seed = group(
        ACTOR,
        1,
        Vec::new(),
        vec![Operation::TextInsert {
            id: format!("{ACTOR}:1:0"),
            container_id: "field".to_owned(),
            after_scalar_id: None,
            text: "abcdef".to_owned(),
        }],
    );
    before.deliver(&seed).expect("seed");
    let branch = group(
        OTHER,
        1,
        vec![seed.id.clone()],
        vec![Operation::TextInsert {
            id: format!("{OTHER}:1:0"),
            container_id: "field".to_owned(),
            after_scalar_id: Some(format!("{ACTOR}:1:0/2")),
            text: "XY".to_owned(),
        }],
    );
    before.deliver(&branch).expect("split run");
    let hide = group(
        ACTOR,
        2,
        vec![seed.id.clone(), branch.id],
        vec![Operation::TextRetract {
            id: format!("{ACTOR}:2:0"),
            container_id: "field".to_owned(),
            scalar_ids: (0..6)
                .map(|offset| format!("{ACTOR}:1:0/{offset}"))
                .collect(),
        }],
    );
    before
        .deliver(&hide)
        .expect("retract seed but retain anchors");
    let edit = group(
        ACTOR,
        3,
        vec![hide.id],
        vec![
            Operation::TextInsert {
                id: format!("{ACTOR}:3:0"),
                container_id: "field".to_owned(),
                after_scalar_id: Some(format!("{ACTOR}:1:0/1")),
                text: "Z".to_owned(),
            },
            Operation::TextRetract {
                id: format!("{ACTOR}:3:1"),
                container_id: "field".to_owned(),
                scalar_ids: vec![format!("{OTHER}:1:0/0")],
            },
        ],
    );
    let baseline = before
        .changes()
        .baseline(std::slice::from_ref(&edit))
        .expect("baseline");
    let mut after = before.clone();
    after.deliver(&edit).expect("edit after retracted anchor");
    let items = after
        .changes()
        .since(&baseline, ordinary(3), 7, Some(&touched_containers(&edit)))
        .expect("journal");
    let boundaries = items
        .iter()
        .map(|item| {
            let ChangeItem::Text(change) = item else {
                panic!("text change");
            };
            (change.left.clone(), change.right.clone())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        boundaries,
        vec![
            (None, Some(format!("{OTHER}:1:0/1"))),
            (
                Some(format!("{ACTOR}:3:0/0")),
                Some(format!("{OTHER}:1:0/1"))
            ),
        ]
    );
    let mut scalars = rendered_ids(&before);
    apply_text(&items, &mut scalars);
    assert_eq!(scalars, rendered_ids(&after));
}

#[test]
fn oversized_change_derivation_collapses_to_reset() {
    let before = engine(ContainerKind::Map);
    let mut after = before.clone();
    let payload = "x".repeat(196_000);
    after
        .deliver(&group(
            ACTOR,
            1,
            Vec::new(),
            vec![Operation::MapAssign {
                id: format!("{ACTOR}:1:0"),
                container_id: "field".to_owned(),
                key: "first".to_owned(),
                value: CanonicalValue::String {
                    value: payload.clone(),
                },
            }],
        ))
        .expect("first delivery");
    after
        .deliver(&group(
            OTHER,
            1,
            Vec::new(),
            vec![Operation::MapAssign {
                id: format!("{OTHER}:1:0"),
                container_id: "field".to_owned(),
                key: "second".to_owned(),
                value: CanonicalValue::String { value: payload },
            }],
        ))
        .expect("second delivery");

    let items = derive(&before, &after, ordinary(1));
    assert!(matches!(items.as_slice(), [ChangeItem::Reset(_)]));
}

#[test]
fn overlong_change_derivation_collapses_to_reset() {
    let before = engine(ContainerKind::Map);
    let mut after = before.clone();
    for counter in 1..=257_u64 {
        let container = format!("{ACTOR}:{counter}:0");
        let assignment = format!("{ACTOR}:{counter}:1");
        after
            .deliver(&group(
                ACTOR,
                counter,
                Vec::new(),
                vec![
                    Operation::ContainerCreate {
                        id: container.clone(),
                        kind: ContainerKind::Cell,
                        owner: ContainerOwner {
                            operation_id: assignment.clone(),
                            path: Vec::new(),
                        },
                    },
                    Operation::MapAssign {
                        id: assignment,
                        container_id: "field".to_owned(),
                        key: format!("key-{counter}"),
                        value: CanonicalValue::Container {
                            container_id: container,
                            kind: ContainerKind::Cell,
                        },
                    },
                ],
            ))
            .expect("delivery");
    }

    let items = derive(&before, &after, ordinary(257));
    assert!(matches!(items.as_slice(), [ChangeItem::Reset(_)]));
}

#[test]
fn losing_delivery_yields_no_items() {
    let mut before = engine(ContainerKind::Cell);
    let first = group(
        ACTOR,
        1,
        Vec::new(),
        vec![Operation::CellAssign {
            id: format!("{ACTOR}:1:0"),
            container_id: "field".to_owned(),
            value: CanonicalValue::String {
                value: "first".to_owned(),
            },
        }],
    );
    before.deliver(&first).expect("first");
    before
        .deliver(&group(
            ACTOR,
            2,
            vec![first.id.clone()],
            vec![Operation::CellAssign {
                id: format!("{ACTOR}:2:0"),
                container_id: "field".to_owned(),
                value: CanonicalValue::String {
                    value: "winner".to_owned(),
                },
            }],
        ))
        .expect("winner");
    let mut after = before.clone();
    after
        .deliver(&group(
            OTHER,
            1,
            Vec::new(),
            vec![Operation::CellAssign {
                id: format!("{OTHER}:1:0"),
                container_id: "field".to_owned(),
                value: CanonicalValue::String {
                    value: "loser".to_owned(),
                },
            }],
        ))
        .expect("loser");
    assert!(derive(
        &before,
        &after,
        ChangeOrigin::Ordinary(OrdinaryOrigin {
            source: OriginSource::Import,
            group_kind: OrdinaryKindTag::Ordinary,
            group_id: format!("{OTHER}:1"),
        })
    )
    .is_empty());
}

#[test]
fn canonical_order_last_marker_and_overflow_reset_are_stable() {
    let before = engine(ContainerKind::Map);
    let mut small = before.clone();
    small
        .deliver(&group(
            ACTOR,
            1,
            Vec::new(),
            vec![
                Operation::MapAssign {
                    id: format!("{ACTOR}:1:0"),
                    container_id: "field".to_owned(),
                    key: "z".to_owned(),
                    value: CanonicalValue::Null,
                },
                Operation::MapAssign {
                    id: format!("{ACTOR}:1:1"),
                    container_id: "field".to_owned(),
                    key: "a".to_owned(),
                    value: CanonicalValue::Null,
                },
            ],
        ))
        .expect("small");
    let items = derive(&before, &small, ordinary(1));
    let keys = items
        .iter()
        .filter_map(|item| match item {
            ChangeItem::Map(change) => Some(change.key.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(keys, ["a", "z"]);
    assert!(!item_is_last(&items[0]));
    assert!(item_is_last(&items[1]));

    let mut large = before.clone();
    let operations = (0..257)
        .map(|index| Operation::MapAssign {
            id: format!("{ACTOR}:1:{index}"),
            container_id: "field".to_owned(),
            key: format!("{index:04}"),
            value: CanonicalValue::Null,
        })
        .collect();
    large
        .deliver(&group(ACTOR, 1, Vec::new(), operations))
        .expect("large");
    let overflow = derive(&before, &large, ordinary(1));
    assert_eq!(overflow.len(), 1);
    assert!(matches!(overflow[0], ChangeItem::Reset(_)));
}

fn type_name(item: &ChangeItem) -> &'static str {
    match item {
        ChangeItem::Reset(_) => "reset",
        ChangeItem::Cell(_) => "cell",
        ChangeItem::Count(_) => "count",
        ChangeItem::Set(_) => "set",
        ChangeItem::Map(_) => "map",
        ChangeItem::Sequence(_) => "sequence",
        ChangeItem::Text(_) => "text",
        ChangeItem::TextMark(_) => "textMark",
        ChangeItem::Tree(_) => "tree",
        ChangeItem::Container(_) => "container",
    }
}

fn item_is_last(item: &ChangeItem) -> bool {
    match item {
        ChangeItem::Reset(change) => change.is_last,
        ChangeItem::Cell(change) => change.is_last,
        ChangeItem::Count(change) => change.is_last,
        ChangeItem::Set(change) => change.is_last,
        ChangeItem::Map(change) => change.is_last,
        ChangeItem::Sequence(change) => change.is_last,
        ChangeItem::Text(change) => change.is_last,
        ChangeItem::TextMark(change) => change.is_last,
        ChangeItem::Tree(change) => change.is_last,
        ChangeItem::Container(change) => change.is_last,
    }
}
