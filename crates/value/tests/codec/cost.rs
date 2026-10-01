//! Encoding and decoding a value cost its size, counted by the thread's `testkit::Heap`. Encoding
//! grows one buffer by doubling, so it allocates at most four bytes per encoded byte; decoding an
//! array of ten times the drawn items allocates within ten times the bytes and blocks.

use hegel::{generators as gs, Hegel, TestCase};
use value::Value;

use crate::HEAP;

#[derive(Debug, Clone, Copy)]
struct Spent {
    bytes: u64,
    blocks: u64,
}

fn spent(items: &[Value], copies: usize) -> (usize, Spent, Spent) {
    let value = Value::Array(items.iter().cycle().take(copies).cloned().collect());
    let (encoded, bytes) = HEAP.measure(|| value.encode());
    let (decoded, read) = HEAP.measure(|| Value::decode(&bytes).expect("its own encoding"));
    assert_eq!(read.encode(), bytes);
    (
        bytes.len(),
        Spent {
            bytes: encoded.allocated,
            blocks: encoded.blocks,
        },
        Spent {
            bytes: decoded.allocated,
            blocks: decoded.blocks,
        },
    )
}

#[test]
fn encoding_and_decoding_cost_the_value_at_1x_and_10x_its_items() {
    Hegel::new(|tc: TestCase| {
        let items: Vec<Value> = (0..tc.draw(gs::integers::<usize>().min_value(1).max_value(4)))
            .map(|_| Value::draw(&tc, 3))
            .collect();
        let copies = tc.draw(gs::integers::<usize>().min_value(16).max_value(256));
        let (one_len, one_write, one) = spent(&items, copies);
        let (ten_len, ten_write, ten) = spent(&items, copies * 10);
        for (len, write) in [(one_len, one_write), (ten_len, ten_write)] {
            let len = u64::try_from(len).expect("length");
            assert!(
                write.bytes <= 4 * len + 64 && write.blocks <= 2 * u64::from(len.ilog2()) + 4,
                "encoding {len} bytes allocated {write:?}"
            );
        }
        assert!(
            ten.bytes <= 12 * one.bytes + 4_096 && ten.blocks <= 12 * one.blocks + 16,
            "decode grew faster than its value: {one:?}, then {ten:?}"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(50)
            .derandomize(true)
            .database(None),
    )
    .run();
}
