use std::sync::Arc;

use crate::Value;

/// An object's fields, held in ascending UTF-8 order of their names, each name once: the order a
/// value encodes and compares its fields in. A name is shared, so a row decoded under a
/// [`Shape`](crate::Shape) holds its schema's names without copying them.
///
/// A lookup is a binary search. An insert past the last name appends; any other moves the names
/// after it, which is bounded by Convex's 1,024 fields an object.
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

    /// Fields already in strictly ascending order of their names, each once, taken as they are.
    pub(crate) fn sorted(fields: Vec<(Arc<str>, Value)>) -> Self {
        debug_assert!(fields.windows(2).all(|pair| pair[0].0 < pair[1].0));
        Self { fields }
    }

    /// The object's size as Convex measures a document holding its fields (`Value::size`).
    #[must_use]
    pub fn size(&self) -> usize {
        self.node() + Value::sum(None, self.values().collect())
    }

    /// What the object adds to its size beside its fields' values: its marker and terminator,
    /// and each field's name and separator.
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

    /// Sets the field `name`, answering the value it replaced.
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

    /// The field `name`, set to `default()` first when the object lacks it.
    pub fn entry(&mut self, name: &str, default: impl FnOnce() -> Value) -> &mut Value {
        let at = match self.find(name) {
            Ok(at) => at,
            Err(at) => {
                self.fields.insert(at, (Arc::from(name), default()));
                at
            }
        };
        &mut self.fields[at].1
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

    /// The fields with their shared names, in order.
    pub fn entries(
        &self,
    ) -> impl DoubleEndedIterator<Item = (&Arc<str>, &Value)> + ExactSizeIterator {
        self.fields.iter().map(|(name, value)| (name, value))
    }
}

impl<K: Into<Arc<str>>> FromIterator<(K, Value)> for Object {
    /// Sorted once, the later of two fields of one name kept, as repeated inserts would.
    fn from_iter<I: IntoIterator<Item = (K, Value)>>(iter: I) -> Self {
        let mut fields: Vec<(Arc<str>, Value)> = iter
            .into_iter()
            .map(|(name, value)| (name.into(), value))
            .collect();
        fields.sort_by(|left, right| left.0.cmp(&right.0));
        let mut kept: Vec<(Arc<str>, Value)> = Vec::with_capacity(fields.len());
        for field in fields {
            match kept.last_mut() {
                Some(last) if last.0 == field.0 => *last = field,
                _ => kept.push(field),
            }
        }
        Self { fields: kept }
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
