//! Drawn document histories whose groups publish and edit a container of one forced kind, for the
//! storage laws that must hold per kind: authored once through `merge::testkit::History`.

use hegel::generators as gs;
use hegel::{tuples, Generator, TestCase};
use merge::protocol::ContainerKind;
use merge::testkit::{Edit, History, Step};

pub(crate) const KINDS: [ContainerKind; 7] = [
    ContainerKind::Cell,
    ContainerKind::Count,
    ContainerKind::Set,
    ContainerKind::Map,
    ContainerKind::Sequence,
    ContainerKind::Text,
    ContainerKind::Tree,
];

/// The value byte `History` reads as a fresh container of `kind`: from 160 it publishes `KINDS[byte
/// % 7]`.
fn publishing(kind: ContainerKind) -> u8 {
    let index = KINDS.iter().position(|each| *each == kind).expect("a kind");
    let rest = (index + 7 - 160 % 7) % 7;
    160 + u8::try_from(rest).expect("under seven")
}

/// Three groups that leave an edit of `kind` inert: the first publishes a container of `kind` at
/// the root's `b` and writes into it; then two authors who learned only it write into it again and
/// retract `b`, so the second write is concurrent with its container's retirement.
fn dormant(kind: ContainerKind) -> [Step; 3] {
    [
        Step(
            0,
            0,
            vec![Edit(0, 0, 1, 0, publishing(kind)), Edit(1, 0, 0, 0, 7)],
        ),
        Step(1, 0, vec![Edit(1, 0, 1, 0, 9)]),
        Step(2, 0, vec![Edit(0, 1, 1, 0, 0)]),
    ]
}

/// The concurrent tree cycle under the root's `a`, as `merge`'s own laws open with it.
fn cycle() -> [Step; 3] {
    [
        Step(
            0,
            0,
            vec![
                Edit(0, 0, 0, 0, 160),
                Edit(1, 0, 0, 0, 0),
                Edit(1, 0, 0, 0, 8),
            ],
        ),
        Step(1, 0, vec![Edit(1, 1, 2, 0, 0)]),
        Step(2, 0, vec![Edit(1, 1, 1, 1, 0)]),
    ]
}

/// One container kind, drawn.
pub(crate) fn kind(tc: &TestCase) -> ContainerKind {
    KINDS[tc.draw(gs::integers::<usize>().max_value(KINDS.len() - 1))]
}

/// A drawn document history scoped to `lineage`: optionally the tree cycle, then a container of
/// `kind` left with an inert edit, then drawn groups that publish containers of `kind` and edit
/// them or edit anything already published.
pub(crate) fn frames(tc: &TestCase, kind: ContainerKind, lineage: [u8; 32]) -> Vec<Vec<u8>> {
    let byte = publishing(kind);
    let drawn = tc.draw(
        gs::vecs(tuples!(
            gs::integers::<u8>(),
            gs::integers::<u8>(),
            hegel::one_of!(
                gs::vecs(tuples!(
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                ))
                .min_size(1)
                .max_size(3),
                tuples!(
                    gs::integers::<u8>(),
                    gs::vecs(tuples!(
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                    ))
                    .min_size(1)
                    .max_size(3),
                )
                .map(move |(key, edits)| {
                    std::iter::once((0, 0, key, 0, byte))
                        .chain(
                            edits
                                .into_iter()
                                .map(|(action, a, b, value)| (1, action % 224, a, b, value % 160)),
                        )
                        .collect::<Vec<_>>()
                }),
            ),
        ))
        .max_size(10),
    );
    let mut steps: Vec<Step> = Vec::new();
    if tc.draw(gs::booleans()) {
        steps.extend(cycle());
    }
    steps.extend(dormant(kind));
    steps.extend(drawn.into_iter().map(|(author, peer, edits)| {
        Step(
            author,
            peer,
            edits
                .into_iter()
                .map(|(target, action, a, b, value)| Edit(target, action, a, b, value))
                .collect(),
        )
    }));
    History::new(ContainerKind::Map)
        .scoped(lineage)
        .author(&steps)
        .into_iter()
        .flatten()
        .collect()
}

/// A drawn text history scoped to `lineage` whose edits insert and retract, never mark: a field a
/// state image carries every operation of.
pub(crate) fn text(tc: &TestCase, lineage: [u8; 32]) -> Vec<Vec<u8>> {
    let drawn = tc.draw(
        gs::vecs(tuples!(
            gs::integers::<u8>(),
            gs::integers::<u8>(),
            gs::vecs(tuples!(
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::integers::<u8>(),
            ))
            .min_size(1)
            .max_size(3),
        ))
        .min_size(1)
        .max_size(10),
    );
    let steps: Vec<Step> = drawn
        .into_iter()
        .map(|(author, peer, edits)| {
            Step(
                author,
                peer,
                edits
                    .into_iter()
                    .map(|(action, a, b, value)| Edit(0, action % 2, a, b, value % 160))
                    .collect(),
            )
        })
        .collect();
    History::new(ContainerKind::Text)
        .scoped(lineage)
        .author(&steps)
        .into_iter()
        .flatten()
        .collect()
}
