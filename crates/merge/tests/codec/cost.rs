//! A group frame is written and read in work linear in what it carries: ten times the drawn
//! operations and context leaves allocate within ten times the bytes and blocks, encoding and
//! decoding alike, counted by the thread's `testkit::Heap`. Every update a field admits is read
//! through this decoder first.

use hegel::{generators as gs, Hegel, TestCase};
use merge::{
    checkpoint::ActorClockLeaf, decode_group, encode_group, protocol::CanonicalValue,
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

fn spent(kinds: &[u8], texts: &[String], operations: usize, leaves: usize) -> (Spent, Spent) {
    let header = GroupHeader {
        lineage: [7; 32],
        actor: [0x11; 16],
        counter: 9,
        epoch: 1,
        context_root: [0x22; 32],
        context: (0..leaves)
            .map(|at| {
                let mut actor = [0x40; 16];
                actor[..8].copy_from_slice(&u64::try_from(at).expect("leaf").to_be_bytes());
                ActorClockLeaf {
                    actor,
                    through_counter: 3,
                    terminal_height: 5,
                }
            })
            .collect(),
    };
    let authored: Vec<AuthoredOperation> = (0..operations)
        .map(|at| operation(kinds[at % kinds.len()], &texts[at % texts.len()], at))
        .collect();
    let (written, frame) = HEAP.measure(|| encode_group(&header, &authored).expect("encodes"));
    let (read, group) = HEAP.measure(|| decode_group(&frame).expect("decodes"));
    assert_eq!(group.operations.len(), operations);
    let spent = |usage: testkit::Usage| Spent {
        bytes: usage.allocated,
        blocks: usage.blocks,
    };
    (spent(written), spent(read))
}

#[test]
fn a_frame_encodes_and_decodes_linearly_at_1x_and_10x_its_operations() {
    Hegel::new(|tc: TestCase| {
        let kinds = tc.draw(
            gs::vecs(gs::integers::<u8>().max_value(2))
                .min_size(1)
                .max_size(6),
        );
        let texts = tc.draw(gs::vecs(gs::text().max_size(24)).min_size(1).max_size(6));
        let operations = tc.draw(gs::integers::<usize>().min_value(2).max_value(25));
        let leaves = tc.draw(gs::integers::<usize>().min_value(1).max_value(400));
        let (one_write, one_read) = spent(&kinds, &texts, operations, leaves);
        let (ten_write, ten_read) = spent(&kinds, &texts, operations * 10, leaves * 10);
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
