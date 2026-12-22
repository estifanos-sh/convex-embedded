use std::borrow::Borrow;
use std::collections::{BTreeSet, btree_set};
use std::ops::Bound;

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, PartialEq, Eq, Default)]
pub(crate) enum Few<T> {
    #[default]
    Empty,
    One(T),
    /// docs/spec/runtime/dispatch.yaml, Readers
    Two(T, T),
    #[expect(
        clippy::box_collection,
        reason = "docs/spec/runtime/dispatch.yaml, Readers"
    )]
    Many(Box<BTreeSet<T>>),
}

pub(crate) enum Iter<'a, T> {
    Inline(Option<&'a T>, Option<&'a T>),
    Many(btree_set::Iter<'a, T>),
    /// docs/spec/runtime/dispatch.yaml, Readers
    Range(btree_set::Range<'a, T>),
}

impl<'a, T> Iterator for Iter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<&'a T> {
        match self {
            Self::Inline(first, second) => first.take().or_else(|| second.take()),
            Self::Many(many) => many.next(),
            Self::Range(range) => range.next(),
        }
    }
}

impl<'a, T: Ord> IntoIterator for &'a Few<T> {
    type Item = &'a T;
    type IntoIter = Iter<'a, T>;

    fn into_iter(self) -> Iter<'a, T> {
        self.iter()
    }
}

impl<T: Ord> Few<T> {
    pub(crate) fn iter(&self) -> Iter<'_, T> {
        match self {
            Self::Empty => Iter::Inline(None, None),
            Self::One(one) => Iter::Inline(Some(one), None),
            Self::Two(first, second) => Iter::Inline(Some(first), Some(second)),
            Self::Many(many) => Iter::Many(many.iter()),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(crate) fn range<'a, Q: Ord + ?Sized>(&'a self, from: &Q, to: &Q) -> Iter<'a, T>
    where
        T: Borrow<Q>,
    {
        let within = |one: &&'a T| {
            let one = <T as Borrow<Q>>::borrow(one);
            one >= from && one <= to
        };
        match self {
            Self::Empty => Iter::Inline(None, None),
            Self::One(one) => Iter::Inline(Some(one).filter(within), None),
            Self::Two(first, second) => {
                Iter::Inline(Some(first).filter(within), Some(second).filter(within))
            }
            Self::Many(many) => {
                Iter::Range(many.range((Bound::Included(from), Bound::Included(to))))
            }
        }
    }

    pub(crate) const fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    pub(crate) fn first(&self) -> Option<&T> {
        match self {
            Self::Empty => None,
            Self::One(first) | Self::Two(first, _) => Some(first),
            Self::Many(many) => many.first(),
        }
    }

    pub(crate) fn insert(&mut self, member: T) -> bool {
        match self {
            Self::One(one) if *one == member => false,
            Self::Two(first, second) if *first == member || *second == member => false,
            Self::Many(many) => many.insert(member),
            Self::Empty | Self::One(_) | Self::Two(..) => {
                *self = match std::mem::take(self) {
                    Self::One(one) if one < member => Self::Two(one, member),
                    Self::One(one) => Self::Two(member, one),
                    Self::Two(first, second) => {
                        Self::Many(Box::new(BTreeSet::from([first, second, member])))
                    }
                    Self::Empty | Self::Many(_) => Self::One(member),
                };
                true
            }
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(crate) fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&T>
    where
        T: Borrow<Q>,
    {
        match self {
            Self::Many(many) => many.get(key),
            _ => self.iter().find(|one| <T as Borrow<Q>>::borrow(one) == key),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(crate) fn take<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<T>
    where
        T: Borrow<Q>,
    {
        let held = |one: &T| <T as Borrow<Q>>::borrow(one) == key;
        match std::mem::take(self) {
            Self::One(one) if held(&one) => Some(one),
            Self::Two(first, second) if held(&first) => {
                *self = Self::One(second);
                Some(first)
            }
            Self::Two(first, second) if held(&second) => {
                *self = Self::One(first);
                Some(second)
            }
            Self::Many(mut many) => {
                let taken = many.take(key);
                *self = if many.len() == 2
                    && let (Some(first), Some(second)) = (many.pop_first(), many.pop_first())
                {
                    Self::Two(first, second)
                } else {
                    Self::Many(many)
                };
                taken
            }
            other => {
                *self = other;
                None
            }
        }
    }

    pub(crate) fn remove<Q: Ord + ?Sized>(&mut self, member: &Q) -> bool
    where
        T: Borrow<Q>,
    {
        let held = |one: &T| <T as Borrow<Q>>::borrow(one) == member;
        match self {
            Self::One(one) if held(one) => {
                *self = Self::Empty;
                true
            }
            Self::Two(first, second) if held(first) || held(second) => {
                if let Self::Two(first, second) = std::mem::take(self) {
                    *self = Self::One(if held(&first) { second } else { first });
                }
                true
            }
            Self::Empty | Self::One(_) | Self::Two(..) => false,
            Self::Many(many) => {
                let removed = many.remove(member);
                if many.len() == 2
                    && let (Some(first), Some(second)) = (many.pop_first(), many.pop_first())
                {
                    *self = Self::Two(first, second);
                }
                removed
            }
        }
    }
}
