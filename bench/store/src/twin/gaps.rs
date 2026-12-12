//! `bench-store twin gaps`: one retained gap a client's ack pins while `n` concurrent deletions of
//! its char arrive, each pushing a removal onto it (`Chars::unhead`). Counted a deletion: the
//! removals the dead index read (`storage::GAPS`), judged by the growth rule, red when a deletion's
//! reads grow more than twofold as `n` grows tenfold (docs/spec/principles.yaml, Cost).

use std::rc::Rc;
use std::sync::atomic::Ordering;

use sequence::chunk::key::El;
use sequence::chunk::op::Op;
use sequence::chunk::text::Span;
use storage::held::Chars;

const SIZES: [u64; 2] = [1_000, 10_000];

fn deletions(n: u64) -> Result<u64, String> {
    let mut chars = Chars::seed("x").map_err(|error| error.to_string())?;
    chars.ack(7, 0).map_err(|error| error.to_string())?;
    let ops = [Op::Delete {
        spans: vec![Span {
            run: Rc::from([El::inc(1)].as_slice()),
            off: 0,
            len: 1,
        }],
    }];
    let before = storage::GAPS.load(Ordering::Relaxed);
    for _ in 0..n {
        let router = chars.view.router.clone();
        chars
            .apply(&[(9, None, &ops)], Vec::new(), router, None)
            .map_err(|error| error.to_string())?;
    }
    let read = storage::GAPS.load(Ordering::Relaxed) - before;
    if chars.render() != "" || chars.dead.len() != 1 {
        return Err(format!("{n} deletions left {:?}", chars.render()));
    }
    chars
        .ack(7, chars.sequence)
        .map_err(|error| error.to_string())?;
    if !chars.dead.is_empty() {
        return Err("the ack past every deletion left its gap".to_owned());
    }
    Ok(read)
}

/// Answers whether a deletion's reads stayed within twice as `n` grew tenfold.
pub(super) fn gaps() -> bool {
    let [small, big] = SIZES;
    let (read_small, read_big) = match deletions(small).and_then(|a| Ok((a, deletions(big)?))) {
        Ok(read) => read,
        Err(failure) => {
            println!("gaps: RED {failure}");
            return false;
        }
    };
    let red = read_big * small > 2 * read_small * big && read_big / big >= 2;
    println!(
        "gaps: {}one gap, {small} -> {big} deletions: {} -> {} removals read a deletion",
        if red { "RED " } else { "" },
        read_small / small,
        read_big / big,
    );
    !red
}
