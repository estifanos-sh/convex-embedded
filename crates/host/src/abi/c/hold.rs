use std::ffi::c_void;

use crate::hold::{Holds, Release};

pub type CemHand = extern "C" fn(*mut c_void);

pub type CemReleased = extern "C" fn(*mut c_void, bool);

struct Hand {
    context: *mut c_void,
    handed: CemHand,
    released: CemReleased,
}

// SAFETY: docs/spec/runtime/host.yaml, Lent
unsafe impl Send for Hand {}

static HOLDS: Holds<Hand> = Holds::new();

/// docs/spec/queries/watches.yaml, Urls
fn released(hands: Vec<(Hand, Release)>) {
    for (hand, release) in &hands {
        if matches!(release, Release::Handed) {
            (hand.handed)(hand.context);
        }
    }
    for (hand, release) in hands {
        (hand.released)(hand.context, !matches!(release, Release::Dropped));
    }
}

fn dropped(hands: Vec<Hand>) {
    for hand in hands {
        (hand.released)(hand.context, false);
    }
}

/// docs/spec/queries/watches.yaml, Taken
#[unsafe(no_mangle)]
pub extern "C" fn cem_hold_open() -> u64 {
    HOLDS.open()
}

#[unsafe(no_mangle)]
pub extern "C" fn cem_hold_close(hold: u64) {
    dropped(HOLDS.close(hold));
}

#[unsafe(no_mangle)]
pub extern "C" fn cem_hold_make(hold: u64, landed: &mut i64) -> bool {
    HOLDS.make(hold).inspect(|at| *landed = *at).is_some()
}

/// docs/spec/runtime/kernel.yaml, Acked
#[unsafe(no_mangle)]
pub extern "C" fn cem_hold_applied(hold: u64, landed: &mut i64) -> bool {
    HOLDS.applied(hold).inspect(|at| *landed = *at).is_some()
}

/// docs/spec/mutations/optimistic.yaml, Plain
#[unsafe(no_mangle)]
pub extern "C" fn cem_hold_held(hold: u64, releases: &mut u64) -> bool {
    let (counted, holding) = HOLDS.held(hold);
    *releases = counted;
    holding
}

#[unsafe(no_mangle)]
pub extern "C" fn cem_hold_unmake(hold: u64) -> bool {
    HOLDS.unmake(hold)
}

/// # Safety
/// docs/spec/runtime/host.yaml, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_hold_land(
    hold: u64,
    stood: bool,
    landed: i64,
    took: u32,
    subscribers: *const u64,
    contexts: *const *mut c_void,
    count: usize,
    hand: CemHand,
    released: CemReleased,
) {
    let hands = if count == 0 {
        Vec::new()
    } else {
        // SAFETY: docs/spec/runtime/host.yaml, Lent
        let (subscribers, contexts) = unsafe {
            (
                std::slice::from_raw_parts(subscribers, count),
                std::slice::from_raw_parts(contexts, count),
            )
        };
        subscribers
            .iter()
            .zip(contexts)
            .map(|(subscriber, context)| {
                (
                    *subscriber,
                    Hand {
                        context: *context,
                        handed: hand,
                        released,
                    },
                )
            })
            .collect()
    };
    self::released(HOLDS.land(hold, stood.then_some(landed), took, hands));
}

#[unsafe(no_mangle)]
pub extern "C" fn cem_hold_release(hold: u64) {
    released(HOLDS.release(hold));
}

#[unsafe(no_mangle)]
pub extern "C" fn cem_hold_clear(hold: u64) {
    dropped(HOLDS.clear(hold));
}
