//! A text container as an author sees it: every scalar ever placed, in order, retracted ones
//! included, and which of them are retracted.

use imbl::HashSet as PersistentSet;

use crate::author::RawScalar;
use crate::author_order::AuthorOrder;

#[derive(Clone, Default)]
pub struct AuthorText {
    order: AuthorOrder<RawScalar>,
    retracted: PersistentSet<RawScalar>,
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
            .any_between(from, to, |scalar| !self.retracted.contains(scalar))
    }

    pub fn retract(&mut self, scalars: impl IntoIterator<Item = RawScalar>) {
        self.retracted.extend(scalars);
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
