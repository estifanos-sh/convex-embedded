//! The page store's port (protocol §P3): where an engine reads and writes the pages it names. A
//! page is named by its store key, its scope and the id the engine derives from its content (a
//! text page's visible digest, which covers everything the page holds), so a page is never shared
//! across scopes and the store keeps no reference counts. `Memory` is the in-memory adapter the
//! harnesses run on; the device's store and the deployment's component each adapt their own.
//! `packages/embedded/src/sequence/store.ts` is the same port.

use std::collections::HashMap;

use crate::error::Error;

/// What a page belongs to: one field's pages.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Scope {
    Field(Vec<u8>),
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct StoreKey {
    pub scope: Scope,
    pub id: [u8; 32],
}

pub trait Pages {
    /// The page `key` names, when the store holds it.
    fn read(&self, key: &StoreKey) -> Result<Option<Vec<u8>>, Error>;
    fn write(&mut self, key: StoreKey, bytes: Vec<u8>) -> Result<(), Error>;
    fn delete(&mut self, key: &StoreKey) -> Result<(), Error>;
}

/// Pages held in memory.
#[derive(Default)]
pub struct Memory {
    pages: HashMap<StoreKey, Vec<u8>>,
}

impl Memory {
    /// How many pages, and how many bytes, the store holds.
    #[must_use]
    pub fn size(&self) -> (usize, usize) {
        (self.pages.len(), self.pages.values().map(Vec::len).sum())
    }
}

impl Pages for Memory {
    fn read(&self, key: &StoreKey) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.pages.get(key).cloned())
    }

    fn write(&mut self, key: StoreKey, bytes: Vec<u8>) -> Result<(), Error> {
        self.pages.insert(key, bytes);
        Ok(())
    }

    fn delete(&mut self, key: &StoreKey) -> Result<(), Error> {
        self.pages.remove(key);
        Ok(())
    }
}
