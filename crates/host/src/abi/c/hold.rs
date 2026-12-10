use std::ffi::c_void;

use crate::hold::{Holds, Release};

pub type CemHand = extern "C" fn(*mut c_void);

pub type CemReleased = extern "C" fn(*mut c_void, bool);

struct Hand {
    context: *mut c_void,
    handed: CemHand,
    released: CemReleased,
}

// SAFETY: `cem_hold_land`'s contract requires both functions to accept each context on any thread.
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

#[unsafe(no_mangle)]
pub extern "C" fn cem_hold_unmake(hold: u64) -> bool {
    HOLDS.unmake(hold)
}

/// # Safety
///
/// When `count` is non-zero, `subscribers` and `contexts` must each point to `count` initialized
/// values for this synchronous call. `hand` and `released` must accept each context on any
/// thread, `released` once.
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
        // SAFETY: the caller's contract above.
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
