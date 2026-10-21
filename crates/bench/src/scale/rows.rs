//! `rows`: what the mobile library's walk of a page's rows allocates (sans-IO §3.3), counted at
//! `n` and `10n` rows of three fields. A walk reads each row in place and hands the host its
//! fields, so its allocations belong to the page and not to its rows.

use std::process::ExitCode;

use convex_embedded_mobile::rows::{Mark, Rows, Sink};
use value::Tag;

use crate::HEAP;

struct Quiet;

impl Sink for Quiet {
    fn row(&mut self) {}
    fn field(&mut self, _: usize) {}
    fn key(&mut self, _: &str) {}
    fn null(&mut self) {}
    fn boolean(&mut self, _: bool) {}
    fn number(&mut self, _: f64) {}
    fn bigint(&mut self, _: i64) {}
    fn string(&mut self, _: &str) {}
    fn bytes(&mut self, _: &[u8]) {}
    fn commit_ts(&mut self) {}
    fn array(&mut self, _: usize) {}
    fn object(&mut self, _: usize) {}
    fn close(&mut self, _: Mark) {}
    fn end(&mut self, _: Mark) {}
}

const SHAPE: &str = "a\0b\0c";

/// A page of `n` rows, each an id, a creation time and the shape's three fields: a string, a
/// float and an integer.
fn page(n: usize) -> Vec<u8> {
    let mut rows = Vec::new();
    for _ in 0..n {
        rows.extend([1, 1]);
        rows.extend(0.0f64.to_le_bytes());
        let mut part = vec![0b111, Tag::STRING, 1, 1, Tag::FLOAT64];
        part.extend(1.5f64.to_le_bytes());
        part.extend([Tag::INT64, 2, 0]);
        rows.extend(u32::try_from(part.len()).unwrap_or(u32::MAX).to_le_bytes());
        rows.extend(part);
    }
    let text = "is".repeat(n);
    let mut bytes = u32::try_from(text.len())
        .unwrap_or(u32::MAX)
        .to_le_bytes()
        .to_vec();
    bytes.extend(text.as_bytes());
    bytes.extend(rows);
    bytes
}

fn cost(n: usize) -> Result<i64, String> {
    let bytes = page(n);
    let (usage, walked) = HEAP.measure(|| Rows::walk(SHAPE, &bytes, &mut Quiet));
    walked.map_err(|refusal| refusal.to_string())?;
    Ok(i64::try_from(usage.blocks).unwrap_or(i64::MAX))
}

pub(crate) fn run() -> ExitCode {
    let n = 1_000;
    let (blocks, blocks_m) = match (cost(n), cost(10 * n)) {
        (Ok(small), Ok(large)) => (small, large),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("rows: {error}");
            return ExitCode::FAILURE;
        }
    };
    let held = super::flat(
        "L2",
        "rows: allocations",
        "blocks",
        n as u64,
        blocks.unsigned_abs(),
        blocks_m.unsigned_abs(),
    );
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
