//! The visible digest: what renders, with its identities, hashed history-
//! independently. Its grammar frames integers fixed-width and big-endian and a variable part as
//! `lp(x) = u32be(len) ‖ x`; each hash is `H(domain, bytes)` under a registered `visible/*`
//! domain. A container's leaves, keyed and ordered by its kind's rule, close a content-defined page
//! after an item whose key's level exceeds the page's, pages of pages up to the first level that
//! closes none, and the container's root is over that tree (or its slot). A nested container is
//! its parent's slot by its root, so a field has one root. `Pager` computes a whole state's root.
//! `packages/embedded/src/sequence/digest.ts` computes the same bytes.

use value::{Domain, Value};

use crate::id::Id;
use crate::values::Values;

const LEVEL_CAP: u8 = 51;

/// The role tag of a text's leaves and of a rich text's marks.
pub(crate) const TEXT: u8 = 0x01;
pub(crate) const RICH: u8 = 0x02;
pub(crate) const MARK: u8 = 0x0A;
/// A rich text's mark an unsequenced record claims, held only by a device's overlay.
pub(crate) const CLAIM: u8 = 0x0B;
/// A rich text's stretch's first scalar under its key, in the starts its marks are found by.
pub(crate) const START: u8 = 0x0C;

/// A leaf's or a page's bytes, framed as the grammar frames them.
#[derive(Default)]
pub struct Grammar(pub Vec<u8>);

impl Grammar {
    pub fn byte(&mut self, value: u8) -> &mut Self {
        self.0.push(value);
        self
    }

    pub fn u16(&mut self, value: u16) -> &mut Self {
        self.0.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn u32(&mut self, value: u32) -> &mut Self {
        self.0.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn raw(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.extend_from_slice(bytes);
        self
    }

    /// `lp(x) = u32be(len) ‖ x`.
    pub fn lp(&mut self, bytes: &[u8]) -> &mut Self {
        self.u32(u32::try_from(bytes.len()).unwrap_or(u32::MAX));
        self.raw(bytes)
    }

    pub fn id(&mut self, id: &Id) -> &mut Self {
        self.raw(&id.bytes())
    }

    /// `opt(x)`: `0x00`, or `0x01 ‖ x`.
    pub fn opt_id(&mut self, id: Option<&Id>) -> &mut Self {
        match id {
            None => self.byte(0),
            Some(id) => self.byte(1).id(id),
        }
    }

    /// `val(v)`.
    pub fn value(&mut self, value: &Value) -> &mut Self {
        self.raw(&Values::digest(value))
    }
}

pub struct Digest;

impl Digest {
    /// `H(leaf, leaf bytes)`.
    #[must_use]
    pub fn leaf(bytes: &[u8]) -> [u8; 32] {
        Domain::VISIBLE_LEAF.hash(bytes)
    }

    /// `⌊clz256(H(level, key))/5⌋`, capped at 51: the content-defined boundary a key makes.
    #[must_use]
    pub fn level(key: &[u8]) -> u8 {
        Self::leveled(&Domain::VISIBLE_LEVEL.hash(key))
    }

    /// The level of a leaf that weighs `bytes` in a tree whose pages close about every `budget`
    /// bytes: its key's `level`, and at least 1 when `u32be(H(level, key)[28..32]) / 2^32` falls
    /// below `bytes / budget`, so a page closes after a heavy leaf as often as it holds `budget`
    /// bytes.
    #[must_use]
    pub fn sized(key: &[u8], bytes: u64, budget: u64) -> u8 {
        let hash = Domain::VISIBLE_LEVEL.hash(key);
        let level = Self::leveled(&hash);
        if level > 0 {
            return level;
        }
        let tail = u64::from(u32::from_be_bytes([hash[28], hash[29], hash[30], hash[31]]));
        u8::from(u128::from(tail) * u128::from(budget) < u128::from(bytes) << 32)
    }

    fn leveled(hash: &[u8; 32]) -> u8 {
        let mut zeros = 0u32;
        for &byte in hash {
            if byte == 0 {
                zeros += 8;
            } else {
                zeros += byte.leading_zeros();
                break;
            }
        }
        u8::try_from(zeros / 5).unwrap_or(LEVEL_CAP).min(LEVEL_CAP)
    }

    /// `H(page, u8(level) ‖ u32be(count) ‖ child digests)`.
    #[must_use]
    pub fn page(level: u8, digests: &[[u8; 32]]) -> [u8; 32] {
        let mut bytes = Grammar(Vec::with_capacity(5 + 32 * digests.len()));
        bytes
            .byte(level)
            .u32(u32::try_from(digests.len()).unwrap_or(u32::MAX));
        for digest in digests {
            bytes.raw(digest);
        }
        Domain::VISIBLE_PAGE.hash(&bytes.0)
    }

    /// `tree(L) = H(tree, u8(top) ‖ digest(top))`, `tree(∅) = H(tree, 0xFF)`.
    #[must_use]
    pub fn tree(top: Option<([u8; 32], u8)>) -> [u8; 32] {
        match top {
            None => Domain::VISIBLE_TREE.hash(&[0xFF]),
            Some((page, level)) => {
                let mut bytes = Grammar(Vec::with_capacity(33));
                bytes.byte(level).raw(&page);
                Domain::VISIBLE_TREE.hash(&bytes.0)
            }
        }
    }

    /// `H(root, parts)`: `kind ‖ tree`, `0x02 ‖ tree(text) ‖ tree(marks)`, or `kind ‖ slot`.
    #[must_use]
    pub fn root(parts: &[u8]) -> [u8; 32] {
        Domain::VISIBLE_ROOT.hash(parts)
    }

    /// A text field's root over the tree whose top is `top`.
    #[must_use]
    pub fn text(top: Option<([u8; 32], u8)>) -> [u8; 32] {
        let mut parts = Grammar::default();
        parts.byte(TEXT).raw(&Self::tree(top));
        Self::root(&parts.0)
    }
}
