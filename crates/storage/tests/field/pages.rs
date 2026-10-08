use merge::engine::MaterializedTextScalar;
use merge::protocol::ContainerKind;
use merge::Engine;

use storage::testkit::field::{page_runs, MergeField};
use storage::MergeFieldKind;

/// How many runs `scalars` form when each run is maximal: a scalar continues the one before it
/// exactly when both belong to one insertion at consecutive offsets under the same marks.
fn maximal_runs(scalars: &[MaterializedTextScalar]) -> usize {
    let located = |scalar: &MaterializedTextScalar| {
        let (insert, offset) = scalar.scalar_id.rsplit_once('/').expect("an offset");
        (
            insert.to_owned(),
            offset.parse::<u32>().expect("a numeric offset"),
        )
    };
    scalars
        .iter()
        .enumerate()
        .filter(|(at, scalar)| {
            let Some(previous) = at.checked_sub(1).map(|before| &scalars[before]) else {
                return true;
            };
            let (insert, offset) = located(scalar);
            let (previous_insert, previous_offset) = located(previous);
            !(insert == previous_insert
                && previous_offset + 1 == offset
                && previous.marks == scalar.marks)
        })
        .count()
}

/// Every leaf a text's projection writes holds maximal runs, from every rank its pages may start at.
fn agree(engine: &Engine, container: &str) {
    let materialized = engine.materialized();
    let length = materialized
        .text_scalars(container, 0)
        .expect("text is active")
        .count();
    for start in 0..=length {
        let read = materialized
            .text_scalars(container, start)
            .expect("text is active")
            .collect::<Vec<_>>();
        assert_eq!(
            page_runs(&read).expect("a leaf's runs"),
            maximal_runs(&read),
            "{container} runs from {start}"
        );
    }
}

/// Any drawn text or doc history, admitted on the device as authored, pages every text in maximal
/// runs.
#[test]
fn every_drawn_text_pages_in_maximal_runs() {
    use hegel::{generators as gs, tuples, Generator, TestCase};
    use merge::testkit::{Edit, History, Step};
    hegel::Hegel::new(|tc: TestCase| {
        let (kind, root) = tc.draw(
            gs::sampled_from(vec![
                (MergeFieldKind::Text, ContainerKind::Text),
                (MergeFieldKind::Doc, ContainerKind::Map),
            ])
            .print_as_debug(),
        );
        let steps: Vec<Step> = tc
            .draw(
                gs::vecs(tuples!(
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                    gs::vecs(tuples!(
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                    ))
                    .min_size(1)
                    .max_size(3),
                ))
                .min_size(1)
                .max_size(12),
            )
            .into_iter()
            .map(|(author, peer, edits)| {
                Step(
                    author,
                    peer,
                    edits
                        .into_iter()
                        .map(|(target, action, a, b, value)| Edit(target, action, a, b, value))
                        .collect(),
                )
            })
            .collect();
        let mut field = MergeField::default();
        for frame in History::new(root).author(&steps).into_iter().flatten() {
            field
                .admit(kind, &frame)
                .expect("an authored frame is admitted");
        }
        field
            .with_materialized_engine(kind, |engine| {
                let observed = engine.observe();
                for (container, state) in observed.as_object().expect("observation") {
                    if state["kind"] == "text" {
                        agree(engine, container);
                    }
                }
                Ok(())
            })
            .expect("the field materializes");
    })
    .settings(
        hegel::Settings::new()
            .test_cases(100)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// Scalars of two insertions never share a run, even at consecutive offsets, and an insertion's
/// scalars at offsets that skip one start a run again.
#[test]
fn a_run_holds_one_insertion_s_consecutive_offsets() {
    let scalar = |(insert, offset): (u8, u16)| {
        let mut bytes = [insert; 26];
        bytes[16..].fill(0);
        MaterializedTextScalar {
            scalar_id: format!("{}:0:0/{offset}", merge::bytes::hex(&bytes[..16])),
            production_scalar_id: merge::ScalarId {
                operation_id: merge::OperationId::try_from(bytes.as_slice()).expect("an operation"),
                scalar_offset: offset,
            },
            value: 'a',
            marks: Vec::new(),
        }
    };
    let (x, y) = (0x0a, 0x0b);
    for (ids, runs) in [
        (vec![(x, 0), (x, 1), (x, 2)], 1),
        (vec![(x, 0), (y, 1)], 2),
        (vec![(x, 0), (x, 2)], 2),
        (vec![(x, 1), (y, 0), (y, 1)], 2),
    ] {
        let scalars: Vec<_> = ids.iter().copied().map(scalar).collect();
        assert_eq!(page_runs(&scalars).expect("a leaf's runs"), runs, "{ids:?}");
        assert_eq!(maximal_runs(&scalars), runs, "{ids:?}");
    }
}
