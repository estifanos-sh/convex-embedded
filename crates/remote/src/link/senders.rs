//! A keyring's sender records reconciled between two ends (docs/spec/sync/peers.yaml, Keyrings):
//! range-based set reconciliation over the records' digests, so an exchange sends what the two
//! ends' sets differ by and the ranges that find it, never the sets. A record is named by the
//! leading 16 bytes of its own bytes' digest, which sign its generation and sender key's id: a
//! sender key id reused under two generations names two records.

use storage::KeyringSender;
use value::{Domain, Reader, Refusal, Writer};

/// Nibbles in a record's id: a range this deep names one id.
const DEPTH: u8 = 32;

/// The sender records an end holds under one prefix of their ids: the prefix as its first `depth`
/// nibbles (the rest zero), how many, and the XOR of their ids, which two ends holding one set
/// agree on. A range of none asks the far end for every record it holds under the prefix; a range
/// of one names its record's id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub depth: u8,
    pub prefix: [u8; 16],
    pub count: u64,
    pub sum: [u8; 16],
}

fn nibble(id: &[u8; 16], at: u8) -> u8 {
    let byte = id.get(usize::from(at / 2)).copied().unwrap_or_default();
    if at % 2 == 0 { byte >> 4 } else { byte & 0x0f }
}

/// The least and greatest ids under the first `depth` nibbles of `prefix`.
fn bounds(depth: u8, prefix: &[u8; 16]) -> ([u8; 16], [u8; 16]) {
    let mut lo = *prefix;
    let mut hi = *prefix;
    for at in depth..DEPTH {
        let shift = if at % 2 == 0 { 4 } else { 0 };
        if let (Some(lo), Some(hi)) = (
            lo.get_mut(usize::from(at / 2)),
            hi.get_mut(usize::from(at / 2)),
        ) {
            *lo &= !(0x0f << shift);
            *hi |= 0x0f << shift;
        }
    }
    (lo, hi)
}

impl Range {
    fn summed(depth: u8, prefix: [u8; 16], held: &[([u8; 16], &KeyringSender)]) -> Self {
        let mut sum = [0_u8; 16];
        for (id, _) in held {
            for (at, byte) in sum.iter_mut().zip(id) {
                *at ^= byte;
            }
        }
        Self {
            depth,
            prefix,
            count: held.len() as u64,
            sum,
        }
    }

    /// A range of none at `id`'s whole depth: an ask for the one record it names.
    const fn asked(id: [u8; 16]) -> Self {
        Self {
            depth: DEPTH,
            prefix: id,
            count: 0,
            sum: [0; 16],
        }
    }

    pub fn encode(&self, out: &mut Writer) {
        out.u64(u64::from(self.depth));
        out.raw(
            self.prefix
                .get(..usize::from(self.depth.div_ceil(2)))
                .unwrap_or_default(),
        );
        out.u64(self.count);
        if self.count > 0 {
            out.raw(&self.sum);
        }
    }

    /// # Errors
    /// A depth past an id's, or bytes that end early.
    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        let depth = u8::try_from(input.tag(u64::from(DEPTH) + 1)?).unwrap_or(DEPTH);
        let mut prefix = [0_u8; 16];
        for byte in prefix.iter_mut().take(usize::from(depth.div_ceil(2))) {
            *byte = input.byte()?;
        }
        let (prefix, _) = bounds(depth, &prefix);
        let count = input.u64()?;
        let sum = if count > 0 {
            input.array::<16>()?
        } else {
            [0; 16]
        };
        Ok(Self {
            depth,
            prefix,
            count,
            sum,
        })
    }
}

/// One end's sender records of one keyring, by id.
pub struct Senders<'h> {
    held: Vec<([u8; 16], &'h KeyringSender)>,
}

impl<'h> Senders<'h> {
    /// The records of `held` under the keyring `root`, each by its id.
    #[must_use]
    pub fn new(held: &'h [KeyringSender], root: &[u8; 32]) -> Self {
        let mut held: Vec<([u8; 16], &KeyringSender)> = held
            .iter()
            .filter(|sender| sender.root == *root)
            .map(|sender| {
                let digest = Domain::FILE.hash(&sender.bytes);
                (digest.first_chunk().copied().unwrap_or_default(), sender)
            })
            .collect();
        held.sort_unstable_by_key(|(id, _)| *id);
        Self { held }
    }

    /// Every record this end holds, as one range: a tip's.
    #[must_use]
    pub fn whole(&self) -> Range {
        Range::summed(0, [0; 16], &self.held)
    }

    fn under(&self, depth: u8, prefix: &[u8; 16]) -> &[([u8; 16], &'h KeyringSender)] {
        let (lo, hi) = bounds(depth, prefix);
        let start = self.held.partition_point(|(id, _)| *id < lo);
        let end = self.held.partition_point(|(id, _)| *id <= hi);
        self.held.get(start..end).unwrap_or_default()
    }

    /// What the far end's ranges show (docs/spec/sync/peers.yaml, Keyrings): the records it lacks
    /// of this end's, and the ranges this end answers with where it lacks the far end's or cannot
    /// yet tell.
    #[must_use]
    pub fn answer(&self, far: &[Range]) -> (Vec<KeyringSender>, Vec<Range>) {
        let mut senders = Vec::new();
        let mut ranges = Vec::new();
        for theirs in far {
            let mine = self.under(theirs.depth, &theirs.prefix);
            let own = Range::summed(theirs.depth, theirs.prefix, mine);
            if own.count == theirs.count && own.sum == theirs.sum {
                continue;
            }
            if theirs.count == 0 {
                senders.extend(mine.iter().map(|(_, sender)| (*sender).clone()));
            } else if own.count == 0 {
                ranges.push(own);
            } else if theirs.count == 1 {
                senders.extend(
                    mine.iter()
                        .filter(|(id, _)| *id != theirs.sum)
                        .map(|(_, sender)| (*sender).clone()),
                );
                if mine.iter().all(|(id, _)| *id != theirs.sum) {
                    ranges.push(Range::asked(theirs.sum));
                }
            } else if own.count == 1 {
                ranges.push(own);
            } else if theirs.depth == DEPTH {
                senders.extend(mine.iter().map(|(_, sender)| (*sender).clone()));
            } else {
                ranges.extend(Self::split(theirs, mine));
            }
        }
        (senders, ranges)
    }

    /// The sixteen ranges a nibble below `range` of the records `mine` holds under it.
    fn split(range: &Range, mine: &[([u8; 16], &KeyringSender)]) -> Vec<Range> {
        let depth = range.depth + 1;
        let mut start = 0;
        (0..16_u8)
            .map(|value| {
                let mut prefix = range.prefix;
                if let Some(byte) = prefix.get_mut(usize::from(range.depth / 2)) {
                    *byte |= if range.depth % 2 == 0 {
                        value << 4
                    } else {
                        value
                    };
                }
                let rest = mine.get(start..).unwrap_or_default();
                let taken = rest.partition_point(|(id, _)| nibble(id, range.depth) <= value);
                let child = Range::summed(depth, prefix, rest.get(..taken).unwrap_or_default());
                start += taken;
                child
            })
            .collect()
    }
}
