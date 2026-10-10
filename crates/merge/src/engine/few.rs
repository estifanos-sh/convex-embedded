//! An ordered map for slots that almost always hold one entry: a cell's candidates, a map key's
//! assignments, a set value's contributions, an element's placements.

use std::collections::BTreeMap;

/// Holds one entry inline and spills to a tree only past it, so the common slot costs no node.
#[derive(Clone, Default)]
pub(super) enum Few<K, V> {
    #[default]
    None,
    One(K, V),
    Many(BTreeMap<K, V>),
}

impl<K: Ord, V> Few<K, V> {
    pub(super) const fn is_empty(&self) -> bool {
        matches!(self, Self::None)
    }

    pub(super) fn get(&self, key: &K) -> Option<&V> {
        match self {
            Self::None => None,
            Self::One(held, value) => (held == key).then_some(value),
            Self::Many(map) => map.get(key),
        }
    }

    pub(super) fn insert(&mut self, key: K, value: V) -> Option<V> {
        match std::mem::take(self) {
            Self::None => {
                *self = Self::One(key, value);
                None
            }
            Self::One(held, old) if held == key => {
                *self = Self::One(held, value);
                Some(old)
            }
            Self::One(held, old) => {
                *self = Self::Many(BTreeMap::from([(held, old), (key, value)]));
                None
            }
            Self::Many(mut map) => {
                let old = map.insert(key, value);
                *self = Self::Many(map);
                old
            }
        }
    }

    pub(super) fn remove(&mut self, key: &K) -> Option<V> {
        match std::mem::take(self) {
            Self::None => None,
            Self::One(held, value) if held == *key => Some(value),
            one @ Self::One(..) => {
                *self = one;
                None
            }
            Self::Many(mut map) => {
                let removed = map.remove(key);
                *self = if map.len() > 1 {
                    Self::Many(map)
                } else {
                    map.pop_first()
                        .map_or(Self::None, |(key, value)| Self::One(key, value))
                };
                removed
            }
        }
    }

    pub(super) fn last(&self) -> Option<(&K, &V)> {
        match self {
            Self::None => None,
            Self::One(key, value) => Some((key, value)),
            Self::Many(map) => map.last_key_value(),
        }
    }

    /// Every entry whose key is below `bound`, in key order.
    pub(super) fn below(&self, bound: &K) -> impl DoubleEndedIterator<Item = (&K, &V)> {
        let (one, many) = match self {
            Self::None => (None, None),
            Self::One(key, value) => ((key < bound).then_some((key, value)), None),
            Self::Many(map) => (None, Some(map.range(..bound))),
        };
        one.into_iter().chain(many.into_iter().flatten())
    }

    pub(super) fn keys(&self) -> impl DoubleEndedIterator<Item = &K> {
        self.iter().map(|(key, _)| key)
    }

    pub(super) fn values(&self) -> impl DoubleEndedIterator<Item = &V> {
        self.iter().map(|(_, value)| value)
    }

    pub(super) fn iter(&self) -> impl DoubleEndedIterator<Item = (&K, &V)> {
        let (one, many) = match self {
            Self::None => (None, None),
            Self::One(key, value) => (Some((key, value)), None),
            Self::Many(map) => (None, Some(map.iter())),
        };
        one.into_iter().chain(many.into_iter().flatten())
    }
}

impl<K: Ord, V> std::ops::Index<&K> for Few<K, V> {
    type Output = V;

    /// As a `BTreeMap` indexes: the key must be held.
    fn index(&self, key: &K) -> &V {
        match self.get(key) {
            Some(value) => value,
            None => unreachable!("a key indexed is held"),
        }
    }
}
