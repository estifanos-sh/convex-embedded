use std::ops::Range;

use binding::{CoreAnswer, CoreEffect, Failure, Reader, Reply, Unread};
use zeroize::Zeroize as _;

/// What performs a platform's IO and delivers its application's effects. The loop calls it on its
/// own thread, in order, with each turn's effects but the two it answers itself: `taken`, which
/// releases that socket's waiting reader, and the settlement of its own close. A performer starts
/// its IO and returns; each completion reaches the core through [`crate::Host::give`].
pub trait Performer: Send {
    /// # Errors
    ///
    /// A turn the platform could not be handed, which ends the store
    /// (docs/spec/storage/end.md, Turn).
    fn perform(&mut self, turn: Turn) -> Result<(), Failure>;

    /// The loop failed: nothing it holds answers again, every later call answering `failure`.
    fn failed(&mut self, failure: &Failure);
}

/// One turn's effects as the core encoded them: its reply, its step's header and then each
/// effect's encoding. Only the effects the loop answers itself are decoded, each beside the bytes
/// it occupies; every other effect stays bytes, handed on as they lie, those a platform performs
/// marked by their span.
pub struct Turn {
    reply: Vec<u8>,
    pub(crate) busy: bool,
    pub(crate) at: Option<f64>,
    passed: bool,
    answered: Vec<CoreEffect>,
    cuts: Vec<Range<usize>>,
    platform: Vec<Range<usize>>,
    header: usize,
    /// Whether the reply holds a seed (its `fill`), wiped wherever it lies once read
    /// (docs/spec/sync/keys.yaml, Slot).
    pub(crate) sealed: bool,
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
            answered: Vec::new(),
            cuts: Vec::new(),
            platform: Vec::new(),
            header: 0,
            sealed: false,
        };
        Reply::decode(&reply, &mut |input| {
            turn.busy = input.bool()?;
            turn.at = if input.bool()? {
                Some(input.f64()?)
            } else {
                None
            };
            turn.header = reply.len() - input.rest().len();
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
            Err(Unread::Platform) => {
                self.platform.push(start..len - input.rest().len());
                return Ok(());
            }
            Err(Unread::Passed) => {
                self.passed = true;
                return Ok(());
            }
        };
        self.answered.push(effect);
        self.cuts.push(start..len - input.rest().len());
        Ok(())
    }

    /// The effects the loop answers itself, taken out; their bytes stay cut from what is handed
    /// on.
    pub(crate) fn answered(&mut self) -> Vec<CoreEffect> {
        std::mem::take(&mut self.answered)
    }

    /// Tells the application, after every effect the turn released, that it took `writes` of the
    /// mutation calls given (docs/spec/queries/watches.yaml, Taken).
    pub(crate) fn took(&mut self, writes: u32) {
        self.pass(&CoreEffect::Took { writes });
    }

    /// Hands the platform `effect` after every effect the turn released, one the loop tells
    /// rather than the core.
    pub(crate) fn pass(&mut self, effect: &CoreEffect) {
        self.append(effect);
        self.passed = true;
    }

    /// Hands the platform `effect` after every effect the turn released, among the effects it
    /// performs itself: what the station's DNS-SD leaves to a platform that runs its own
    /// (docs/spec/sync/peers.yaml, Advertised).
    #[cfg(feature = "endpoint")]
    pub(crate) fn perform(&mut self, effect: &CoreEffect) {
        let start = self.reply.len();
        self.append(effect);
        self.platform.push(start..self.reply.len());
    }

    fn append(&mut self, effect: &CoreEffect) {
        let mut out = binding::Writer::new();
        effect.encode(&mut out);
        let passed = out.finish();
        if self.sealed && self.reply.capacity() - self.reply.len() < passed.len() {
            let mut grown = Vec::with_capacity(self.reply.len() + passed.len());
            grown.extend_from_slice(&self.reply);
            self.reply.zeroize();
            self.reply = grown;
        }
        self.reply.extend_from_slice(&passed);
    }

    /// Whether the reply holds a seed, which the performer wipes from every buffer it hands on
    /// once the platform read it.
    #[must_use]
    pub const fn sealed(&self) -> bool {
        self.sealed
    }

    /// Whether anything is left for a platform once the loop answered its own.
    pub(crate) const fn owed(&self) -> bool {
        self.passed || !self.platform.is_empty()
    }

    /// The reply with every effect the loop did not answer, in order behind the turn's header;
    /// `None` when none is left.
    #[must_use]
    pub fn reply(self) -> Option<Vec<u8>> {
        if !self.owed() {
            return None;
        }
        Some(cut(self.reply, &self.cuts))
    }

    #[cfg(feature = "diagnostics")]
    pub(crate) const fn len(&self) -> usize {
        self.reply.len()
    }

    /// The effects a platform performs, as a reply of their own, and the application's reply with
    /// every other effect the loop did not answer; each `None` when it holds none. Each keeps the
    /// turn's order among its own effects.
    #[must_use]
    pub fn split(mut self) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        if self.platform.is_empty() {
            return (None, self.reply());
        }
        let mut platform =
            Vec::with_capacity(self.header + self.platform.iter().map(Range::len).sum::<usize>());
        platform.extend_from_slice(&self.reply[..self.header]);
        for span in &self.platform {
            platform.extend_from_slice(&self.reply[span.clone()]);
        }
        if self.sealed {
            for span in &self.platform {
                self.reply[span.clone()].zeroize();
            }
        }
        if !self.passed {
            return (Some(platform), None);
        }
        let mut cuts = self.cuts;
        cuts.extend(self.platform);
        cuts.sort_unstable_by_key(|span| span.start);
        (Some(platform), Some(cut(self.reply, &cuts)))
    }
}

/// `reply` with each of `spans`, in order and apart, cut out where it lies.
fn cut(mut reply: Vec<u8>, spans: &[Range<usize>]) -> Vec<u8> {
    let mut kept = 0;
    let mut from = 0;
    for span in spans {
        if kept != from {
            reply.copy_within(from..span.start, kept);
        }
        kept += span.start - from;
        from = span.end;
    }
    let remaining = reply.len() - from;
    if kept != from {
        reply.copy_within(from.., kept);
    }
    reply.truncate(kept + remaining);
    reply
}
