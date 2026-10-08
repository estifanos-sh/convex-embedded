//! A mark's window is frozen against what its author held: scalars inserted later inside it are
//! covered, ones outside it are not, and a window that names a run its author did not hold whole
//! covers nothing.

use merge::{
    protocol::{CanonicalValue, ContainerKind, Group, MarkBoundaryAffinity, TextMarkAffinity},
    testkit::scalar_bytes,
    AuthoredOperation, Engine, ScalarId,
};

use crate::{
    history,
    replica::{affinity, insert, Replica},
};

/// Each visible scalar's character and the mark operations rendered on it, from `start`.
fn rendered(engine: &Engine, start: usize) -> Vec<(char, Vec<String>)> {
    engine
        .text_state("")
        .expect("the root text")
        .marked(start)
        .map(|scalar| {
            let marks = scalar
                .marks
                .iter()
                .map(|mark| mark.operation_id.clone())
                .collect();
            (scalar.value, marks)
        })
        .collect()
}

fn base(text: &str) -> (Replica, Vec<ScalarId>) {
    let mut writer = Replica::new(0xaa, ContainerKind::Text);
    let (_, inserted) = writer.write(|author| insert(author, None, None, text));
    (writer, inserted.scalars)
}

fn mark(writer: &mut Replica, scalars: &[ScalarId], key: &str, ends: TextMarkAffinity) -> Group {
    writer
        .write(|author| {
            author
                .text_mark_assign(
                    None,
                    scalars,
                    key,
                    CanonicalValue::Boolean { value: true },
                    ends,
                )
                .expect("a mark");
        })
        .0
}

/// Ten base scalars `0`..`9`, fixed-window marks over chosen ranges on their own keys, then one
/// late scalar after every base scalar, written after the marks and so covered by windows
/// alone: every read of the text agrees with the windows the marks name, from every start.
#[test]
fn late_scalars_render_exactly_the_windows_over_them() {
    let (mut writer, scalars) = base("0123456789");
    let windows = [(1, 4), (0, 9), (3, 3), (5, 8), (2, 6), (7, 9), (4, 5)];
    let marks: Vec<String> = windows
        .iter()
        .enumerate()
        .map(|(index, (from, to))| {
            let group = mark(
                &mut writer,
                &scalars[*from..=*to],
                &format!("k{index}"),
                affinity(MarkBoundaryAffinity::Fixed),
            );
            group.operations[0].id().to_owned()
        })
        .collect();
    for scalar in &scalars {
        writer.write(|author| insert(author, None, Some(scalar), "x"));
    }
    let whole = rendered(&writer.engine, 0);
    assert_eq!(whole.len(), 20);
    for (at, (value, held)) in whole.iter().enumerate() {
        let base = at / 2;
        let mut expected: Vec<String> = windows
            .iter()
            .zip(&marks)
            .filter(|((from, to), _)| {
                if at % 2 == 0 {
                    (*from..=*to).contains(&base)
                } else {
                    *from <= base && base < *to
                }
            })
            .map(|(_, mark)| mark.clone())
            .collect();
        expected.sort();
        let mut held = held.clone();
        held.sort();
        assert_eq!(held, expected, "scalar {at} ({value})");
    }
    for start in 0..20 {
        assert_eq!(
            rendered(&writer.engine, start),
            whole[start..],
            "page from {start}"
        );
    }
    let state = writer.engine.text_state("").expect("the root text");
    for scalar in state.marked(0) {
        assert_eq!(
            state.marked_scalar(&scalar.scalar_id).as_ref(),
            Some(&scalar),
            "point read of {}",
            scalar.scalar_id
        );
    }
    assert_eq!(
        writer.engine.observe()[""]["text"],
        "0x1x2x3x4x5x6x7x8x9x",
        "the value reads every visible scalar in order"
    );
}

/// An expanding window ends before the scalar after its last one: a late scalar inserted
/// after that neighbour is outside it, one inserted before it is inside.
#[test]
fn an_expanding_window_stops_at_its_neighbours() {
    let (mut writer, scalars) = base("ABCD");
    mark(
        &mut writer,
        &scalars[1..=2],
        "k",
        affinity(MarkBoundaryAffinity::Expand),
    );
    writer.write(|author| insert(author, None, Some(&scalars[2]), "I"));
    writer.write(|author| insert(author, None, Some(&scalars[3]), "O"));
    let marked: String = rendered(&writer.engine, 0)
        .into_iter()
        .map(|(value, marks)| {
            if marks.is_empty() {
                value.to_ascii_lowercase()
            } else {
                value
            }
        })
        .collect();
    assert_eq!(marked, "aBCIdo");
}

/// A mark whose named run passes a scalar its author held without naming it applies nothing,
/// read by rank when its author saw the state as it stands.
#[test]
fn a_mark_skipping_a_held_scalar_applies_nothing() {
    let (mut writer, scalars) = base("ABC");
    // An author never names a run with a gap, so the frame is written past it.
    writer.frame(&[AuthoredOperation::TextMarkAssign {
        container: None,
        scalars: vec![scalar_bytes(&scalars[0]), scalar_bytes(&scalars[2])],
        key: "k".to_owned(),
        value: CanonicalValue::Boolean { value: true },
        affinity: affinity(MarkBoundaryAffinity::Fixed),
    }]);
    assert!(rendered(&writer.engine, 0)
        .iter()
        .all(|(_, marks)| marks.is_empty()));
    mark(
        &mut writer,
        &scalars[..2],
        "k",
        affinity(MarkBoundaryAffinity::Fixed),
    );
    let marked = rendered(&writer.engine, 0)
        .into_iter()
        .filter(|(_, marks)| !marks.is_empty())
        .count();
    assert_eq!(marked, 2);
}

/// A window whose every scalar is retracted is empty: the late scalar standing at the rank it
/// would open at lies after its end and stays unmarked.
#[test]
fn an_emptied_window_covers_nothing_at_the_rank_it_opens() {
    let (mut writer, scalars) = base("ABCD");
    mark(
        &mut writer,
        &scalars[1..=2],
        "k",
        affinity(MarkBoundaryAffinity::Fixed),
    );
    writer.write(|author| {
        author
            .text_retract(None, &scalars[1..=2])
            .expect("a retraction");
    });
    writer.write(|author| insert(author, None, Some(&scalars[2]), "X"));
    let whole = rendered(&writer.engine, 0);
    assert_eq!(
        whole.iter().map(|(value, _)| *value).collect::<String>(),
        "AXD"
    );
    assert!(whole.iter().all(|(_, marks)| marks.is_empty()), "{whole:?}");
    assert!(rendered(&writer.engine, 1)
        .iter()
        .all(|(_, marks)| marks.is_empty()));
}

/// Every page and point read of marked text, at every rank of every state a drawn history passes
/// through, agrees with the text rendered whole: the sweep that opens mark windows from an
/// arbitrary rank and the walk that skips hidden segments are held to the full render.
#[test]
fn pages_and_points_agree_with_the_whole_render_at_every_prefix_of_a_drawn_history() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut engine = Replica::new(0x01, ContainerKind::Text).engine;
        for group in history::groups(&tc, ContainerKind::Text) {
            engine.deliver(&group).expect("a group delivers");
            let state = engine.text_state("").expect("the root text");
            let whole: Vec<_> = state.marked(0).collect();
            for start in 0..=whole.len() {
                let page: Vec<_> = state.marked(start).take(3).collect();
                assert_eq!(
                    page,
                    whole[start..(start + 3).min(whole.len())],
                    "page at {start}"
                );
            }
            for scalar in &whole {
                assert_eq!(
                    state.marked_scalar(&scalar.scalar_id).as_ref(),
                    Some(scalar),
                    "point {}",
                    scalar.scalar_id
                );
            }
        }
    })
    .settings(history::settings(200))
    .run();
}
