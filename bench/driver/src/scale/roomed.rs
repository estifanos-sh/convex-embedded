//! The room records a held field holds (docs/spec/sync/peers.yaml, Ranked, Indexed): `n` and `10n`
//! records placed by four writers, one told decided, then transitions naming the field. Counted:
//! the room records the held state visits across the transitions, which is the records leaving
//! (one), however many it holds; the nanoseconds a transition takes are printed beside it,
//! reported, never gated.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Instant;

use remote::held::{Fields, Held, Transition};
use sequence::{Kind, Writer};
use storage::held::{Dot, Field, ROOMED};
use storage::{LeftHeld, PlacedHeld};

const NAME: &str = "roomed";
const TURNS: u64 = 100;

/// The room records visited and the nanoseconds of `TURNS` transitions over `n` records.
fn turns(n: u32) -> Result<(u64, u128), String> {
    let fault = |error: remote::RemoteError| error.to_string();
    let mut fields = Fields::new();
    let field = Field::seed(&Kind::Text, None, "").map_err(|error| error.to_string())?;
    fields.insert(NAME.to_owned(), field);
    let mut held = Held::new(Writer::replica("roomed device"));
    held.hold(NAME);
    let writers: Vec<Writer> = (0..4)
        .map(|at| Writer::replica(&format!("roomed writer {at}")))
        .collect();
    held.placed(
        (0..n)
            .map(|at| PlacedHeld {
                field: NAME.to_owned(),
                author: ROOMED,
                dot: Dot::member(at % 4, i64::from(at)),
                writer: writers[usize::try_from(at % 4).unwrap_or_default()],
                record: u64::from(at),
                frame: u64::from(at) + 1,
            })
            .collect(),
    );
    held.left(
        vec![LeftHeld {
            field: NAME.to_owned(),
            dot: Dot::member(0, 0),
            landed: true,
        }],
        1,
    );
    let before = remote::ROOMED_VISITED.load(Ordering::Relaxed);
    let started = Instant::now();
    for ts in 2..TURNS + 2 {
        let transition = Transition {
            ts,
            refused: if ts == TURNS + 1 {
                vec![NAME.to_owned()]
            } else {
                Vec::new()
            },
            current: vec![NAME.to_owned()],
            ..Transition::default()
        };
        held.transition(&mut fields, transition).map_err(fault)?;
        if held.placing(NAME) != (ts <= TURNS) {
            return Err(format!("turn {ts}: the told record waits as it should not"));
        }
        if held.wants(NAME).status.len() != 4 {
            return Err(format!("turn {ts}: the four writers' statuses go unasked"));
        }
    }
    let elapsed = started.elapsed().as_nanos() / u128::from(TURNS);
    Ok((
        remote::ROOMED_VISITED.load(Ordering::Relaxed) - before,
        elapsed,
    ))
}

/// The gate: room records visited per `TURNS` transitions at `n` and `10n` records held.
pub fn run(_: &Path) -> Result<bool, String> {
    let n = 1_000;
    let ((small, small_ns), (large, large_ns)) = (turns(n)?, turns(10 * n)?);
    println!(
        "held rooms: {TURNS} transitions over {n} records: {small_ns} ns a transition; over {} records: {large_ns} ns a transition (reported, not gated)",
        10 * n
    );
    Ok(super::one(
        "L6",
        "held rooms: a field's transitions",
        "room records visited",
        u64::from(n),
        small,
        large,
    ))
}
