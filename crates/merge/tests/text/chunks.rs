use std::collections::{BTreeMap, BTreeSet};

use hegel::generators as gs;
use merge::engine::MaterializedTextScalar;
use merge::protocol::{
    CanonicalValue, Container, ContainerKind, MarkBoundaryAffinity, TextMarkAffinity,
};
use merge::{decode_group, encode_group, AuthoredOperation, Engine, GroupHeader};

use crate::history::{groups, order, settings};

/// Each chunk the text holds, by label, with the scalars it renders and how.
fn rendered(engine: &Engine) -> BTreeMap<u128, Vec<MaterializedTextScalar>> {
    let materialized = engine.materialized();
    let mut rank = 0;
    let mut out = BTreeMap::new();
    for (label, count) in materialized.text_chunks("").unwrap_or_default() {
        let scalars = materialized
            .text_scalars("", rank)
            .into_iter()
            .flatten()
            .take(count)
            .collect();
        rank += count;
        out.insert(label, scalars);
    }
    out
}

/// Every chunk a delivery renders anew is one the text reports written since its last
/// projection, whatever the groups deliver and in whatever order: a projection that rewrites only
/// the chunks reported written stays the text, marks a concurrent author placed included.
#[test]
fn every_chunk_a_delivery_renders_anew_is_reported_written() {
    hegel::Hegel::new(|tc| {
        let groups = groups(&tc, ContainerKind::Text);
        let mut engine = Engine::new(&[Container {
            id: String::new(),
            kind: ContainerKind::Text,
        }])
        .expect("text engine");
        for at in order(&tc, groups.len()) {
            let before = rendered(&engine);
            engine.text_projected("");
            engine.deliver(&groups[at]).expect("deliver");
            let Some(Some(changes)) = engine.materialized().text_projection_changes("") else {
                continue;
            };
            let written: BTreeSet<u128> =
                changes.written.iter().map(|(label, ..)| *label).collect();
            for (label, scalars) in rendered(&engine) {
                if !written.contains(&label) {
                    assert_eq!(before.get(&label), Some(&scalars), "chunk {label:x}");
                }
            }
        }
    })
    .settings(settings(200))
    .run();
}

/// Delivers one group `actor` authors at `counter` against what `author` holds, to `engine`; the
/// operation the group's first operation is.
fn deliver(
    engine: &mut Engine,
    author: &Engine,
    actor: u8,
    counter: u64,
    operation: AuthoredOperation,
) -> [u8; 26] {
    let group = decode_group(
        &encode_group(
            &GroupHeader {
                lineage: [0; 32],
                actor: [actor; 16],
                counter,
                context_root: author.context_root().expect("root"),
                witness: author.context_witness(&[actor; 16]).expect("witness"),
            },
            &[operation],
        )
        .expect("frame"),
    )
    .expect("group");
    engine.deliver(&group).expect("deliver");
    merge::raw_position(&format!("{}:0", group.id)).expect("position")
}

fn scalar(insert: &[u8; 26], offset: usize) -> [u8; 28] {
    let mut scalar = [0; 28];
    scalar[..26].copy_from_slice(insert);
    scalar[26..].copy_from_slice(&u16::try_from(offset).expect("offset").to_be_bytes());
    scalar
}

/// A mark whose author had not seen runs inserted between its ends covers them, so its arrival
/// renders anew a chunk holding only those runs, which the mark names nothing in: the text reports
/// it written with every chunk between the mark's ends.
#[test]
fn a_mark_reports_every_chunk_between_its_ends_written() {
    hegel::Hegel::new(|tc| {
        const PIECE: usize = 4_096;
        let pieces = tc.draw(gs::integers::<usize>().min_value(3).max_value(5));
        let late = tc.draw(
            gs::integers::<usize>()
                .min_value(PIECE + 1)
                .max_value(6_000),
        );
        let anchor = tc.draw(gs::integers::<usize>().min_value(1).max_value(pieces - 2));
        let first = tc.draw(gs::integers::<usize>().max_value(PIECE - 1));
        let last = tc.draw(gs::integers::<usize>().max_value(PIECE - 1));
        let mut engine = Engine::new(&[Container {
            id: String::new(),
            kind: ContainerKind::Text,
        }])
        .expect("text engine");
        let mut inserts: Vec<[u8; 26]> = Vec::new();
        for piece in 0..pieces {
            let author = engine.clone();
            let after = inserts.last().map(|insert| scalar(insert, PIECE - 1));
            inserts.push(deliver(
                &mut engine,
                &author,
                0x55,
                u64::try_from(piece).expect("counter"),
                AuthoredOperation::TextInsert {
                    container: None,
                    after,
                    text: "x".repeat(PIECE),
                },
            ));
        }
        let marker = engine.clone();
        // Runs of one letter each, more than a chunk holds, so some chunk holds them alone.
        let mut after = scalar(&inserts[anchor], PIECE / 2);
        for counter in 0..late {
            let author = engine.clone();
            let run = deliver(
                &mut engine,
                &author,
                0x66,
                u64::try_from(counter).expect("counter"),
                AuthoredOperation::TextInsert {
                    container: None,
                    after: Some(after),
                    text: "y".to_owned(),
                },
            );
            after = scalar(&run, 0);
        }
        let named = (0..pieces)
            .flat_map(|piece| (0..PIECE).map(move |offset| (piece, offset)))
            .filter(|(piece, offset)| {
                (*piece, *offset) >= (0, first) && (*piece, *offset) <= (pieces - 1, last)
            })
            .map(|(piece, offset)| scalar(&inserts[piece], offset))
            .collect();
        engine.text_projected("");
        let before = rendered(&engine);
        deliver(
            &mut engine,
            &marker,
            0x77,
            0,
            AuthoredOperation::TextMarkAssign {
                container: None,
                scalars: named,
                key: "bold".to_owned(),
                value: CanonicalValue::Boolean { value: true },
                affinity: TextMarkAffinity {
                    start: MarkBoundaryAffinity::Fixed,
                    end: MarkBoundaryAffinity::Fixed,
                },
            },
        );
        let Some(Some(changes)) = engine.materialized().text_projection_changes("") else {
            panic!("a mark leaves the text's chunks to update");
        };
        let written: BTreeSet<u128> = changes.written.iter().map(|(label, ..)| *label).collect();
        let after = rendered(&engine);
        assert!(after != before, "the mark renders");
        for (label, scalars) in after {
            if !written.contains(&label) {
                assert_eq!(before.get(&label), Some(&scalars), "chunk {label:x}");
            }
        }
    })
    .settings(settings(20))
    .run();
}
