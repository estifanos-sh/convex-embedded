use std::collections::{BTreeMap, BTreeSet};

use value::{Limits, Value};

use crate::codec::Object;
use crate::json::Json;

/// docs/spec/sync/pages.yaml, Unreturned
pub(crate) struct Asks {
    tag: [u8; 8],
    slots: BTreeMap<[u8; 16], Slot>,
    owed: BTreeMap<[u8; 16], value::Digest>,
    released: BTreeSet<[u8; 16]>,
    sweep: Sweep,
}

/// docs/spec/sync/pages.yaml, Unreturned
struct Slot {
    owners: usize,
    written: Written,
}

/// docs/spec/sync/pages.yaml, Unreturned
#[derive(Clone, Copy, PartialEq, Eq)]
enum Written {
    Unwritten,
    Handed,
    Held,
}

/// docs/spec/sync/pages.yaml, Unreturned
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sweep {
    Owed,
    Swept,
}

/// docs/spec/sync/pages.yaml, Unreturned
pub(crate) struct Carry {
    written: Vec<([u8; 16], value::Digest)>,
    released: Vec<[u8; 16]>,
    sweep: Option<[u8; 8]>,
}

/// docs/spec/sync/pages.yaml, Unreturned
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Paid {
    pub(crate) written: usize,
    pub(crate) released: usize,
    pub(crate) swept: bool,
}

/// docs/spec/sync/pages.yaml, Unreturned
const MEMBER: usize = 8;

impl Asks {
    pub(crate) fn new(entropy: &mut value::Entropy) -> Self {
        let mut tag = [0; 8];
        tag.copy_from_slice(&entropy.uuid()[..8]);
        Self {
            tag,
            slots: BTreeMap::new(),
            owed: BTreeMap::new(),
            released: BTreeSet::new(),
            sweep: Sweep::Owed,
        }
    }

    pub(crate) fn mint(&self, entropy: &mut value::Entropy) -> [u8; 16] {
        let mut slot = entropy.uuid();
        slot[..8].copy_from_slice(&self.tag);
        slot
    }

    pub(crate) fn own(&mut self, slot: [u8; 16]) {
        self.slots
            .entry(slot)
            .or_insert(Slot {
                owners: 0,
                written: Written::Unwritten,
            })
            .owners += 1;
    }

    pub(crate) fn disown(&mut self, slot: &[u8; 16]) {
        let Some(owned) = self.slots.get_mut(slot) else {
            return;
        };
        owned.owners = owned.owners.saturating_sub(1);
        if owned.owners > 0 {
            return;
        }
        self.owed.remove(slot);
        if self
            .slots
            .remove(slot)
            .is_some_and(|owned| owned.written != Written::Unwritten)
        {
            self.released.insert(*slot);
        }
    }

    pub(crate) fn stage(&mut self, slot: &[u8; 16], digest: value::Digest) {
        if self.slots.contains_key(slot) {
            self.owed.insert(*slot, digest);
        }
    }

    pub(crate) fn carry(&self, room: usize) -> Option<Carry> {
        let mut carry = Carry {
            written: Vec::new(),
            released: Vec::new(),
            sweep: (self.sweep == Sweep::Owed).then_some(self.tag),
        };
        let mut used = MEMBER + carry.json().measure();
        if used > room {
            return None;
        }
        for (slot, digest) in self.owed.iter().take(Limits::ARRAY_ITEMS) {
            let bytes = 1 + Json::Owned(Carry::written(slot, digest)).measure();
            if used + bytes > room {
                break;
            }
            used += bytes;
            carry.written.push((*slot, *digest));
        }
        for slot in self.released.iter().take(Limits::ARRAY_ITEMS) {
            let bytes = 1 + Json::Owned(Carry::slot(slot)).measure();
            if used + bytes > room {
                break;
            }
            used += bytes;
            carry.released.push(*slot);
        }
        (!carry.written.is_empty() || !carry.released.is_empty() || carry.sweep.is_some())
            .then_some(carry)
    }

    pub(crate) fn handed(&mut self, carry: &Carry) {
        for (slot, _) in &carry.written {
            if let Some(owned) = self.slots.get_mut(slot)
                && owned.written == Written::Unwritten
            {
                owned.written = Written::Handed;
            }
        }
    }

    pub(crate) fn paid(&mut self, carry: &Carry, paid: Paid) {
        for (slot, digest) in carry.written.iter().take(paid.written) {
            match self.slots.get_mut(slot) {
                Some(owned) => {
                    owned.written = Written::Held;
                    if self.owed.get(slot) == Some(digest) {
                        self.owed.remove(slot);
                    }
                }
                None => {
                    self.released.insert(*slot);
                }
            }
        }
        for slot in carry.released.iter().take(paid.released) {
            self.released.remove(slot);
        }
        if paid.swept {
            self.sweep = Sweep::Swept;
        }
    }
}

impl Carry {
    pub(crate) fn json(&self) -> Json<'static> {
        let mut members = vec![
            (
                "written",
                Json::Owned(Value::Array(
                    self.written
                        .iter()
                        .map(|(slot, digest)| Self::written(slot, digest))
                        .collect(),
                )),
            ),
            (
                "released",
                Json::Owned(Value::Array(self.released.iter().map(Self::slot).collect())),
            ),
        ];
        if let Some(tag) = &self.sweep {
            members.push(("sweep", Json::Owned(Value::String(value::Hex::encode(tag)))));
        }
        Json::Object(members)
    }

    fn written(slot: &[u8; 16], digest: &value::Digest) -> Value {
        Object::default()
            .text("slot", &value::Hex::encode(slot))
            .text("digest", &value::Hex::encode(digest))
            .finish()
    }

    fn slot(slot: &[u8; 16]) -> Value {
        Value::String(value::Hex::encode(slot))
    }
}
