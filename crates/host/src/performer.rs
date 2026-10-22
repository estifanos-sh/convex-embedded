use std::ops::Range;

use binding::{CoreAnswer, CoreEffect, Failure, Reader, Reply, Unread};

/// What performs a platform's IO and delivers its application's effects. The loop calls it on its
/// own thread, in order, with each turn's effects but the two it answers itself: `taken`, which
/// releases that socket's waiting reader, and the settlement of its own close. A performer starts
/// its IO and returns; each completion reaches the core through [`crate::Host::give`].
pub trait Performer: Send {
    fn perform(&mut self, turn: Turn);

    /// The loop failed: nothing it holds answers again, every later call answering `failure`.
    fn failed(&mut self, failure: &Failure);
}

/// One turn's effects: the core's reply, its step's header and then each effect's encoding. Only
/// the effects the loop answers itself and those a platform performs are decoded, each beside the
/// bytes it occupies in that reply; every other effect stays bytes, passed to the application as
/// they lie. An effect the loop answered itself is `None`, and no reply keeps it.
pub struct Turn {
    pub(crate) reply: Vec<u8>,
    pub(crate) busy: bool,
    pub(crate) at: Option<f64>,
    pub(crate) passed: bool,
    pub(crate) effects: Vec<(Option<CoreEffect>, Range<usize>)>,
}

impl Turn {
    /// Reads a reply of `Core::run`. The loop's own close is the settlement of call 0.
    ///
    /// # Errors
    ///
    /// The core's failure, or the refusal of a reply that is not a turn's.
    pub fn read(reply: Vec<u8>) -> Result<Self, Failure> {
        let mut turn = Self {
            reply: Vec::new(),
            busy: false,
            at: None,
            passed: false,
            effects: Vec::new(),
        };
        Reply::decode(&reply, &mut |input| {
            turn.busy = input.bool()?;
            turn.at = if input.bool()? {
                Some(input.f64()?)
            } else {
                None
            };
            while !input.rest().is_empty() {
                let start = reply.len() - input.rest().len();
                turn.effect(input, start, reply.len())?;
            }
            Ok(())
        })?;
        turn.reply = reply;
        Ok(turn)
    }

    fn effect(
        &mut self,
        input: &mut Reader<'_>,
        start: usize,
        len: usize,
    ) -> Result<(), binding::Refusal> {
        let at = input.clone();
        let effect = match CoreEffect::peek(input)? {
            Ok(effect) => effect,
            Err(Unread::Settle { call: 0 }) => {
                *input = at;
                CoreEffect::decode(input)?
            }
            Err(Unread::Settle { .. }) => {
                CoreAnswer::skip(input)?;
                self.passed = true;
                return Ok(());
            }
            Err(Unread::Passed) => {
                self.passed = true;
                return Ok(());
            }
        };
        self.effects
            .push((Some(effect), start..len - input.rest().len()));
        Ok(())
    }

    /// The reply with only the effects `keep` admits, in order behind the turn's header, the
    /// others cut out where they lie; `None` when it admits none.
    #[must_use]
    pub fn reply(self, keep: &mut dyn FnMut(&CoreEffect) -> bool) -> Option<Vec<u8>> {
        let Self {
            mut reply,
            effects,
            passed,
            ..
        } = self;
        let mut kept = 0;
        let mut from = 0;
        let mut any = passed;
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
