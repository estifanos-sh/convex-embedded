//! A group frame is written and read in work linear in what it carries: its bytes and blocks grow
//! no faster than its operations, created containers and context leaves, encoding and decoding
//! alike, counted by the thread's `testkit::Heap`. Every update a
//! field admits is read through this decoder first. Each create's owner is found among the
//! group's publications in one walk, never one walk of the group per create.

use hegel::{generators as gs, Hegel, TestCase};
use merge::{
    checkpoint::ActorClockLeaf,
    decode_group, encode_group,
    protocol::{CanonicalValue, ContainerKind, Operation},
    AuthoredOperation, GroupHeader,
};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::HEAP;

fn operation(kind: u8, text: &str, at: usize) -> AuthoredOperation {
    match kind {
        0 => AuthoredOperation::CountAdd {
            container: None,
            delta: format!("{}", at % 97 + 1),
        },
        1 => AuthoredOperation::SetAdd {
            container: None,
            value: CanonicalValue::String {
                value: format!("{text}{at}"),
            },
        },
        _ => AuthoredOperation::MapAssign {
            container: None,
            key: format!("k{at}"),
            value: CanonicalValue::String {
                value: text.to_owned(),
            },
        },
    }
}

/// `pairs` maps, each created and published under its own root key, `nesting` arrays deep.
fn published(pairs: usize, nesting: usize) -> Vec<AuthoredOperation> {
    let mut authored = Vec::new();
    for pair in 0..pairs {
        let mut value = CanonicalValue::Container {
            container_id: merge::OperationId::of(
                merge::GroupId::of([0x11; 16], 9).expect("an actor"),
                u16::try_from(authored.len()).expect("an ordinal"),
            ),
            kind: ContainerKind::Map,
        };
        for _ in 0..nesting {
            value = CanonicalValue::Array { items: vec![value] };
        }
        authored.push(AuthoredOperation::ContainerCreate { kind: 3 });
        authored.push(AuthoredOperation::MapAssign {
            container: None,
            key: format!("c{pair}"),
            value,
        });
    }
    authored
}

struct Drawn {
    kinds: Vec<u8>,
    texts: Vec<String>,
    nesting: usize,
}

fn spent(drawn: &Drawn, shape: &Shape) -> Work {
    let Drawn {
        kinds,
        texts,
        nesting,
    } = drawn;
    let (operations, leaves, pairs) = (
        shape.count("operations"),
        shape.count("leaves"),
        shape.count("pairs"),
    );
    let header = GroupHeader {
        lineage: [7; 32],
        actor: [0x11; 16],
        counter: 9,
        context_root: [0x22; 32],
        witness: merge::witness::Witness::full(
            &(0..leaves)
                .map(|at| {
                    let mut actor = [0x40; 16];
                    actor[..8].copy_from_slice(&u64::try_from(at).expect("leaf").to_be_bytes());
                    ActorClockLeaf {
                        actor,
                        through_counter: 3,
                        terminal_height: 5,
                    }
                })
                .collect::<Vec<_>>(),
        ),
    };
    let mut authored = published(pairs, *nesting);
    authored.extend(
        (0..operations).map(|at| operation(kinds[at % kinds.len()], &texts[at % texts.len()], at)),
    );
    let (written, frame) = HEAP.measure(|| encode_group(&header, &authored).expect("encodes"));
    let (read, group) = HEAP.measure(|| decode_group(&frame).expect("decodes"));
    assert_eq!(group.operations.len(), operations + 2 * pairs);
    let owned = group
        .operations
        .iter()
        .filter(|operation| {
            matches!(operation, Operation::ContainerCreate { id, owner, .. } if owner != id)
        })
        .count();
    assert_eq!(
        owned, pairs,
        "every create takes the one operation publishing it"
    );
    Work::new()
        .with("encode bytes", written.allocated)
        .with("encode blocks", written.blocks)
        .with("decode bytes", read.allocated)
        .with("decode blocks", read.blocks)
}

#[test]
fn a_frame_encodes_and_decodes_linearly_as_it_scales() {
    // Any one dimension ten times larger stays within a group's 256 operations and a witness's
    // 1024 actors.
    let scaling = Scaling::new(&[
        Dimension::linear("operations", 2, 23),
        Dimension::linear("pairs", 0, 11),
        Dimension::linear("leaves", 1, 102),
    ])
    .slack("encode bytes", 4_096)
    .slack("encode blocks", 16)
    .slack("decode bytes", 4_096)
    .slack("decode blocks", 16);
    Hegel::new(|tc: TestCase| {
        let drawn = Drawn {
            kinds: tc.draw(
                gs::vecs(gs::integers::<u8>().max_value(2))
                    .min_size(1)
                    .max_size(6),
            ),
            texts: tc.draw(gs::vecs(gs::text().max_size(24)).min_size(1).max_size(6)),
            nesting: tc.draw(gs::integers::<usize>().min_value(0).max_value(3)),
        };
        scaling.check(&tc, &mut |shape| spent(&drawn, shape));
    })
    .settings(crate::history::settings(30))
    .run();
}

/// One retraction naming `runs` scalars, each the one scalar of a distinct insertion.
fn retracted(shape: &Shape) -> Work {
    let runs = shape.count("runs");
    let scalars = (0..runs)
        .map(|at| {
            let mut scalar = [0; 28];
            scalar[..16].fill(0x33);
            scalar[16..24].copy_from_slice(&u64::try_from(at).expect("counter").to_be_bytes());
            scalar
        })
        .collect::<Vec<_>>();
    let header = GroupHeader {
        lineage: [7; 32],
        actor: [0x11; 16],
        counter: 0,
        context_root: [0x22; 32],
        witness: merge::witness::Witness::default(),
    };
    let authored = [AuthoredOperation::TextRetract {
        container: None,
        scalars,
    }];
    let (written, frame) = HEAP.measure(|| encode_group(&header, &authored).expect("encodes"));
    let (read, group) = HEAP.measure(|| decode_group(&frame).expect("decodes"));
    assert!(matches!(
        &group.operations[..],
        [Operation::TextRetract { scalar_ids, .. }] if scalar_ids.len() == runs
    ));
    // The encoder's output doubles as it grows, so its bytes allocated are linear only up to that
    // doubling; its blocks are counted instead.
    Work::new()
        .with("encode blocks", written.blocks)
        .with("decode bytes", read.allocated)
        .with("decode blocks", read.blocks)
}

/// A retraction's runs are bounded only by the scalars they name, the 65,536 one insertion may
/// write: a selection typed a character at a time is retracted in one operation whatever its
/// runs, read and written in work linear in them.
#[test]
fn a_retraction_of_many_runs_decodes_linearly_as_it_scales() {
    Scaling::new(&[Dimension::linear("runs", 500, 1_000)])
        .slack("encode blocks", 16)
        .slack("decode bytes", 4_096)
        .slack("decode blocks", 16)
        .run(crate::history::settings(4), retracted);
}
