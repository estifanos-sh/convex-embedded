//! Map, set, count and cell (docs/laws/conflicts.md, Keyed slots): a view tree only, one leaf a key
//! or member (the digest's grammar: map `0x05 ‖ lp(key) ‖ slot` keyed `lp(key)` in the key's byte
//! order, set `0x06 ‖ lp(memberKey) ‖ val(member)` keyed by the member's index key), replaced on
//! its path, and a count's or cell's root over its one slot. Their records and ops are the same
//! forms and mean the same on any `B`, but a count's: a record carries its difference, an op the
//! count it reaches at the head.

use std::cmp::Ordering;
use std::sync::Arc;

use value::{Object, Reader, Refusal, Value, Writer as Bytes};

use crate::digest::{Digest, Grammar};
use crate::error::Error;
use crate::key::Key;
use crate::shared::ARC;

use super::view::{Hashes, Leaf, View};

#[derive(Clone, Debug, PartialEq)]
pub enum KeyedEdit {
    Assign {
        key: String,
        value: Value,
    },
    Unset {
        key: String,
    },
    Add {
        value: Value,
    },
    Remove {
        value: Value,
    },
    /// A count's difference in a record; the count it reaches at the head in an op.
    Count {
        value: f64,
    },
    Cell {
        value: Value,
    },
    Clear,
}

impl KeyedEdit {
    pub const ASSIGN: u8 = 0x08;
    pub const UNSET: u8 = 0x09;
    pub const ADD: u8 = 0x0A;
    pub const REMOVE: u8 = 0x0B;
    pub const COUNT: u8 = 0x0C;
    pub const CELL: u8 = 0x0D;
    pub const CLEAR: u8 = 0x0E;

    pub fn write(&self, out: &mut Bytes) {
        match self {
            Self::Assign { key, value } => {
                out.byte(Self::ASSIGN);
                out.str(key);
                value.write(out);
            }
            Self::Unset { key } => {
                out.byte(Self::UNSET);
                out.str(key);
            }
            Self::Add { value } => {
                out.byte(Self::ADD);
                value.write(out);
            }
            Self::Remove { value } => {
                out.byte(Self::REMOVE);
                value.write(out);
            }
            Self::Count { value } => {
                out.byte(Self::COUNT);
                Value::Float64(*value).write(out);
            }
            Self::Cell { value } => {
                out.byte(Self::CELL);
                value.write(out);
            }
            Self::Clear => out.byte(Self::CLEAR),
        }
    }

    pub fn read(tag: u8, reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(match tag {
            Self::ASSIGN => Self::Assign {
                key: reader.str()?,
                value: Value::read(reader)?,
            },
            Self::UNSET => Self::Unset { key: reader.str()? },
            Self::ADD => Self::Add {
                value: Value::read(reader)?,
            },
            Self::REMOVE => Self::Remove {
                value: Value::read(reader)?,
            },
            Self::COUNT => {
                let at = reader.at();
                match Value::read(reader)? {
                    Value::Float64(value) => Self::Count { value },
                    _ => return Err(reader.refusal_at(at, "a count")),
                }
            }
            Self::CELL => Self::Cell {
                value: Value::read(reader)?,
            },
            _ => Self::Clear,
        })
    }
}

/// The leaf at the place `name` orders at among `view`'s leaves, by the key each leaf's name
/// spells (`spelled`): its index, and whether it is that leaf.
pub(super) fn find(
    view: &View,
    name: &[u8],
    spelled: fn(&[u8]) -> &[u8],
) -> Result<(u64, bool), Error> {
    let (mut low, mut high) = (0, view.leaves());
    while low < high {
        let mid = low + (high - low) / 2;
        let (_, leaf) = view
            .leaf(mid)?
            .ok_or_else(|| Error::mismatch("a view leaf past its count"))?;
        match spelled(&leaf.key).cmp(spelled(name)) {
            Ordering::Less => low = mid + 1,
            Ordering::Greater => high = mid,
            Ordering::Equal => return Ok((mid, true)),
        }
    }
    Ok((low, false))
}

/// The bytes a nested key's leaf holds beside its name twice: the tag, the name's length, and a
/// slot of a kind and a root.
const NESTED: usize = 1 + 4 + 2 + 32;

/// The bytes a plain key's leaves hold beside its name and its value: the lengths and the tag.
const PLAIN: usize = 2 * 4 + 2;

/// A map key's leaf name, `lp(key)`, and the key it spells.
pub(super) fn named(key: &str) -> Vec<u8> {
    let mut name = Grammar::default();
    name.lp(key.as_bytes());
    name.0
}

fn spelled(name: &[u8]) -> &[u8] {
    name.get(4..).unwrap_or(&[])
}

pub(super) fn whole(name: &[u8]) -> &[u8] {
    name
}

pub(super) fn leaf(name: Vec<u8>, bytes: Vec<u8>) -> Leaf {
    Leaf {
        key: Arc::from(name),
        weight: 1,
        bytes: Arc::from(bytes),
        data: None,
    }
}

/// A map: its plain keys' values, and the keys its schema declares nested, whose slots are their
/// containers' roots.
#[derive(Clone, Debug)]
pub struct Map {
    pub view: View,
    pub plain: Object,
    /// Each nested key with its kind's tag, in byte order: its schema position's, shared.
    pub nested: Arc<[(Arc<str>, u8)]>,
    /// Nested keys whose leaf must be rebuilt before a root is read: a bit each, by its place in
    /// `nested`, empty once none is.
    stale: Vec<u64>,
}

impl Map {
    /// The heap the map holds beside its own size: a leaf for each key, holding its name and its
    /// slot as bytes (a nested key's the root of its container, a plain key's its value, kept
    /// twice more beside the one in the object).
    #[must_use]
    pub fn heap(&self) -> usize {
        let nested: usize = self
            .nested
            .iter()
            .map(|(key, _)| 2 * ARC + 2 * key.len() + NESTED)
            .sum();
        self.view.heap(0)
            + nested
            + self.plain.len() * (3 * ARC + PLAIN + size_of::<(Arc<str>, Value)>())
            + 3 * self.plain.size()
            + self.stale.capacity() * size_of::<u64>()
    }

    /// A map whose schema declares `nested` keys, each with its kind's tag.
    pub fn new(container: u32, nested: Arc<[(Arc<str>, u8)]>) -> Result<Self, Error> {
        let mut map = Self {
            view: View::new(container),
            plain: Object::new(),
            stale: Vec::new(),
            nested,
        };
        for (index, (key, _)) in (0u32..).zip(&*Arc::clone(&map.nested)) {
            map.touch(index);
            let name = named(key);
            let (at, _) = find(&map.view, &name, spelled)?;
            map.view.replace(at, at, vec![leaf(name, Vec::new())])?;
        }
        Ok(map)
    }

    /// Where nested key `key` stands in `nested`.
    fn place(&self, key: &str) -> Option<usize> {
        self.nested
            .binary_search_by(|(held, _)| (**held).cmp(key))
            .ok()
    }

    /// The nested key at `index` changed: its leaf names its container's root.
    pub fn touch(&mut self, index: u32) {
        let word = index as usize / 64;
        if self.stale.len() <= word {
            self.stale.resize(word + 1, 0);
        }
        self.stale[word] |= 1 << (index % 64);
    }

    fn put(&mut self, key: &str, bytes: Vec<u8>, value: Option<&Value>) -> Result<(), Error> {
        let name = named(key);
        let (at, held) = find(&self.view, &name, spelled)?;
        let mut put = leaf(name, bytes);
        put.data = value.map(|value| Arc::from(value.encode()));
        self.view.replace(at, at + u64::from(held), vec![put])
    }

    fn slot(key: &str, value: &Value) -> Vec<u8> {
        let mut bytes = Grammar::default();
        bytes.byte(0x05).lp(key.as_bytes()).byte(0).value(value);
        bytes.0
    }

    /// Assign plain key `key`, its name kept as given.
    pub fn assign(&mut self, key: Arc<str>, value: Value) -> Result<(), Error> {
        if self.place(&key).is_some() {
            return Err(Error::mismatch("an op a map does not take"));
        }
        self.put(&key, Self::slot(&key, &value), Some(&value))?;
        self.plain.insert(key, value);
        Ok(())
    }

    /// Apply an assignment or an unset of a plain key.
    pub fn apply(&mut self, edit: &KeyedEdit) -> Result<(), Error> {
        match edit {
            KeyedEdit::Assign { key, value } => self.assign(Arc::from(key.as_str()), value.clone()),
            KeyedEdit::Unset { key } if self.place(key).is_none() => {
                if self.plain.remove(key).is_some() {
                    let name = named(key);
                    let (at, held) = find(&self.view, &name, spelled)?;
                    if held {
                        self.view.replace(at, at + 1, Vec::new())?;
                    }
                }
                Ok(())
            }
            _ => Err(Error::mismatch("an op a map does not take")),
        }
    }

    /// Rebuild the stale nested keys' leaves from their containers' slots (`0x01 ‖ kind ‖
    /// root`, by their place in `nested`), then the map's root, `H(root, 0x05 ‖ tree(L))`.
    pub fn root(
        &mut self,
        slots: &[(u32, Vec<u8>)],
        hashes: &mut Hashes,
    ) -> Result<[u8; 32], Error> {
        self.stale = Vec::new();
        for (index, slot) in slots {
            let nested = Arc::clone(&self.nested);
            let (key, _) = nested
                .get(*index as usize)
                .ok_or_else(|| Error::mismatch("a nested key the map does not hold"))?;
            let mut bytes = Grammar::default();
            bytes.byte(0x05).lp(key.as_bytes()).raw(slot);
            self.put(key, bytes.0, None)?;
        }
        let tree = self.view.digest(hashes);
        let mut parts = Grammar::default();
        parts.byte(0x05).raw(&tree);
        Ok(Digest::root(&parts.0))
    }

    /// The map a persisted view holds: its plain keys' values beside their leaves.
    pub fn open(view: View, nested: Arc<[(Arc<str>, u8)]>) -> Result<Self, Error> {
        let mut map = Self {
            view,
            plain: Object::new(),
            nested,
            stale: Vec::new(),
        };
        for held in map.view.all() {
            let key = std::str::from_utf8(spelled(&held.key))
                .map_err(|_| Error::mismatch("a map leaf whose key is not UTF-8"))?;
            if map.place(key).is_some() {
                continue;
            }
            let data = held
                .data
                .as_deref()
                .ok_or_else(|| Error::mismatch("a map leaf with no value"))?;
            map.plain.insert(key, Value::decode(data)?);
        }
        Ok(map)
    }

    /// The nested keys whose leaves a root must rebuild, by their place in `nested`, each once.
    #[must_use]
    pub fn stale(&self) -> Vec<u32> {
        let mut out = Vec::new();
        for (word, bits) in (0u32..).zip(&self.stale) {
            let mut bits = *bits;
            while bits != 0 {
                out.push(word * 64 + bits.trailing_zeros());
                bits &= bits - 1;
            }
        }
        out
    }
}

/// A set: its members' leaves by their index key, in Convex's value order, each member kept
/// beside its leaf's bytes, so the view is the set and a clone of it costs a count.
#[derive(Clone, Debug)]
pub struct Set {
    pub view: View,
}

impl Set {
    /// The heap the set holds beside its own size: a leaf for each member.
    #[must_use]
    pub fn heap(&self) -> usize {
        self.view.heap(3 * ARC)
    }

    #[must_use]
    pub const fn new(container: u32) -> Self {
        Self {
            view: View::new(container),
        }
    }

    /// The set a persisted view holds.
    #[must_use]
    pub const fn open(view: View) -> Self {
        Self { view }
    }

    /// The members in order.
    pub fn members(&self) -> Result<Vec<Value>, Error> {
        self.view
            .all()
            .iter()
            .map(|leaf| {
                leaf.data
                    .as_deref()
                    .ok_or_else(|| Error::mismatch("a set leaf with no member"))
                    .and_then(|data| Value::decode(data).map_err(Error::from))
            })
            .collect()
    }

    /// Apply an add or a remove.
    pub fn apply(&mut self, edit: &KeyedEdit) -> Result<(), Error> {
        match edit {
            KeyedEdit::Add { value } => {
                let key = Key::of(value);
                let (at, held) = find(&self.view, &key, whole)?;
                let mut bytes = Grammar::default();
                bytes.byte(0x06).lp(&key).value(value);
                let mut added = leaf(key, bytes.0);
                added.data = Some(Arc::from(value.encode()));
                self.view.replace(at, at + u64::from(held), vec![added])?;
                Ok(())
            }
            KeyedEdit::Remove { value } => {
                let (at, held) = find(&self.view, &Key::of(value), whole)?;
                if held {
                    self.view.replace(at, at + 1, Vec::new())?;
                }
                Ok(())
            }
            _ => Err(Error::mismatch("an op a set does not take")),
        }
    }

    /// `H(root, 0x06 ‖ tree(L))`.
    pub fn root(&mut self, hashes: &mut Hashes) -> [u8; 32] {
        let tree = self.view.digest(hashes);
        let mut parts = Grammar::default();
        parts.byte(0x06).raw(&tree);
        Digest::root(&parts.0)
    }
}
