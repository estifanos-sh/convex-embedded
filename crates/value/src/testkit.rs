//! Drawn values, for the codec's laws and the cross-language parity.

use std::collections::BTreeMap;

use hegel::generators as gs;

use crate::{Shape, Value};

/// How many values and rows this process has materialized so far.
#[must_use]
pub fn materialized() -> u64 {
    crate::value::MATERIALIZED.load(std::sync::atomic::Ordering::Relaxed)
}

impl Value {
    /// A drawn value nesting at most `depth` levels, every kind reachable at each level.
    #[must_use]
    pub fn draw(tc: &hegel::TestCase, depth: usize) -> Self {
        let kinds = if depth == 0 { 7 } else { 9 };
        match tc.draw(gs::integers::<u64>().max_value(kinds - 1)) {
            0 => Self::Null,
            1 => Self::Int64(tc.draw(gs::integers::<i64>())),
            2 => Self::Float64(tc.draw(gs::floats::<f64>())),
            3 => Self::Boolean(tc.draw(gs::booleans())),
            4 => Self::String(tc.draw(gs::text().max_size(12))),
            5 => Self::Bytes(tc.draw(gs::binary().max_size(12))),
            6 => Self::CommitTs,
            7 => {
                let count = tc.draw(gs::integers::<usize>().max_value(3));
                Self::Array((0..count).map(|_| Self::draw(tc, depth - 1)).collect())
            }
            _ => {
                let count = tc.draw(gs::integers::<usize>().max_value(3));
                Self::Object(
                    (0..count)
                        .map(|_| (tc.draw(gs::text().max_size(8)), Self::draw(tc, depth - 1)))
                        .collect::<BTreeMap<_, _>>(),
                )
            }
        }
    }
}

impl Shape {
    /// A drawn shape of short names, which a drawn object's names often hit.
    #[must_use]
    pub fn draw(tc: &hegel::TestCase) -> Self {
        let count = tc.draw(gs::integers::<usize>().max_value(10));
        Self::new((0..count).map(|_| tc.draw(gs::text().max_size(2))))
    }

    /// A drawn row: fields the shape holds and fields it lacks.
    #[must_use]
    pub fn row(&self, tc: &hegel::TestCase) -> BTreeMap<String, Value> {
        let mut fields = BTreeMap::new();
        for name in self.names() {
            if tc.draw(gs::booleans()) {
                fields.insert(name.clone(), Value::draw(tc, 2));
            }
        }
        for _ in 0..tc.draw(gs::integers::<usize>().max_value(3)) {
            fields.insert(tc.draw(gs::text().max_size(2)), Value::draw(tc, 2));
        }
        fields
    }
}
