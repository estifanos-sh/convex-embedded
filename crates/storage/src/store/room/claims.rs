//! docs/spec/sync/peers.yaml, Superseded

use std::collections::BTreeMap;

use sequence::room::Author;

use crate::room::CellKey;

/// docs/spec/sync/peers.yaml, Superseded
pub(crate) type Claimed = (Author, u32, CellKey);

#[derive(Default)]
pub struct Claims {
    claimants: BTreeMap<Claimed, u64>,
    pushes: BTreeMap<String, (u64, Vec<Claimed>)>,
    next: u64,
}

impl Claims {
    #[must_use]
    pub fn holds(&self, claimed: &(Author, u32, CellKey)) -> bool {
        self.claimants.contains_key(claimed)
    }

    pub fn claim(&mut self, push: &str, claimed: Vec<(Author, u32, CellKey)>) {
        if claimed.is_empty() {
            return;
        }
        let next = self.next;
        let (number, held) = self
            .pushes
            .entry(push.to_owned())
            .or_insert_with(|| (next, Vec::new()));
        if *number == next {
            self.next = self.next.wrapping_add(1);
        }
        for key in claimed {
            self.claimants.insert(key.clone(), *number);
            held.push(key);
        }
    }

    pub fn settle(&mut self, push: &str, rejected: bool) {
        let Some((number, claimed)) = self.pushes.remove(push) else {
            return;
        };
        if !rejected {
            return;
        }
        for key in claimed {
            if self.claimants.get(&key) == Some(&number) {
                self.claimants.remove(&key);
            }
        }
    }

    pub(crate) fn unclaim(&mut self, (author, turn): (Author, u32)) {
        let claimed: Vec<Claimed> = self
            .claimants
            .range((author, turn, CellKey::low())..)
            .map(|(key, _)| key)
            .take_while(|(by, at, _)| (*by, *at) == (author, turn))
            .cloned()
            .collect();
        for key in claimed {
            self.claimants.remove(&key);
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.claimants.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.claimants.is_empty()
    }
}
