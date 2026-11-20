use std::sync::Arc;

use super::keyed::{Register, grow};

/// A scalar's marks by key, in key order: a sorted vector holds a marked scalar's few keys in
/// their own size, where a B-tree's one leaf is eleven keys wide whatever it holds.
#[derive(Default)]
pub(super) struct Keys(Vec<(Arc<str>, Register)>);

impl Keys {
    fn at(&self, key: &str) -> Result<usize, usize> {
        self.0.binary_search_by(|(held, _)| (**held).cmp(key))
    }

    pub(super) fn get(&self, key: &str) -> Option<&Register> {
        let at = self.at(key).ok()?;
        self.0.get(at).map(|(_, register)| register)
    }

    pub(super) fn get_mut(&mut self, key: &str) -> Option<&mut Register> {
        let at = self.at(key).ok()?;
        self.0.get_mut(at).map(|(_, register)| register)
    }

    pub(super) fn slot(&mut self, key: Arc<str>) -> &mut Register {
        let at = match self.at(&key) {
            Ok(at) => at,
            Err(at) => {
                grow(&mut self.0);
                self.0.insert(at, (key, Register::default()));
                at
            }
        };
        &mut self.0[at].1
    }

    pub(super) fn insert(&mut self, key: Arc<str>, register: Register) {
        *self.slot(key) = register;
    }

    pub(super) fn remove(&mut self, key: &str) {
        if let Ok(at) = self.at(key) {
            self.0.remove(at);
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn retain(&mut self, keep: &mut dyn FnMut(&mut Register) -> bool) {
        self.0.retain_mut(|(_, register)| keep(register));
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&Arc<str>, &Register)> {
        self.0.iter().map(|(key, register)| (key, register))
    }

    pub(super) fn iter_mut(&mut self) -> impl Iterator<Item = (&Arc<str>, &mut Register)> {
        self.0.iter_mut().map(|(key, register)| (&*key, register))
    }

    pub(super) fn values_mut(&mut self) -> impl Iterator<Item = &mut Register> {
        self.0.iter_mut().map(|(_, register)| register)
    }
}
