use std::borrow::Borrow;
use std::collections::{BTreeSet, btree_set};

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, PartialEq, Eq, Default)]
pub(crate) enum Few<T> {
    #[default]
    Empty,
    One(T),
    Many(BTreeSet<T>),
}

pub(crate) enum Iter<'a, T> {
    One(Option<&'a T>),
    Many(btree_set::Iter<'a, T>),
}

impl<'a, T> Iterator for Iter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<&'a T> {
        match self {
            Self::One(one) => one.take(),
            Self::Many(many) => many.next(),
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
    pub(crate) const fn one(member: T) -> Self {
        Self::One(member)
    }

    pub(crate) fn iter(&self) -> Iter<'_, T> {
        match self {
            Self::Empty => Iter::One(None),
            Self::One(one) => Iter::One(Some(one)),
            Self::Many(many) => Iter::Many(many.iter()),
        }
    }

    pub(crate) const fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    pub(crate) fn first(&self) -> Option<&T> {
        match self {
            Self::Empty => None,
            Self::One(one) => Some(one),
            Self::Many(many) => many.first(),
        }
    }

    pub(crate) fn insert(&mut self, member: T) -> bool {
        match self {
            Self::Empty => {
                *self = Self::One(member);
                true
            }
            Self::One(one) if *one == member => false,
            Self::One(_) => {
                let Self::One(one) = std::mem::take(self) else {
                    return false;
                };
                *self = Self::Many(BTreeSet::from([one, member]));
                true
            }
            Self::Many(many) => many.insert(member),
        }
    }

    pub(crate) fn remove<Q: Ord + ?Sized>(&mut self, member: &Q) -> bool
    where
        T: Borrow<Q>,
    {
        match self {
            Self::One(one) if <T as Borrow<Q>>::borrow(one) == member => {
                *self = Self::Empty;
                true
            }
            Self::Empty | Self::One(_) => false,
            Self::Many(many) => {
                let removed = many.remove(member);
                if many.len() == 1
                    && let Some(last) = many.pop_first()
                {
                    *self = Self::One(last);
                }
                removed
            }
        }
    }
}
