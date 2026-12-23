use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;

use value::{Limits, Value};

use crate::codec::Object;
use crate::json::Json;

/// docs/spec/sync/pages.yaml, Unreturned
pub(crate) struct Asks {
    tag: [u8; 8],
    slots: BTreeMap<[u8; 16], Slot>,
    owed: BTreeSet<[u8; 16]>,
    released: BTreeSet<[u8; 16]>,
    sweep: Sweep,
}

/// docs/spec/sync/pages.yaml, Unreturned
#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Watched {
        owners: NonZeroUsize,
        written: Written,
        owed: Option<value::Digest>,
    },
    Released,
}

/// docs/spec/sync/pages.yaml, Unreturned
#[derive(Clone, Copy, PartialEq, Eq)]
enum Written {
    Unwritten,
    Handed,
    Held,
}

/// docs/spec/sync/pages.yaml, Unreturned
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sweep {
    Owed { past: Option<[u8; 16]> },
    Swept,
}

/// docs/spec/sync/pages.yaml, Unreturned
pub(crate) struct Carry {
    written: Vec<([u8; 16], value::Digest)>,
    released: Vec<[u8; 16]>,
    sweep: Option<([u8; 8], Option<[u8; 16]>)>,
}

/// docs/spec/sync/pages.yaml, Unreturned
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Paid {
    pub(crate) written: usize,
    pub(crate) released: usize,
    pub(crate) swept: Sweep,
}

/// docs/spec/sync/pages.yaml, Unreturned
#[derive(Default)]
pub(crate) enum Request {
    #[default]
    Unasked,
    Handed(Carry),
    Paid(Carry, Paid),
}

impl Request {
    pub(crate) fn answered(&mut self, paid: Option<Paid>) {
        if let Some(paid) = paid
            && let Self::Handed(carry) = std::mem::take(self)
        {
            *self = Self::Paid(carry, paid);
        }
    }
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
            owed: BTreeSet::new(),
            released: BTreeSet::new(),
            sweep: Sweep::Owed { past: None },
        }
    }

    pub(crate) fn mint(&self, entropy: &mut value::Entropy) -> [u8; 16] {
        let mut slot = entropy.uuid();
        slot[..8].copy_from_slice(&self.tag);
        slot
    }

    fn put(&mut self, slot: [u8; 16], state: Option<Slot>) {
        self.owed.remove(&slot);
        self.released.remove(&slot);
        match state {
            Some(Slot::Watched { owed: Some(_), .. }) => {
                self.owed.insert(slot);
            }
            Some(Slot::Released) => {
                self.released.insert(slot);
            }
            Some(Slot::Watched { owed: None, .. }) | None => {}
        }
        match state {
            Some(state) => self.slots.insert(slot, state),
            None => self.slots.remove(&slot),
        };
    }

    pub(crate) fn own(&mut self, slot: [u8; 16]) {
        let state = match self.slots.get(&slot) {
            Some(Slot::Watched {
                owners,
                written,
                owed,
            }) => Slot::Watched {
                owners: owners.saturating_add(1),
                written: *written,
                owed: *owed,
            },
            Some(Slot::Released) => Slot::Watched {
                owners: NonZeroUsize::MIN,
                written: Written::Held,
                owed: None,
            },
            None => Slot::Watched {
                owners: NonZeroUsize::MIN,
                written: Written::Unwritten,
                owed: None,
            },
        };
        self.put(slot, Some(state));
    }

    pub(crate) fn disown(&mut self, slot: &[u8; 16]) {
        let Some(&Slot::Watched {
            owners,
            written,
            owed,
        }) = self.slots.get(slot)
        else {
            return;
        };
        let state = match NonZeroUsize::new(owners.get() - 1) {
            Some(owners) => Some(Slot::Watched {
                owners,
                written,
                owed,
            }),
            None if written == Written::Unwritten => None,
            None => Some(Slot::Released),
        };
        self.put(*slot, state);
    }

    pub(crate) fn stage(&mut self, slot: &[u8; 16], digest: value::Digest) {
        if let Some(&Slot::Watched {
            owners, written, ..
        }) = self.slots.get(slot)
        {
            self.put(
                *slot,
                Some(Slot::Watched {
                    owners,
                    written,
                    owed: Some(digest),
                }),
            );
        }
    }

    pub(crate) fn carry(&self, room: usize) -> Option<Carry> {
        let mut carry = Carry {
            written: Vec::new(),
            released: Vec::new(),
            sweep: match self.sweep {
                Sweep::Owed { past } => Some((self.tag, past)),
                Sweep::Swept => None,
            },
        };
        let mut used = MEMBER + carry.json().measure();
        if used > room {
            return None;
        }
        let owed = self
            .owed
            .iter()
            .filter_map(|slot| match self.slots.get(slot) {
                Some(Slot::Watched {
                    owed: Some(digest), ..
                }) => Some((slot, digest)),
                _ => None,
            });
        for (slot, digest) in owed.take(Limits::ARRAY_ITEMS) {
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
            if let Some(&Slot::Watched {
                owners,
                written: Written::Unwritten,
                owed,
            }) = self.slots.get(slot)
            {
                self.put(
                    *slot,
                    Some(Slot::Watched {
                        owners,
                        written: Written::Handed,
                        owed,
                    }),
                );
            }
        }
    }

    pub(crate) fn paid(&mut self, carry: &Carry, paid: Paid) {
        for (slot, digest) in carry.written.iter().take(paid.written) {
            let state = match self.slots.get(slot) {
                Some(&Slot::Watched { owners, owed, .. }) => Slot::Watched {
                    owners,
                    written: Written::Held,
                    owed: owed.filter(|owed| owed != digest),
                },
                Some(Slot::Released) | None => Slot::Released,
            };
            self.put(*slot, Some(state));
        }
        for slot in carry.released.iter().take(paid.released) {
            if self.slots.get(slot) == Some(&Slot::Released) {
                self.put(*slot, None);
            }
        }
        if carry.sweep.is_some() {
            self.sweep = paid.swept;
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
        if let Some((tag, past)) = &self.sweep {
            members.push(("sweep", Json::Owned(Value::String(value::Hex::encode(tag)))));
            if let Some(past) = past {
                members.push(("past", Json::Owned(Self::slot(past))));
            }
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
