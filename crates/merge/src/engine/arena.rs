//! An indexed array a forked engine shares: each element sits behind its own `Arc` in a
//! persistent vector, so a write copies the vector's path to that element and the element alone,
//! never the array, and an index read costs the vector's logarithm.

use std::sync::Arc;

#[derive(Clone)]
pub(super) struct Arena<T>(imbl::Vector<Arc<T>>);

impl<T> Default for Arena<T> {
    fn default() -> Self {
        Self(imbl::Vector::new())
    }
}

impl<T: Clone> Arena<T> {
    pub(super) fn push(&mut self, value: T) {
        self.0.push_back(Arc::new(value));
    }

    pub(super) fn set(&mut self, at: usize, value: T) {
        self.0.set(at, Arc::new(value));
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
}

impl<T: Clone> std::ops::Index<usize> for Arena<T> {
    type Output = T;

    fn index(&self, at: usize) -> &T {
        &self.0[at]
    }
}

impl<T: Clone> std::ops::IndexMut<usize> for Arena<T> {
    fn index_mut(&mut self, at: usize) -> &mut T {
        Arc::make_mut(&mut self.0[at])
    }
}
