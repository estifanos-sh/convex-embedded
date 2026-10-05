//! Encoding and decoding a value cost its size, counted by the thread's `testkit::Heap`. Encoding
//! grows one buffer by doubling, so it allocates at most four bytes per encoded byte; decoding an
//! array allocates in proportion to its items.

use hegel::{generators as gs, Hegel, TestCase};
use testkit::{Dimension, Scaling, Shape, Work};
use value::Value;

use crate::HEAP;

fn spent(items: &[Value], shape: &Shape) -> Work {
    let value = Value::Array(
        items
            .iter()
            .cycle()
            .take(shape.count("copies"))
            .cloned()
            .collect(),
    );
    let (encoded, bytes) = HEAP.measure(|| value.encode());
    let (decoded, read) = HEAP.measure(|| Value::decode(&bytes).expect("its own encoding"));
    assert_eq!(read.encode(), bytes);
    let len = u64::try_from(bytes.len()).expect("length");
    assert!(
        encoded.allocated <= 4 * len + 64 && encoded.blocks <= 2 * u64::from(len.ilog2()) + 4,
        "encoding {len} bytes allocated {encoded:?}"
    );
    Work::new()
        .with("decode bytes", decoded.allocated)
        .with("decode blocks", decoded.blocks)
}

#[test]
fn encoding_and_decoding_cost_the_value_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::linear("copies", 16, 256)])
        .slack("decode bytes", 4_096)
        .slack("decode blocks", 16);
    Hegel::new(|tc: TestCase| {
        let items: Vec<Value> = (0..tc.draw(gs::integers::<usize>().min_value(1).max_value(4)))
            .map(|_| Value::draw(&tc, 3))
            .collect();
        scaling.check(&tc, &mut |shape| spent(&items, shape));
    })
    .settings(testkit::settings(50))
    .run();
}
