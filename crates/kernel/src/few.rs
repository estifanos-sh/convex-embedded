use std::collections::{btree_set, BTreeSet};

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Few<T> {
    One(T),
    Many(BTreeSet<T>),
}

impl<T> Default for Few<T> {
    fn default() -> Self {
        Self::Many(BTreeSet::new())
    }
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
            Self::One(one) => Iter::One(Some(one)),
            Self::Many(many) => Iter::Many(many.iter()),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        matches!(self, Self::Many(many) if many.is_empty())
    }

    pub(crate) fn first(&self) -> Option<&T> {
        match self {
            Self::One(one) => Some(one),
            Self::Many(many) => many.first(),
        }
    }

    pub(crate) fn insert(&mut self, member: T) -> bool {
        match self {
            Self::One(one) if *one == member => false,
            Self::One(_) => {
                let Self::One(one) = std::mem::take(self) else {
                    return false;
                };
                *self = Self::Many(BTreeSet::from([one, member]));
                true
            }
            Self::Many(many) if many.is_empty() => {
                *self = Self::One(member);
                true
            }
            Self::Many(many) => many.insert(member),
        }
    }

    pub(crate) fn remove(&mut self, member: &T) -> bool {
        match self {
            Self::One(one) if one == member => {
                *self = Self::default();
                true
            }
            Self::One(_) => false,
            Self::Many(many) => {
                let removed = many.remove(member);
                if many.len() == 1 {
                    if let Some(last) = many.pop_first() {
                        *self = Self::One(last);
                    }
                }
                removed
            }
        }
    }
}
