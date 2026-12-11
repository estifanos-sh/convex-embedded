use std::ops::Range;

use binding::{CoreAnswer, CoreEffect, Failure, Reader, Reply, Unread};
use zeroize::Zeroize as _;

/// docs/spec/runtime/host.yaml, Performed
pub trait Performer: Send {
    /// docs/spec/storage/end.md, Turn; docs/spec/runtime/host.yaml, Performed
    fn perform(&mut self, turn: Turn) -> Result<(), Failure>;

    /// docs/spec/runtime/host.yaml, Performed
    fn failed(&mut self, failure: &Failure);
}

/// docs/spec/runtime/host.yaml, Performed
pub struct Turn {
    reply: Vec<u8>,
    pub(crate) busy: bool,
    pub(crate) at: Option<f64>,
    passed: bool,
    answered: Vec<CoreEffect>,
    cuts: Vec<Range<usize>>,
    platform: Vec<Range<usize>>,
    header: usize,
    /// docs/spec/runtime/host.yaml, Wiped
    pub(crate) sealed: bool,
}

impl Turn {
    /// docs/spec/runtime/host.yaml, Performed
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

    /// docs/spec/runtime/host.yaml, Performed
    pub(crate) fn answered(&mut self) -> Vec<CoreEffect> {
        std::mem::take(&mut self.answered)
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/host.yaml, Performed
    pub(crate) fn took(&mut self, writes: u32) {
        self.pass(&CoreEffect::Took { writes });
    }

    /// docs/spec/runtime/host.yaml, Performed
    pub(crate) fn pass(&mut self, effect: &CoreEffect) {
        self.append(effect);
        self.passed = true;
    }

    /// docs/spec/runtime/host.yaml, Performed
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

    /// docs/spec/runtime/host.yaml, Wiped
    #[must_use]
    pub const fn sealed(&self) -> bool {
        self.sealed
    }

    /// docs/spec/runtime/host.yaml, Performed
    pub(crate) const fn owed(&self) -> bool {
        self.passed || !self.platform.is_empty()
    }

    /// docs/spec/runtime/host.yaml, Performed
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

    /// docs/spec/runtime/host.yaml, Performed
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

/// docs/spec/runtime/host.yaml, Performed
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
