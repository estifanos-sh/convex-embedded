//! `bench-store twin walked`: what a held text's chars cost to find. A text of `n` chars seeded
//! as one keyed run, with a client's ack pinning its landings, takes two things in turn:
//!
//! - `replace`: another writer's record deleting every char and inserting `n` new ones after
//!   them, landed and flushed, as the deployment's answer to a whole `notes:set` lands;
//! - `keystroke`: twenty chars typed one at a time in the middle of the text, each flushed, as a
//!   device's `notes:edit` commits them;
//! - `pasted` and `landed`: twenty chars typed at spread places inside `n` three-byte chars, the
//!   device's own paste not yet sent or another writer's whole insert landed, from 4,096 chars,
//!   three chunks' bytes, so the piece a keystroke splits is a chunk's at both sizes
//!   (`growth.ts`, `AXES`).
//!
//! Counted a char replaced, and a keystroke: the chars walked to find a byte offset in a piece's
//! text (`storage::held::WALKED`) and the key comparisons the view's searches made
//! (`storage::held::LOOKED`), judged by the growth rule as `n` grows tenfold, from 1 KiB to 10 KiB
//! (docs/spec/principles.yaml, Cost).

use std::rc::Rc;
use std::sync::atomic::Ordering;

use sequence::chunk::key::{Author, Key, Who};
use sequence::chunk::mint::mint;
use sequence::chunk::op::Op;
use sequence::chunk::text::Span;
use storage::held::Chars;

const SIZES: [u64; 2] = [1_024, 10_240];
const SPREAD: [u64; 2] = [32_768, 327_680];
const WIDE: &str = "\u{6c49}";
const TYPED: u64 = 20;
const TIE: u64 = 0x7a1c_ed00_0000_0009;

#[expect(
    clippy::needless_pass_by_value,
    reason = "a harness: every store error becomes its report"
)]
fn failed(error: impl ToString) -> String {
    error.to_string()
}

fn counted() -> [u64; 2] {
    [&storage::held::WALKED, &storage::held::LOOKED].map(|counter| counter.load(Ordering::Relaxed))
}

fn seeded(n: u64) -> Result<Chars, String> {
    let len = usize::try_from(n).map_err(failed)?;
    let mut chars = Chars::seed(&"a".repeat(len)).map_err(failed)?;
    chars.ack(7, 0).map_err(failed)?;
    chars.flush().map_err(failed)?;
    Ok(chars)
}

/// The chars walked and keys compared a char of a whole replace of `n` chars.
fn replace(n: u64) -> Result<[u64; 2], String> {
    let mut chars = seeded(n)?;
    let len = usize::try_from(n).map_err(failed)?;
    let ops = replaced(&chars, len, "b")?;
    let before = counted();
    let router = chars.view.router.clone();
    chars
        .apply(&[(9, None, &ops)], Vec::new(), router, None)
        .map_err(failed)?;
    chars.flush().map_err(failed)?;
    let after = counted();
    let counts = [0, 1].map(|at| after[at] - before[at]);
    if chars.render() != "b".repeat(len) {
        return Err(format!("a replace of {n} chars rendered other chars"));
    }
    Ok(counts.map(|count| count.div_ceil(n)))
}

/// Another writer's record deleting every char of `chars` and inserting `len` of `fill` after
/// them.
fn replaced(chars: &Chars, len: usize, fill: &str) -> Result<[Op; 2], String> {
    let mut spans: Vec<Span> = Vec::new();
    for piece in chars.view.pieces() {
        let (run, off) = chars.view.key(piece).ok_or("an unkeyed seed")?;
        let more = usize::try_from(piece.len).map_err(failed)?;
        match spans.last_mut() {
            Some(span)
                if span.run == *run
                    && i64::try_from(span.len).is_ok_and(|len| span.off + len == off) =>
            {
                span.len += more;
            }
            _ => spans.push(Span {
                run: Rc::clone(run),
                off,
                len: more,
            }),
        }
    }
    let last = spans.last().ok_or("an empty seed")?;
    let (run, end) = (
        Rc::clone(&last.run),
        last.off + i64::try_from(last.len).map_err(failed)? - 1,
    );
    let mut counter = 0;
    let minted = mint(
        Some(&Key::char(&run, end)),
        None,
        len,
        (Author::device(Who::OWN), TIE),
        &mut counter,
        &chars.view.router,
    )
    .map_err(failed)?;
    Ok([
        Op::Delete { spans },
        Op::Insert {
            spans: vec![Span {
                run: minted.run,
                off: minted.off,
                len,
            }],
            text: fill.repeat(len),
        },
    ])
}

/// The chars walked and keys compared a char where the deployment folded the device's own whole
/// replace of `n` chars and its answer left every char of it the device's own
/// ([`Chars::unhead_folded`]), as a hosted watch's answer of the row does.
fn own(n: u64) -> Result<[u64; 2], String> {
    let mut chars = seeded(n)?;
    let len = usize::try_from(n).map_err(failed)?;
    let landed = written(&mut chars, n, "c")?;
    let records: Vec<(u32, Option<i64>, &[Op])> = landed
        .iter()
        .map(|(counter, ops)| (3, Some(*counter), ops.as_slice()))
        .collect();
    let router = chars.view.router.clone();
    chars
        .apply(&records, Vec::new(), router, Some(3))
        .map_err(failed)?;
    chars.flush().map_err(failed)?;
    chars.delete(0, n).map_err(failed)?;
    chars.insert(0, &"b".repeat(len)).map_err(failed)?;
    let mut sent = Vec::new();
    while !chars.mint(64, None).map_err(failed)?.minted.is_empty() {
        let count = chars.size(storage::held::ROW_BOUND).map_err(failed)?;
        sent.extend(chars.send(count).into_iter().map(|(counter, _)| counter));
    }
    chars.flush().map_err(failed)?;
    let before = counted();
    chars.unhead_folded(&sent).map_err(failed)?;
    chars.flush().map_err(failed)?;
    let after = counted();
    Ok([0, 1].map(|at| (after[at] - before[at]).div_ceil(n)))
}

/// The device's own replace of its `n` chars by `fill`, minted and sent: its records.
fn written(chars: &mut Chars, n: u64, fill: &str) -> Result<Vec<(i64, Vec<Op>)>, String> {
    let len = usize::try_from(n).map_err(failed)?;
    chars.delete(0, n).map_err(failed)?;
    chars.insert(0, &fill.repeat(len)).map_err(failed)?;
    let mut sent = Vec::new();
    while !chars.mint(64, None).map_err(failed)?.minted.is_empty() {
        let count = chars.size(storage::held::ROW_BOUND).map_err(failed)?;
        sent.extend(chars.send(count));
    }
    chars.flush().map_err(failed)?;
    Ok(sent)
}

/// The chars walked and keys compared a keystroke typed in the middle of `n` chars.
fn keystroke(n: u64) -> Result<[u64; 2], String> {
    let mut chars = seeded(n)?;
    let before = counted();
    for k in 0..TYPED {
        chars.insert(n / 2 + k, "z").map_err(failed)?;
        chars.flush().map_err(failed)?;
    }
    let after = counted();
    let counts = [0, 1].map(|at| after[at] - before[at]);
    Ok(counts.map(|count| count.div_ceil(TYPED)))
}

/// The chars walked and keys compared a keystroke typed at spread places inside the device's own
/// paste of `n` chars, not yet sent.
fn pasted(n: u64) -> Result<[u64; 2], String> {
    let mut chars = seeded(2)?;
    let len = usize::try_from(n).map_err(failed)?;
    chars.insert(1, &WIDE.repeat(len)).map_err(failed)?;
    chars.flush().map_err(failed)?;
    spread(&mut chars, 1, n)
}

/// The chars walked and keys compared a keystroke typed at spread places inside another writer's
/// whole insert of `n` chars, landed.
fn landed(n: u64) -> Result<[u64; 2], String> {
    let mut chars = seeded(2)?;
    let len = usize::try_from(n).map_err(failed)?;
    let ops = replaced(&chars, len, WIDE)?;
    let router = chars.view.router.clone();
    chars
        .apply(&[(9, None, &ops)], Vec::new(), router, None)
        .map_err(failed)?;
    chars.flush().map_err(failed)?;
    spread(&mut chars, 0, n)
}

/// Twenty keystrokes at spread places among the `n` chars from `from`, each flushed.
fn spread(chars: &mut Chars, from: u64, n: u64) -> Result<[u64; 2], String> {
    let before = counted();
    for k in 0..TYPED {
        chars.insert(from + (k * 7_919) % n, "z").map_err(failed)?;
        chars.flush().map_err(failed)?;
    }
    let after = counted();
    Ok([0, 1].map(|at| (after[at] - before[at]).div_ceil(TYPED)))
}

/// Answers whether every count a unit stayed within twice as `n` grew tenfold.
pub(super) fn walked_rows() -> bool {
    let mut held = true;
    for (row, of, [small, big]) in [
        (
            "replace",
            replace as fn(u64) -> Result<[u64; 2], String>,
            SIZES,
        ),
        ("own", own, SIZES),
        ("keystroke", keystroke, SIZES),
        ("pasted", pasted, SPREAD),
        ("landed", landed, SPREAD),
    ] {
        let (at_small, at_big) = match of(small).and_then(|a| Ok((a, of(big)?))) {
            Ok(counts) => counts,
            Err(failure) => {
                println!("walked {row}: RED {failure}");
                return false;
            }
        };
        for (at, unit) in ["chars walked", "keys compared"].iter().enumerate() {
            let (a, b) = (at_small[at], at_big[at]);
            let red = b > 2 * a.max(1);
            held &= !red;
            println!(
                "walked {row}: {}{small} -> {big} chars: {a} -> {b} {unit} a {}",
                if red { "RED " } else { "" },
                if matches!(row, "replace" | "own") {
                    "char"
                } else {
                    "keystroke"
                },
            );
        }
    }
    held
}
