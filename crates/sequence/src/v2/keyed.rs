//! Map, set, count and cell (docs/spec/fields/conflicts.md, Keyed): a view tree only, one leaf a
//! key or member (the digest's grammar: map `0x05 ‖ lp(key) ‖ slot` keyed `lp(key)` in the key's
//! byte order, set `0x06 ‖ lp(memberKey) ‖ val(member)` keyed by the member's index key), replaced
//! on its path, and a count's or cell's root over its one slot. Their records and ops are the same
//! forms and mean the same on any `B`: a count's carries its difference.
//!
//! A slot a fold set (a pending record folded at a seq past `FOLD`) is claimed by that seq, kept in
//! its leaf's data, never its bytes, so a claim moves no root but the leaf a fold's unset or remove
//! leaves: an entry, sequenced before every fold, leaves a claimed slot as the fold set it, and the
//! record's own entry releases its claim.

use std::cmp::Ordering;
use std::sync::Arc;

use value::{Object, Reader, Refusal, Value, Writer as Bytes};

use crate::digest::{Digest, Grammar};
use crate::error::Error;
use crate::key::Key;
#[cfg(feature = "bench")]
use crate::shared::ARC;
use crate::values::Values;

use super::view::{Data, Hashes, Leaf, View};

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
    /// A count's difference.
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
        match spelled(leaf.key()).cmp(spelled(name)) {
            Ordering::Less => low = mid + 1,
            Ordering::Greater => high = mid,
            Ordering::Equal => return Ok((mid, true)),
        }
    }
    Ok((low, false))
}

/// The bytes a nested key's leaf holds beside its name twice: the tag, the name's length, and a
/// slot of a kind and a root.
#[cfg(feature = "bench")]
const NESTED: usize = 1 + 4 + 2 + 32;

/// The bytes a plain key's leaves hold beside its name and its value: the lengths and the tag.
#[cfg(feature = "bench")]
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

/// The first byte of a claimed slot's leaf data, then `u64(claim)` and its value's encoding, none
/// for a slot the fold unset or removed. No value's encoding starts with it.
const CLAIMED: u8 = 0xC0;

/// A leaf's claim and its value's encoding, none for a slot its claim unset.
fn claimed(data: &[u8]) -> (u64, Option<&[u8]>) {
    match data.split_first() {
        Some((&CLAIMED, rest)) => match rest.split_first_chunk::<8>() {
            Some((claim, value)) => (
                u64::from_be_bytes(*claim),
                (!value.is_empty()).then_some(value),
            ),
            None => (0, None),
        },
        _ => (0, Some(data)),
    }
}

/// A slot's claim as its data spells it before its value: `CLAIMED ‖ u64(claim)` for a fold's,
/// nothing for an entry's.
struct Claim([u8; 9], usize);

impl Claim {
    fn new(claim: u64) -> Self {
        let mut head = [CLAIMED; 9];
        head[1..].copy_from_slice(&claim.to_be_bytes());
        Self(head, if claim == 0 { 0 } else { head.len() })
    }

    /// The data of a slot holding `value` (none once unset), under this claim.
    fn data<'a>(&'a self, value: Option<&'a Value>) -> Option<Data<'a>> {
        (value.is_some() || self.1 > 0).then(|| Data {
            head: &self.0[..self.1],
            value,
        })
    }
}

/// The claim of the leaf at `at`, when the view holds one there.
fn claim(view: &View, at: u64, held: bool) -> Result<u64, Error> {
    if !held {
        return Ok(0);
    }
    Ok(view
        .leaf(at)?
        .and_then(|(_, leaf)| leaf.data().map(|data| claimed(data).0))
        .unwrap_or(0))
}

pub(super) fn leaf(
    name: &[u8],
    bytes: &[u8],
    data: Option<Data<'_>>,
) -> Result<Leaf, value::Refusal> {
    Leaf::new(name, bytes, 1, data)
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
    /// once more beside the one in the object).
    #[cfg(feature = "bench")]
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn heap(&self) -> usize {
        let nested: usize = self
            .nested
            .iter()
            .map(|(key, _)| ARC + key.len() + NESTED)
            .sum();
        self.view.heap(0)
            + nested
            + self.plain.len() * (ARC + PLAIN + size_of::<(Arc<str>, Value)>())
            + 2 * self.plain.size()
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
            map.view.replace(at, at, vec![leaf(&name, &[], None)?])?;
        }
        Ok(map)
    }

    /// Where nested key `key` stands in `nested`.
    fn place(nested: &[(Arc<str>, u8)], key: &str) -> Option<usize> {
        nested.binary_search_by(|(held, _)| (**held).cmp(key)).ok()
    }

    /// The nested key at `index` changed: its leaf names its container's root.
    pub fn touch(&mut self, index: u32) {
        let word = index as usize / 64;
        if self.stale.len() <= word {
            self.stale.resize(word + 1, 0);
        }
        self.stale[word] |= 1 << (index % 64);
    }

    fn put(&mut self, key: &str, bytes: &[u8]) -> Result<(), Error> {
        let name = named(key);
        let (at, held) = find(&self.view, &name, spelled)?;
        self.view
            .replace(at, at + u64::from(held), vec![leaf(&name, bytes, None)?])
    }

    /// Plain key `key` set to `value` (unset for none) by the fold at `claim`, or by an entry
    /// (`claim` 0), which leaves a slot a fold claimed.
    fn set(&mut self, key: &str, value: Option<Value>, claim: u64) -> Result<(), Error> {
        if Self::place(&self.nested, key).is_some() {
            return Err(Error::mismatch("an op a map does not take"));
        }
        let name = named(key);
        let (at, held) = find(&self.view, &name, spelled)?;
        if claim == 0 && self::claim(&self.view, at, held)? > 0 {
            return Ok(());
        }
        let claimed = Claim::new(claim);
        let leaves = match (&value, claim) {
            (None, 0) => Vec::new(),
            (None, _) => vec![leaf(&name, &[], claimed.data(None))?],
            (Some(value), _) => {
                let slot = Self::slot(key, value);
                vec![leaf(&name, &slot, claimed.data(Some(value)))?]
            }
        };
        if held || !leaves.is_empty() {
            self.view.replace(at, at + u64::from(held), leaves)?;
        }
        match value {
            Some(value) => {
                self.plain.insert(Arc::from(key), value);
            }
            None => {
                self.plain.remove(key);
            }
        }
        Ok(())
    }

    /// Plain key `key`'s claim by the fold at `fold` released: the slot stays as the fold set it,
    /// now an entry's.
    pub fn release(&mut self, key: &str, fold: u64) -> Result<(), Error> {
        let name = named(key);
        let (at, held) = find(&self.view, &name, spelled)?;
        if self::claim(&self.view, at, held)? != fold {
            return Ok(());
        }
        let value = self.plain.get(key).cloned();
        let leaves = match &value {
            Some(value) => {
                let slot = Self::slot(key, value);
                vec![leaf(&name, &slot, Some(Data::value(value)))?]
            }
            None => Vec::new(),
        };
        self.view.replace(at, at + 1, leaves)
    }

    fn slot(key: &str, value: &Value) -> Vec<u8> {
        let mut bytes = Grammar::default();
        bytes
            .byte(0x05)
            .lp(key.as_bytes())
            .byte(0)
            .raw(&Values::digest(value));
        bytes.0
    }

    /// Assign plain key `key`.
    pub fn assign(&mut self, key: &str, value: Value) -> Result<(), Error> {
        self.set(key, Some(value), 0)
    }

    /// Apply an assignment or an unset of a plain key, a fold's under its `claim`.
    pub fn apply(&mut self, edit: &KeyedEdit, claim: u64) -> Result<(), Error> {
        match edit {
            KeyedEdit::Assign { key, value } => self.set(key, Some(value.clone()), claim),
            KeyedEdit::Unset { key } => self.set(key, None, claim),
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
            self.put(key, &bytes.0)?;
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
        let mut read = Ok(());
        let mut plain = Object::new();
        map.view.each(&mut |held| {
            if read.is_ok() {
                read = Self::plain_of(&map.nested, (held.key(), held.data()), &mut plain);
            }
        });
        read?;
        map.plain = plain;
        Ok(map)
    }

    /// A persisted leaf's plain key and value into `plain`, for a map whose nested keys are
    /// `nested`; a nested key's leaf holds none.
    pub fn plain_of(
        nested: &[(Arc<str>, u8)],
        (key, data): (&[u8], Option<&[u8]>),
        plain: &mut Object,
    ) -> Result<(), Error> {
        let key = std::str::from_utf8(spelled(key))
            .map_err(|_| Error::mismatch("a map leaf whose key is not UTF-8"))?;
        if Self::place(nested, key).is_some() {
            return Ok(());
        }
        let data = data.ok_or_else(|| Error::mismatch("a map leaf with no value"))?;
        if let (_, Some(value)) = claimed(data) {
            plain.insert(key, Value::decode(value)?);
        }
        Ok(())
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
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn heap(&self) -> usize {
        self.view.heap(ARC)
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
        let mut out = Vec::new();
        for leaf in self.view.all() {
            out.extend(Self::member(leaf.data())?);
        }
        Ok(out)
    }

    /// The member a leaf holding `data` holds: none once a fold claimed its removal.
    pub fn member(data: Option<&[u8]>) -> Result<Option<Value>, Error> {
        let data = data.ok_or_else(|| Error::mismatch("a set leaf with no member"))?;
        match claimed(data) {
            (_, Some(member)) => Ok(Some(Value::decode(member)?)),
            (_, None) => Ok(None),
        }
    }

    /// The leaves holding a member, in order: a removal a fold claimed holds none.
    pub fn live(&self) -> Result<Vec<Leaf>, Error> {
        let mut out = self.view.all();
        if out.iter().any(|leaf| leaf.data().is_none()) {
            return Err(Error::mismatch("a set leaf with no member"));
        }
        out.retain(|leaf| leaf.data().is_some_and(|data| claimed(data).1.is_some()));
        Ok(out)
    }

    /// The member a live leaf holds.
    pub fn decode(leaf: &Leaf) -> Result<Value, Error> {
        match leaf.data().map(claimed) {
            Some((_, Some(member))) => Ok(Value::decode(member)?),
            _ => Err(Error::mismatch("a set leaf with no member")),
        }
    }

    /// The leaf member `value` stands as, its key written into the leaf where it is searched by.
    fn added(value: &Value, claim: u64) -> Result<Leaf, value::Refusal> {
        let len = Key::len(value);
        let [a, b, c, d] = u32::try_from(len).unwrap_or(u32::MAX).to_be_bytes();
        Leaf::filled(
            &[0x06, a, b, c, d],
            len,
            &mut |out| Key::fill(value, out),
            &Values::digest(value),
            Claim::new(claim).data(Some(value)),
        )
    }

    /// The leaves a removed member stands as: none, unless a fold's `claim` keeps its removal.
    fn removed(key: &[u8], claim: u64) -> Result<Vec<Leaf>, Error> {
        match claim {
            0 => Ok(Vec::new()),
            _ => Ok(vec![leaf(key, &[], Claim::new(claim).data(None))?]),
        }
    }

    /// Apply an add or a remove, a fold's under its `claim`; an entry's (`claim` 0) leaves a
    /// member a fold claimed.
    pub fn apply(&mut self, edit: &KeyedEdit, claim: u64) -> Result<(), Error> {
        let (value, present) = match edit {
            KeyedEdit::Add { value } => (value, true),
            KeyedEdit::Remove { value } => (value, false),
            _ => return Err(Error::mismatch("an op a set does not take")),
        };
        let added = present.then(|| Self::added(value, claim)).transpose()?;
        let searched;
        let key = if let Some(leaf) = &added {
            leaf.key()
        } else {
            searched = Key::of(value);
            &searched
        };
        let (at, held) = find(&self.view, key, whole)?;
        if claim == 0 && self::claim(&self.view, at, held)? > 0 {
            return Ok(());
        }
        let leaves = match added {
            Some(leaf) => vec![leaf],
            None => Self::removed(key, claim)?,
        };
        if held || !leaves.is_empty() {
            self.view.replace(at, at + u64::from(held), leaves)?;
        }
        Ok(())
    }

    /// Member `value`'s claim by the fold at `fold` released, as the fold left it.
    pub fn release(&mut self, value: &Value, fold: u64) -> Result<(), Error> {
        let key = Key::of(value);
        let (at, held) = find(&self.view, &key, whole)?;
        if self::claim(&self.view, at, held)? != fold {
            return Ok(());
        }
        let present = self
            .view
            .leaf(at)?
            .is_some_and(|(_, leaf)| leaf.data().is_some_and(|data| claimed(data).1.is_some()));
        let leaves = if present {
            vec![Self::added(value, 0)?]
        } else {
            Self::removed(&key, 0)?
        };
        self.view.replace(at, at + 1, leaves)
    }

    /// `H(root, 0x06 ‖ tree(L))`.
    pub fn root(&mut self, hashes: &mut Hashes) -> [u8; 32] {
        let tree = self.view.digest(hashes);
        let mut parts = Grammar::default();
        parts.byte(0x06).raw(&tree);
        Digest::root(&parts.0)
    }
}
