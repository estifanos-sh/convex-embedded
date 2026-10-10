//! A text container as an author sees it: every scalar ever placed, in order, retracted ones
//! included, and which of them are retracted.

use imbl::OrdMap as PersistentOrdMap;

use crate::author::RawScalar;
use crate::author_order::AuthorOrder;

#[derive(Clone, Default)]
pub struct AuthorText {
    order: AuthorOrder<RawScalar>,
    /// The retracted scalars as runs of one insertion's consecutive offsets: each run's first
    /// scalar and its last offset.
    retracted: PersistentOrdMap<RawScalar, u16>,
}

/// A scalar's insertion bytes and its offset.
fn split(scalar: &RawScalar) -> ([u8; 26], u16) {
    let mut insert = [0; 26];
    insert.copy_from_slice(&scalar[..26]);
    (insert, u16::from_be_bytes([scalar[26], scalar[27]]))
}

fn joined(insert: [u8; 26], offset: u16) -> RawScalar {
    let mut scalar = [0; 28];
    scalar[..26].copy_from_slice(&insert);
    scalar[26..].copy_from_slice(&offset.to_be_bytes());
    scalar
}

impl AuthorText {
    #[must_use]
    pub(crate) const fn order(&self) -> &AuthorOrder<RawScalar> {
        &self.order
    }

    /// Whether a scalar strictly between ranks `from` and `to` is still visible.
    #[must_use]
    pub fn visible_between(&self, from: usize, to: usize) -> bool {
        self.order
            .any_between(from, to, |scalar| !self.retracted(scalar))
    }

    fn retracted(&self, scalar: &RawScalar) -> bool {
        let (insert, offset) = split(scalar);
        self.retracted
            .range(..=*scalar)
            .next_back()
            .is_some_and(|(start, last)| split(start).0 == insert && offset <= *last)
    }

    /// Retract `scalars`, kept as the runs consecutive offsets of one insertion form.
    pub fn retract(&mut self, scalars: impl IntoIterator<Item = RawScalar>) {
        let mut run: Option<([u8; 26], u16, u16)> = None;
        for scalar in scalars {
            let (insert, offset) = split(&scalar);
            match &mut run {
                Some((held, _, last)) if *held == insert && last.checked_add(1) == Some(offset) => {
                    *last = offset;
                }
                _ => {
                    if let Some(done) = run.replace((insert, offset, offset)) {
                        self.cover(done);
                    }
                }
            }
        }
        if let Some(done) = run {
            self.cover(done);
        }
    }

    /// Add one run, joining every run it overlaps or touches.
    fn cover(&mut self, (insert, mut first, mut last): ([u8; 26], u16, u16)) {
        let mut absorbed = Vec::new();
        if let Some((start, end)) = self.retracted.range(..joined(insert, first)).next_back() {
            let (held, from) = split(start);
            if held == insert && u32::from(*end) + 1 >= u32::from(first) {
                absorbed.push(*start);
                first = from;
                last = last.max(*end);
            }
        }
        let reach = joined(insert, last.saturating_add(1));
        for (start, end) in self.retracted.range(joined(insert, first)..=reach) {
            absorbed.push(*start);
            last = last.max(*end);
        }
        for start in absorbed {
            self.retracted.remove(&start);
        }
        self.retracted.insert(joined(insert, first), last);
    }

    /// Place `scalars` in order right after `after`, or first when `after` is `None` or a scalar
    /// this text does not hold.
    pub fn insert(
        &mut self,
        after: Option<&RawScalar>,
        scalars: impl IntoIterator<Item = RawScalar>,
    ) {
        self.order.insert(after, scalars);
    }
}
