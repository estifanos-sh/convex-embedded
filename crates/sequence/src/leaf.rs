//! A leaf of a view: its key, its weight and its bytes in the digest's grammar, and what it
//! renders beside them; and a set member's leaf (`Set`), as the old fold's view and the write law
//! read a set.

use std::sync::Arc;

use value::Value;

use crate::error::Error;
use crate::key::Key;
use crate::values::Values;

/// A leaf: its key (which names it and draws its level), its weight (scalars or items) and its
/// bytes in the grammar, and what it renders that its bytes hold only as a digest (a mark's
/// value, an item's slot), kept beside them and never hashed. All of it is one run of a buffer,
/// the bytes, the key where the bytes do not hold it, and the data, so a member held in the key,
/// the bytes and the data exists once.
#[derive(Clone, Debug)]
pub struct Leaf {
    buf: Arc<[u8]>,
    pub weight: u64,
    at: u32,
    key_at: u32,
    key_len: u32,
    bytes_len: u32,
    /// Where the data starts, `NO_DATA` for none; it ends at `end`.
    data_at: u32,
    end: u32,
}

const NO_DATA: u32 = u32::MAX;

/// Where a grammar puts a leaf's key within its bytes: at their start (a directory entry), after
/// their tag (a map key's), after a tag and a length (a set member's).
const KEY_AT: [usize; 3] = [1, 5, 0];

fn narrow(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

#[cold]
#[optimize(size)]
#[inline(never)]
const fn short(at: usize) -> value::Refusal {
    value::Refusal {
        at,
        expected: "a buffer the leaf fits",
        fault: value::Fault::Overflow,
    }
}

/// What a leaf renders beside its bytes, written straight into its buffer: `head`, then a value's
/// encoding, so a value is encoded once, where its leaf keeps it.
#[derive(Clone, Copy)]
pub struct Data<'a> {
    pub head: &'a [u8],
    pub value: Option<&'a Value>,
}

impl<'a> Data<'a> {
    #[must_use]
    pub const fn bytes(bytes: &'a [u8]) -> Self {
        Self {
            head: bytes,
            value: None,
        }
    }

    #[must_use]
    pub const fn value(value: &'a Value) -> Self {
        Self {
            head: &[],
            value: Some(value),
        }
    }

    fn len(&self) -> usize {
        self.head.len()
            + self.value.map_or_default(|value| {
                let mut measured = value::Writer::measure();
                value.write(&mut measured);
                measured.size()
            })
    }

    fn write(&self, mut out: &mut [u8]) -> Result<(), value::Refusal> {
        out.split_off_mut(..self.head.len())
            .ok_or_else(|| short(self.head.len()))?
            .copy_from_slice(self.head);
        if let Some(value) = self.value {
            let mut filling = value::Writer::filling(out);
            value.write(&mut filling);
            filling.filled()?;
        }
        Ok(())
    }
}

impl Leaf {
    /// A leaf of `head`, a key of `len` bytes `fill` writes, `tail` and `data`, in one buffer; its
    /// bytes are all of them but the data, or, unshared, `head` alone.
    fn built(
        head: &[u8],
        len: usize,
        fill: &mut dyn FnMut(&mut [u8]),
        tail: &[u8],
        shared: bool,
        weight: u64,
        data: Option<Data<'_>>,
    ) -> Result<Self, value::Refusal> {
        let size = head.len() + len + tail.len();
        let data_len = data.as_ref().map_or_default(Data::len);
        let mut buf: Arc<[u8]> = std::iter::repeat_n(0, size + data_len).collect();
        if let Some(mut out) = Arc::get_mut(&mut buf) {
            out.split_off_mut(..head.len())
                .ok_or_else(|| short(0))?
                .copy_from_slice(head);
            fill(out.split_off_mut(..len).ok_or_else(|| short(head.len()))?);
            out.split_off_mut(..tail.len())
                .ok_or_else(|| short(head.len() + len))?
                .copy_from_slice(tail);
            if let Some(data) = &data {
                data.write(out)?;
            }
        }
        let end = narrow(buf.len());
        Ok(Self {
            buf,
            weight,
            at: 0,
            key_at: narrow(head.len()),
            key_len: narrow(len),
            bytes_len: narrow(if shared { size } else { head.len() }),
            data_at: data.map_or(NO_DATA, |_| narrow(size)),
            end,
        })
    }

    /// A leaf whose bytes are `head`, a key of `len` bytes `fill` writes, `tail`.
    pub fn filled(
        head: &[u8],
        len: usize,
        fill: &mut dyn FnMut(&mut [u8]),
        tail: &[u8],
        data: Option<Data<'_>>,
    ) -> Result<Self, value::Refusal> {
        Self::built(head, len, fill, tail, true, 1, data)
    }

    /// A leaf of `key`, `bytes` and `data`, the key shared with the bytes where they hold it.
    pub fn new(
        key: &[u8],
        bytes: &[u8],
        weight: u64,
        data: Option<Data<'_>>,
    ) -> Result<Self, value::Refusal> {
        let fill = &mut |out: &mut [u8]| out.copy_from_slice(key);
        for at in KEY_AT {
            if bytes.get(at..).is_some_and(|rest| rest.starts_with(key)) {
                let (head, tail) = (&bytes[..at], &bytes[at + key.len()..]);
                return Self::built(head, key.len(), fill, tail, true, weight, data);
            }
        }
        Self::built(bytes, key.len(), fill, &[], false, weight, data)
    }

    #[must_use]
    pub fn key(&self) -> &[u8] {
        let at = self.key_at as usize;
        &self.buf[at..at + self.key_len as usize]
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        let at = self.at as usize;
        &self.buf[at..at + self.bytes_len as usize]
    }

    #[must_use]
    pub fn data(&self) -> Option<&[u8]> {
        (self.data_at != NO_DATA).then(|| &self.buf[self.data_at as usize..self.end as usize])
    }

    /// The leaf with `data` in place of its own.
    pub fn with_data(&self, data: Option<&[u8]>) -> Result<Self, value::Refusal> {
        Self::new(self.key(), self.bytes(), self.weight, data.map(Data::bytes))
    }
}

impl PartialEq for Leaf {
    fn eq(&self, other: &Self) -> bool {
        self.weight == other.weight
            && self.key() == other.key()
            && self.bytes() == other.bytes()
            && self.data() == other.data()
    }
}

impl Eq for Leaf {}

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

/// A set's member leaves: the leaf a member stands as, keyed by the member's index key
/// (`0x06 ‖ lp(memberKey) ‖ val(member)`), and the member a live leaf holds.
pub struct Set;

impl Set {
    /// The member a live leaf holds.
    pub fn decode(leaf: &Leaf) -> Result<Value, Error> {
        match leaf.data().map(claimed) {
            Some((_, Some(member))) => Ok(Value::decode(member)?),
            _ => Err(Error::mismatch("a set leaf with no member")),
        }
    }

    /// The leaf member `value` stands as, its key written into the leaf where it is searched by.
    pub(crate) fn added(value: &Value, claim: u64) -> Result<Leaf, value::Refusal> {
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
}
