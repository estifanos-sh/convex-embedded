//! Wave 3's cost gates on the v2 engine (architecture v2 §11):
//!
//! - `marks` (G18): marks over rich texts of 1k and 100k characters already holding a stretch
//!   every hundred; the mark view pages written and digested a mark, at most those at 1k plus
//!   2·Δh at 100k, and the order's descents a mark, which no whole-text scan would keep flat.

use sequence::v2::{Hashes, Interval, MarkOp, Memory, OpForm, Tag, Text, TextOp};
use sequence::{Id, Writer};
use value::Value;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound.max(1)
    }
}

fn id(clock: u64) -> Id {
    Id {
        writer: Writer::replica("costs typist"),
        clock,
    }
}

fn mark(
    text: &mut Text,
    from: u64,
    to: u64,
    key: &str,
    value: Option<Value>,
) -> Result<(), String> {
    let at = |rank: u64| -> Result<Id, String> {
        Ok(text
            .order
            .seek_visible(rank)
            .map_err(|error| error.to_string())?
            .ok_or("a rank past the text")?
            .id())
    };
    let op = OpForm::Mark(MarkOp {
        interval: Interval {
            first: at(from)?,
            last: at(to - 1)?,
        },
        key: key.to_owned(),
        value,
    });
    text.apply(&op, Tag::new(1, 0), None)
        .map_err(|error| error.to_string())
}

/// G18 at one size: (mean and max pages written a mark, mean pages digested, mean descents, the
/// mark view's height).
fn marks_at(size: u64, marks: u64) -> Result<(f64, u64, f64, f64, u8), String> {
    let mut text = Text::rich(0);
    let body: String = (0..size)
        .map(|at| char::from(b'a' + u8::try_from(at % 26).unwrap_or(0)))
        .collect();
    text.apply(
        &OpForm::Text(TextOp::Insert {
            left: None,
            first: id(0),
            text: body,
        }),
        Tag::new(1, 0),
        None,
    )
    .map_err(|error| error.to_string())?;
    let mut at = 0;
    while at + 20 < size {
        mark(&mut text, at, at + 20, "bold", Some(Value::Boolean(true)))?;
        at += 100;
    }
    let mut memory = Memory::new();
    let mut version = 1;
    memory.stamp(version);
    text.persist(&mut memory, &mut Hashes::default())
        .map_err(|error| error.to_string())?;
    let mut random = Random(0x5eed ^ size);
    let (mut written, mut most, mut digested, mut steps) = (0u64, 0u64, 0u64, 0u64);
    for _ in 0..marks {
        let len = 1 + random.below(30);
        let from = random.below(size - len);
        let key = if random.below(2) == 0 {
            "bold"
        } else {
            "italic"
        };
        let value = match random.below(3) {
            0 => None,
            1 => Some(Value::Boolean(true)),
            _ => Some(Value::String("x".to_owned())),
        };
        let before = text.order.reads();
        mark(&mut text, from, from + len, key, value)?;
        steps += text.order.reads() - before;
        version += 1;
        memory.stamp(version);
        let (_, writes) = memory.counts();
        let mut hashes = Hashes::default();
        text.persist(&mut memory, &mut hashes)
            .map_err(|error| error.to_string())?;
        let pages = memory.counts().1 - writes;
        written += pages;
        most = most.max(pages);
        digested += hashes.pages;
    }
    let height = text.rich.as_ref().map_or(0, |rich| rich.view.height());
    let count = marks.max(1) as f64;
    Ok((
        written as f64 / count,
        most,
        digested as f64 / count,
        steps as f64 / count,
        height,
    ))
}

pub(crate) fn marks(count: u64) -> Result<Vec<String>, String> {
    let small = marks_at(1_000, count)?;
    let large = marks_at(100_000, count)?;
    let dh = f64::from(large.4.saturating_sub(small.4));
    let mut out = Vec::new();
    for (size, held) in [(1_000, small), (100_000, large)] {
        out.push(format!(
            "g18 chars={size} pages-written-a-mark mean={:.2} max={} pages-digested-a-mark mean={:.2} order-descents-a-mark mean={:.1} mark-view-height={}",
            held.0, held.1, held.2, held.3, held.4
        ));
    }
    out.push(format!(
        "g18 pages at 100k ({:.2}) <= pages at 1k ({:.2}) + 2*dh ({dh}): {}; whole-text scans 0 (descents a mark {:.1} -> {:.1})",
        large.0,
        small.0,
        large.0 <= small.0 + 2.0 * dh,
        small.3,
        large.3
    ));
    Ok(out)
}
