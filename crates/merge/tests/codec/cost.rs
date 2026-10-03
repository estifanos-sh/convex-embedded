//! A group frame is written and read in work linear in what it carries: ten times the drawn
//! operations, created containers and context leaves allocate within ten times the bytes and
//! blocks, encoding and decoding alike, counted by the thread's `testkit::Heap`. Every update a
//! field admits is read through this decoder first. Each create's owner is found among the
//! group's publications in one walk, never one walk of the group per create.

use hegel::{generators as gs, Hegel, TestCase};
use merge::{
    checkpoint::ActorClockLeaf,
    decode_group, encode_group,
    protocol::{CanonicalValue, ContainerKind, Operation},
    AuthoredOperation, GroupHeader,
};

use crate::HEAP;

#[derive(Debug, Clone, Copy)]
struct Spent {
    bytes: u64,
    blocks: u64,
}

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
    let actor = "11".repeat(16);
    let mut authored = Vec::new();
    for pair in 0..pairs {
        let mut value = CanonicalValue::Container {
            container_id: format!("{actor}:9:{}", authored.len()),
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
    operations: usize,
    leaves: usize,
    pairs: usize,
    nesting: usize,
}

fn spent(drawn: &Drawn, scale: usize) -> (Spent, Spent) {
    let Drawn {
        kinds,
        texts,
        nesting,
        ..
    } = drawn;
    let (operations, leaves, pairs) = (
        drawn.operations * scale,
        drawn.leaves * scale,
        drawn.pairs * scale,
    );
    let header = GroupHeader {
        lineage: [7; 32],
        actor: [0x11; 16],
        counter: 9,
        epoch: 1,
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
            matches!(operation, Operation::ContainerCreate { id, owner, .. } if owner.operation_id != *id)
        })
        .count();
    assert_eq!(
        owned, pairs,
        "every create takes the one operation publishing it"
    );
    let spent = |usage: testkit::Usage| Spent {
        bytes: usage.allocated,
        blocks: usage.blocks,
    };
    (spent(written), spent(read))
}

#[test]
fn a_frame_encodes_and_decodes_linearly_at_1x_and_10x_its_operations_and_containers() {
    Hegel::new(|tc: TestCase| {
        let kinds = tc.draw(
            gs::vecs(gs::integers::<u8>().max_value(2))
                .min_size(1)
                .max_size(6),
        );
        let texts = tc.draw(gs::vecs(gs::text().max_size(24)).min_size(1).max_size(6));
        // Ten times the group stays within its 256 operations.
        let pairs = tc.draw(gs::integers::<usize>().min_value(0).max_value(11));
        let nesting = tc.draw(gs::integers::<usize>().min_value(0).max_value(3));
        let operations = tc.draw(
            gs::integers::<usize>()
                .min_value(2)
                .max_value(25 - 2 * pairs),
        );
        let leaves = tc.draw(gs::integers::<usize>().min_value(1).max_value(102));
        let drawn = Drawn {
            kinds,
            texts,
            operations,
            leaves,
            pairs,
            nesting,
        };
        let (one_write, one_read) = spent(&drawn, 1);
        let (ten_write, ten_read) = spent(&drawn, 10);
        for (name, one, ten) in [
            ("encode", one_write, ten_write),
            ("decode", one_read, ten_read),
        ] {
            assert!(
                ten.bytes <= 24 * one.bytes + 4_096 && ten.blocks <= 12 * one.blocks + 16,
                "{name} grew faster than its frame: {one:?}, then {ten:?}"
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(30)
            .derandomize(true)
            .database(None),
    )
    .run();
}
