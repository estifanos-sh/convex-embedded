use super::super::Chosen;
use super::super::key::Inc;
use crate::error::Error;

/// docs/spec/principles.yaml, `OnePath`
pub(super) trait Order: Default {
    fn push(&mut self, number: Inc);
}

impl Order for Vec<Inc> {
    fn push(&mut self, number: Inc) {
        Self::push(self, number);
    }
}

impl Order for () {
    fn push(&mut self, _: Inc) {}
}

/// docs/spec/principles.yaml, `OnePath`, Cost
#[derive(Debug)]
pub(super) struct Hold<V, O: Order = Vec<Inc>> {
    pub(super) held: Chosen<Inc, V>,
    pub(super) seen: Chosen<Inc, V>,
    pub(super) order: O,
}

impl<V, O: Order> Default for Hold<V, O> {
    fn default() -> Self {
        Self {
            held: Chosen::default(),
            seen: Chosen::default(),
            order: O::default(),
        }
    }
}

impl<V, O: Order> Hold<V, O> {
    pub(super) fn holds(&self, number: Inc) -> bool {
        self.held.contains_key(&number)
    }

    pub(super) fn get(&self, number: Inc) -> Option<&V> {
        self.held.get(&number)
    }

    pub(super) fn get_mut(&mut self, number: Inc) -> Option<&mut V> {
        self.held.get_mut(&number)
    }

    pub(super) fn insert(&mut self, number: Inc, value: V) {
        self.held.insert(number, value);
    }

    pub(super) fn remove(&mut self, number: Inc) -> Option<V> {
        self.held.remove(&number)
    }

    pub(super) fn known(&self, number: Inc) -> Option<&V> {
        self.held.get(&number).or_else(|| self.seen.get(&number))
    }

    /// docs/spec/principles.yaml, Cost
    pub(super) fn peek(
        &mut self,
        number: Inc,
        reads: &mut usize,
        read: &mut dyn FnMut() -> Result<V, Error>,
    ) -> Result<&V, Error> {
        if !self.held.contains_key(&number) && !self.seen.contains_key(&number) {
            *reads += 1;
            self.seen.insert(number, read()?);
        }
        self.known(number).ok_or_else(unheld)
    }

    /// docs/spec/principles.yaml, Cost
    pub(super) fn take(
        &mut self,
        number: Inc,
        reads: &mut usize,
        read: &mut dyn FnMut() -> Result<V, Error>,
    ) -> Result<&mut V, Error> {
        if !self.held.contains_key(&number) {
            let value = if let Some(value) = self.seen.remove(&number) {
                value
            } else {
                *reads += 1;
                read()?
            };
            self.held.insert(number, value);
            self.order.push(number);
        }
        self.held.get_mut(&number).ok_or_else(unheld)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld() -> Error {
    Error::mismatch("a chunk the fold read")
}
