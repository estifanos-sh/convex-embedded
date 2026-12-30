//! docs/spec/sync/keys.yaml, Anchored

use super::{Anchor, Device, Entry, Fold, Held, Op, Seen, encoded};

/// docs/spec/sync/keys.yaml, Anchored
pub(super) struct Run<'a> {
    device: &'a Device,
    held: &'a dyn Held,
    log: &'a Fold,
    anchor: Anchor,
    entries: Vec<Entry>,
    bytes: Vec<Vec<u8>>,
    open: bool,
}

impl<'a> Run<'a> {
    pub(super) fn new(
        device: &'a Device,
        held: &'a dyn Held,
        (log, last): (&'a Fold, Option<&Entry>),
        anchor: Anchor,
    ) -> Self {
        Self {
            device,
            held,
            log,
            anchor,
            entries: last.cloned().into_iter().collect(),
            bytes: Vec::new(),
            open: true,
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn push_each(
        &mut self,
        ops: impl IntoIterator<Item = (Option<Anchor>, Op)>,
    ) -> Result<usize, seal::SealError> {
        let mut signed = 0;
        for (anchor, op) in ops {
            if let Some(anchor) = anchor {
                self.anchor = anchor;
            }
            if !self.push(op, None)? {
                break;
            }
            signed += 1;
        }
        Ok(signed)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn push(&mut self, op: Op, from: Option<Seen>) -> Result<bool, seal::SealError> {
        if !self.open {
            return Ok(false);
        }
        let anchor = Some(self.anchor.clone());
        let tip = *self.log.tip();
        let alone = Entry::reappended(self.device, tip, anchor.clone(), op.clone(), from.clone())?;
        let Ok(moves) = self.log.judge(&alone, self.held) else {
            self.open = false;
            return Ok(false);
        };
        let prev = self
            .entries
            .last()
            .ok_or(seal::SealError::Malformed("an empty log"))?
            .digest()?;
        let own = matches!(&op, Op::Remove { member } if member.key == self.anchor.account);
        self.open = !own && !moves.kills() && !matches!(op, Op::Anchor { seen: None });
        let entry = Entry::reappended(self.device, prev, anchor, op, from)?;
        self.bytes.push(encoded(&entry, Entry::encode));
        self.entries.push(entry);
        Ok(true)
    }

    pub(super) const fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn signed(self) -> (Vec<Entry>, Vec<Vec<u8>>) {
        (self.entries, self.bytes)
    }
}
