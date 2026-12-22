use std::sync::Arc;

use crate::Value;

/// docs/spec/runtime/value.yaml, Names
#[derive(Clone, Default, PartialEq)]
pub struct Object {
    fields: Vec<(Arc<str>, Value)>,
}

impl Object {
    #[must_use]
    pub const fn new() -> Self {
        Self { fields: Vec::new() }
    }

    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            fields: Vec::with_capacity(capacity),
        }
    }

    /// docs/spec/runtime/value.yaml, Names
    pub(crate) fn sorted(fields: Vec<(Arc<str>, Value)>) -> Self {
        debug_assert!(fields.array_windows().all(|[a, b]| a.0 < b.0));
        Self { fields }
    }

    /// docs/spec/runtime/value.yaml, Names; docs/engineering/size.yaml, Generics
    #[inline(never)]
    fn ordered(mut fields: Vec<(Arc<str>, Value)>) -> Self {
        fields.sort_by(|left, right| left.0.cmp(&right.0));
        fields.dedup_by(|later, kept| {
            let same = later.0 == kept.0;
            if same {
                std::mem::swap(later, kept);
            }
            same
        });
        Self { fields }
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    #[must_use]
    pub fn size(&self) -> usize {
        self.node() + Value::sum(self.values())
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    pub(crate) fn node(&self) -> usize {
        2 + self.keys().map(|name| name.len() + 1).sum::<usize>()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.fields.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    fn find(&self, name: &str) -> Result<usize, usize> {
        self.fields.binary_search_by(|(held, _)| (**held).cmp(name))
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.find(name).ok().map(|at| &self.fields[at].1)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Value> {
        self.find(name).ok().map(|at| &mut self.fields[at].1)
    }

    #[must_use]
    pub fn contains_key(&self, name: &str) -> bool {
        self.find(name).is_ok()
    }

    /// docs/spec/runtime/value.yaml, Names
    pub fn insert(&mut self, name: impl Into<Arc<str>>, value: Value) -> Option<Value> {
        let name = name.into();
        if self.fields.last().is_none_or(|(last, _)| *last < name) {
            self.fields.push((name, value));
            return None;
        }
        match self.find(&name) {
            Ok(at) => Some(std::mem::replace(&mut self.fields[at].1, value)),
            Err(at) => {
                self.fields.insert(at, (name, value));
                None
            }
        }
    }

    pub fn remove(&mut self, name: &str) -> Option<Value> {
        self.find(name).ok().map(|at| self.fields.remove(at).1)
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&str, &Value)> + ExactSizeIterator {
        self.fields.iter().map(|(name, value)| (&**name, value))
    }

    pub fn iter_mut(
        &mut self,
    ) -> impl DoubleEndedIterator<Item = (&str, &mut Value)> + ExactSizeIterator {
        self.fields.iter_mut().map(|(name, value)| (&**name, value))
    }

    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &str> + ExactSizeIterator {
        self.fields.iter().map(|(name, _)| &**name)
    }

    pub fn values(&self) -> impl DoubleEndedIterator<Item = &Value> + ExactSizeIterator {
        self.fields.iter().map(|(_, value)| value)
    }

    pub fn values_mut(
        &mut self,
    ) -> impl DoubleEndedIterator<Item = &mut Value> + ExactSizeIterator {
        self.fields.iter_mut().map(|(_, value)| value)
    }

    pub(crate) fn slots(&self) -> &[(Arc<str>, Value)] {
        &self.fields
    }

    /// docs/spec/runtime/value.yaml, Names
    pub fn entries(
        &self,
    ) -> impl DoubleEndedIterator<Item = (&Arc<str>, &Value)> + ExactSizeIterator {
        self.fields.iter().map(|(name, value)| (name, value))
    }
}

impl<K: Into<Arc<str>>> FromIterator<(K, Value)> for Object {
    /// docs/spec/runtime/value.yaml, Names
    fn from_iter<I: IntoIterator<Item = (K, Value)>>(iter: I) -> Self {
        let fields: Vec<(Arc<str>, Value)> = iter
            .into_iter()
            .map(|(name, value)| (name.into(), value))
            .collect();
        if fields.is_sorted_by(|left, right| left.0 < right.0) {
            return Self { fields };
        }
        Self::ordered(fields)
    }
}

impl<K: Into<Arc<str>>> Extend<(K, Value)> for Object {
    fn extend<I: IntoIterator<Item = (K, Value)>>(&mut self, iter: I) {
        let added: Self = iter.into_iter().collect();
        if added.is_empty() {
            return;
        }
        if self.is_empty() {
            *self = added;
            return;
        }
        let held = std::mem::take(&mut self.fields);
        let mut merged = Vec::with_capacity(held.len() + added.len());
        let mut held = held.into_iter().peekable();
        let mut added = added.fields.into_iter().peekable();
        loop {
            let take_added = match (held.peek(), added.peek()) {
                (Some(left), Some(right)) => match left.0.cmp(&right.0) {
                    std::cmp::Ordering::Less => false,
                    std::cmp::Ordering::Greater => true,
                    std::cmp::Ordering::Equal => {
                        held.next();
                        true
                    }
                },
                (Some(_), None) => false,
                (None, Some(_)) => true,
                (None, None) => break,
            };
            let next = if take_added {
                added.next()
            } else {
                held.next()
            };
            merged.extend(next);
        }
        self.fields = merged;
    }
}

impl<K: Into<Arc<str>>, const N: usize> From<[(K, Value); N]> for Object {
    fn from(fields: [(K, Value); N]) -> Self {
        fields.into_iter().collect()
    }
}

impl std::fmt::Debug for Object {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl IntoIterator for Object {
    type Item = (Arc<str>, Value);
    type IntoIter = std::vec::IntoIter<(Arc<str>, Value)>;

    fn into_iter(self) -> Self::IntoIter {
        self.fields.into_iter()
    }
}

impl<'a> IntoIterator for &'a Object {
    type Item = (&'a str, &'a Value);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (Arc<str>, Value)>,
        fn(&'a (Arc<str>, Value)) -> (&'a str, &'a Value),
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.fields.iter().map(|(name, value)| (&**name, value))
    }
}
