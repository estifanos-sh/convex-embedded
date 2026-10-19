use std::ops::Range;

use binding::{CoreEffect, Failure};

/// What performs a platform's IO and delivers its application's effects. The loop calls it on its
/// own thread, in order, with each turn's effects but the two it answers itself: `taken`, which
/// releases that socket's waiting reader, and the settlement of its own close. A performer starts
/// its IO and returns; each completion reaches the core through [`crate::Host::give`].
pub trait Performer: Send {
    fn perform(&mut self, turn: Turn);

    /// The loop failed: nothing it holds answers again, every later call answering `failure`.
    fn failed(&mut self, failure: &Failure);
}

/// One turn's effects: the core's reply, its step's header and then each effect's encoding, and
/// each effect decoded beside the bytes it occupies in that reply. An effect the loop answered
/// itself is `None`, and no reply keeps it.
pub struct Turn {
    pub(crate) reply: Vec<u8>,
    pub(crate) effects: Vec<(Option<CoreEffect>, Range<usize>)>,
}

impl Turn {
    pub fn effects(&self) -> impl Iterator<Item = &CoreEffect> {
        self.effects
            .iter()
            .filter_map(|(effect, _)| effect.as_ref())
    }

    /// The reply with only the effects `keep` admits, in order behind the turn's header, the
    /// others cut out where they lie; `None` when it admits none.
    #[must_use]
    pub fn reply(self, keep: &mut dyn FnMut(&CoreEffect) -> bool) -> Option<Vec<u8>> {
        let Self { mut reply, effects } = self;
        let mut kept = 0;
        let mut from = 0;
        let mut any = false;
        for (effect, span) in &effects {
            if effect.as_ref().is_some_and(&mut *keep) {
                any = true;
                continue;
            }
            if kept != from {
                reply.copy_within(from..span.start, kept);
            }
            kept += span.start - from;
            from = span.end;
        }
        if !any {
            return None;
        }
        let remaining = reply.len() - from;
        if kept != from {
            reply.copy_within(from.., kept);
        }
        reply.truncate(kept + remaining);
        Some(reply)
    }
}
